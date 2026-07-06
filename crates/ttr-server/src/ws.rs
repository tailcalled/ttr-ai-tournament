//! Per-connection websocket handling: parse `ClientMsg`, drive the lobby /
//! in-game / replay-viewing modes, forward pushes from game tasks.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::response::Response;
use tokio::sync::{mpsc, oneshot};
use ttr_engine::{Action, GameState, Map, Ruleset};
use ttr_protocol::{
    ActionView, ClientMsg, GameConfig, GameId, ReplayLine, SeatConfig, ServerMsg,
    TournamentConfig,
};

use crate::game::{Client, GameCmd, SeatRequest, spawn};
use crate::state::{AppState, GameHandle};

pub async fn ws_handler(ws: WebSocketUpgrade, State(app): State<Arc<AppState>>) -> Response {
    ws.on_upgrade(move |socket| handle_socket(socket, app))
}

/// A loaded replay, scrubbed by re-applying action prefixes (correct by
/// construction, thanks to determinism; TTR games are small enough that a
/// full re-apply per seek is trivial).
struct ReplaySession {
    map: Arc<Map>,
    ruleset: Ruleset,
    seed: u64,
    num_seats: u8,
    actions: Vec<ActionView>,
    /// Sidecar file for human annotations (`<replay>.notes.json`). The
    /// replay itself is never touched: it stays an immutable record.
    notes_path: PathBuf,
    notes: BTreeMap<u32, String>,
}

impl ReplaySession {
    fn seek(&self, index: u32) -> Result<ServerMsg, String> {
        if index as usize > self.actions.len() {
            return Err(format!(
                "seek {index} beyond end ({} actions)",
                self.actions.len()
            ));
        }
        let mut state = GameState::new(&self.map, self.num_seats, self.seed);
        for a in &self.actions[..index as usize] {
            state
                .apply(&self.map, &self.ruleset, a.action)
                .map_err(|e| format!("corrupt replay: {e}"))?;
        }
        let views = (0..self.num_seats).map(|s| state.view(s)).collect();
        let last = index.checked_sub(1).map(|i| self.actions[i as usize].clone());
        Ok(ServerMsg::ReplayState { index, views, last })
    }
}

enum Mode {
    Lobby,
    Game {
        cmds: mpsc::UnboundedSender<GameCmd>,
        seat: Option<u8>,
    },
    Replay(ReplaySession),
}

struct Conn {
    app: Arc<AppState>,
    client_id: u64,
    tx: mpsc::UnboundedSender<ServerMsg>,
    mode: Mode,
}

async fn handle_socket(mut socket: WebSocket, app: Arc<AppState>) {
    let client_id = app.next_client_id.fetch_add(1, Ordering::Relaxed);
    let (tx, mut rx) = mpsc::unbounded_channel::<ServerMsg>();
    let mut conn = Conn {
        app,
        client_id,
        tx,
        mode: Mode::Lobby,
    };
    conn.send(conn.app.lobby_msg());
    loop {
        tokio::select! {
            out = rx.recv() => {
                let Some(msg) = out else { break };
                let text = serde_json::to_string(&msg).expect("wire types serialize");
                if socket.send(Message::Text(text.into())).await.is_err() {
                    break;
                }
            }
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(Message::Text(text))) => match serde_json::from_str(&text) {
                        Ok(msg) => conn.handle(msg).await,
                        Err(e) => conn.error(format!("bad message: {e}")),
                    },
                    Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                    Some(Ok(_)) => {} // binary/ping/pong: ignore
                }
            }
        }
    }
    conn.detach_from_game();
}

impl Conn {
    fn send(&self, msg: ServerMsg) {
        let _ = self.tx.send(msg);
    }

    fn error(&self, message: String) {
        self.send(ServerMsg::Error { message });
    }

    fn detach_from_game(&mut self) {
        if let Mode::Game { cmds, .. } = &self.mode {
            let _ = cmds.send(GameCmd::Detach {
                client_id: self.client_id,
            });
        }
        self.mode = Mode::Lobby;
    }

    async fn handle(&mut self, msg: ClientMsg) {
        match msg {
            ClientMsg::ListLobby => self.send(self.app.lobby_msg()),
            ClientMsg::CreateGame { config } => self.create_game(config).await,
            ClientMsg::Join { game, seat } => {
                let req = seat.map_or(SeatRequest::Spectator, SeatRequest::Seat);
                self.join(game, req).await;
            }
            ClientMsg::Act { action } => self.act(action),
            ClientMsg::SetPace { ms } => match &self.mode {
                Mode::Game { cmds, .. } => {
                    let _ = cmds.send(GameCmd::SetPace(ms));
                }
                _ => self.error("not in a game".into()),
            },
            ClientMsg::Leave => self.detach_from_game(),
            ClientMsg::LoadReplay { name } => self.load_replay(&name),
            ClientMsg::Seek { index } => match &self.mode {
                Mode::Replay(session) => match session.seek(index) {
                    Ok(msg) => self.send(msg),
                    Err(e) => self.error(e),
                },
                _ => self.error("no replay loaded".into()),
            },
            ClientMsg::Annotate { index, text } => self.annotate(index, text),
            ClientMsg::StartTournament { config } => self.start_tournament(&config),
        }
    }

    /// Store a human note at a replay position and persist the sidecar file.
    /// The client updates its own copy optimistically; only failures answer.
    fn annotate(&mut self, index: u32, text: String) {
        let Mode::Replay(session) = &mut self.mode else {
            return self.error("no replay loaded".into());
        };
        if index as usize > session.actions.len() {
            return self.error(format!("annotate {index} beyond end"));
        }
        let text = text.trim().to_string();
        if text.is_empty() {
            session.notes.remove(&index);
        } else {
            session.notes.insert(index, text);
        }
        let result = if session.notes.is_empty() {
            match std::fs::remove_file(&session.notes_path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            }
        } else {
            serde_json::to_string_pretty(&session.notes)
                .map_err(std::io::Error::other)
                .and_then(|json| std::fs::write(&session.notes_path, json))
        };
        if let Err(e) = result {
            self.error(format!("saving notes: {e}"));
        }
    }

    fn start_tournament(&self, config: &TournamentConfig) {
        match crate::tournament::start(&self.app, config) {
            // The lobby push carries the new job so the client sees it start.
            Ok(_name) => self.send(self.app.lobby_msg()),
            Err(e) => self.error(e),
        }
    }

    fn act(&self, action: Action) {
        match &self.mode {
            Mode::Game {
                cmds,
                seat: Some(_),
            } => {
                let _ = cmds.send(GameCmd::Act {
                    client_id: self.client_id,
                    action,
                });
            }
            Mode::Game { seat: None, .. } => self.error("spectators cannot act".into()),
            _ => self.error("not in a game".into()),
        }
    }

    async fn create_game(&mut self, config: GameConfig) {
        let map_name = config.map.clone();
        let (map, seed) = match self.validate(&config) {
            Ok(v) => v,
            Err(e) => return self.error(e),
        };
        let id: GameId = self.app.next_game_id.fetch_add(1, Ordering::Relaxed);
        let (cmds, info) = spawn(
            id,
            map,
            map_name,
            &config,
            seed,
            self.app.replays_dir.clone(),
        );
        self.app
            .games
            .lock()
            .unwrap()
            .insert(id, GameHandle { cmds: cmds.clone(), info });
        self.attach(cmds, SeatRequest::FirstOpen).await;
    }

    async fn join(&mut self, game: GameId, req: SeatRequest) {
        let handle = self.app.games.lock().unwrap().get(&game).map(|h| h.cmds.clone());
        match handle {
            Some(cmds) => self.attach(cmds, req).await,
            None => self.error(format!("no game {game}")),
        }
    }

    async fn attach(&mut self, cmds: mpsc::UnboundedSender<GameCmd>, req: SeatRequest) {
        self.detach_from_game();
        let (reply_tx, reply_rx) = oneshot::channel();
        let sent = cmds.send(GameCmd::Attach {
            req,
            client: Client {
                id: self.client_id,
                tx: self.tx.clone(),
            },
            reply: reply_tx,
        });
        if sent.is_err() {
            return self.error("game is over".into());
        }
        match reply_rx.await {
            Ok(Ok(seat)) => self.mode = Mode::Game { cmds, seat },
            Ok(Err(e)) => self.error(e),
            Err(_) => self.error("game is over".into()),
        }
    }

    /// Everything `GameState::new` and `create_bot` would otherwise panic on,
    /// plus the map load itself, reported as protocol errors instead.
    fn validate(&self, config: &GameConfig) -> Result<(Arc<Map>, u64), String> {
        let n = config.seats.len();
        if !(2..=5).contains(&n) {
            return Err(format!("need 2..=5 seats, got {n}"));
        }
        for s in &config.seats {
            if let SeatConfig::Bot(name) = s
                && !ttr_bots::BOT_NAMES.contains(&name.as_str())
            {
                return Err(format!("unknown bot {name:?}"));
            }
        }
        if !ttr_bots::BOT_NAMES.contains(&config.fallback_bot.as_str()) {
            return Err(format!("unknown fallback bot {:?}", config.fallback_bot));
        }
        if config.map.contains(['/', '\\']) || config.map.contains("..") {
            return Err(format!("bad map name {:?}", config.map));
        }
        let path = self.app.maps_dir.join(format!("{}.json", config.map));
        let text = std::fs::read_to_string(&path)
            .map_err(|e| format!("map {:?}: {e}", config.map))?;
        let map = Map::from_json(&text).map_err(|e| format!("map {:?}: {e}", config.map))?;
        if map.tickets.len() < 3 * n {
            return Err(format!(
                "map {:?} has too few tickets for {n} players",
                config.map
            ));
        }
        // Entropy for unseeded games; good enough for a research tool, and
        // the chosen seed is recorded in the replay either way.
        let seed = config.seed.unwrap_or_else(|| {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos() as u64);
            now ^ self.client_id.rotate_left(32)
        });
        Ok((Arc::new(map), seed))
    }

    fn load_replay(&mut self, name: &str) {
        self.detach_from_game();
        if name.contains("..") || name.starts_with('/') || name.contains('\\') {
            return self.error(format!("bad replay name {name:?}"));
        }
        let path = self.app.replays_dir.join(name);
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) => return self.error(format!("replay {name:?}: {e}")),
        };
        let mut lines = Vec::new();
        for (i, line) in text.lines().filter(|l| !l.trim().is_empty()).enumerate() {
            match serde_json::from_str::<ReplayLine>(line) {
                Ok(l) => lines.push(l),
                Err(e) => return self.error(format!("replay {name:?} line {}: {e}", i + 1)),
            }
        }
        let Some(ReplayLine::Header {
            map,
            ruleset,
            seed,
            seats,
            ..
        }) = lines.first().cloned()
        else {
            return self.error(format!("replay {name:?}: missing header"));
        };
        let actions: Vec<ActionView> = lines
            .iter()
            .filter_map(|l| match l {
                ReplayLine::Action {
                    seat, action, note, ..
                } => Some(ActionView {
                    seat: *seat,
                    action: *action,
                    note: note.clone(),
                }),
                _ => None,
            })
            .collect();
        let notes_path = self
            .app
            .replays_dir
            .join(name.strip_suffix(".jsonl").unwrap_or(name))
            .with_extension("notes.json");
        let notes: BTreeMap<u32, String> = std::fs::read_to_string(&notes_path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        let session = ReplaySession {
            map: Arc::new(map),
            ruleset,
            seed,
            num_seats: seats.len() as u8,
            actions,
            notes_path,
            notes,
        };
        self.send(ServerMsg::ReplayLoaded {
            map: Box::new((*session.map).clone()),
            ruleset,
            seats,
            num_actions: session.actions.len() as u32,
            actions: session.actions.iter().map(|a| (a.seat, a.action)).collect(),
            notes: session.notes.iter().map(|(k, v)| (*k, v.clone())).collect(),
        });
        match session.seek(0) {
            Ok(msg) => self.send(msg),
            Err(e) => return self.error(e),
        }
        self.mode = Mode::Replay(session);
    }
}
