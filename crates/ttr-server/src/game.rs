//! One live game = one tokio task owning the `GameState` and its seats. The
//! loop asks the pending seat for an action, applies it, broadcasts, repeats.
//! Human slowness is an awaited command; bot calls run in `spawn_blocking`;
//! a disconnected human seat is taken over by the configured fallback bot.
//!
//! Information discipline: seated clients get their own `PlayerView`,
//! per-seat-redacted events, and the legal list only on their turn (legal
//! claims would leak the current player's hand). Spectators get every seat's
//! view and unredacted events.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tokio::sync::{mpsc, oneshot};
use ttr_bots::{Bot, bot_seed, create_bot};
use ttr_engine::{Action, Event, GameState, Map, Ruleset};
use ttr_protocol::{
    ActionView, GameConfig, GameId, GameInfo, REPLAY_SCHEMA, ReplayLine, SeatConfig, ServerMsg,
    win_shares, write_jsonl,
};

/// A connected websocket client, as the game task sees it.
#[derive(Clone)]
pub struct Client {
    pub id: u64,
    pub tx: mpsc::UnboundedSender<ServerMsg>,
}

impl Client {
    fn send(&self, msg: ServerMsg) {
        // A send error means the socket task is gone; its Detach follows.
        let _ = self.tx.send(msg);
    }
}

pub enum SeatRequest {
    Spectator,
    Seat(u8),
    /// First open human seat, else spectator (used for game creators).
    FirstOpen,
}

pub enum GameCmd {
    Attach {
        req: SeatRequest,
        client: Client,
        /// Replies with the assigned seat (`None` = spectator).
        reply: oneshot::Sender<Result<Option<u8>, String>>,
    },
    Detach {
        client_id: u64,
    },
    Act {
        client_id: u64,
        action: Action,
    },
    SetPace(u64),
}

enum SeatSlot {
    /// `None` only while the bot is out thinking in `spawn_blocking`.
    Bot(Option<Box<dyn Bot>>),
    /// Configured human, nobody connected yet (only before the game starts).
    OpenHuman,
    Human(Client),
}

pub struct Game {
    id: GameId,
    map: Arc<Map>,
    map_name: String,
    ruleset: Ruleset,
    seed: u64,
    state: GameState,
    slots: Vec<SeatSlot>,
    /// Bot registry name or `"human"` per seat (replay header + lobby).
    labels: Vec<String>,
    spectators: Vec<Client>,
    pace_ms: u64,
    fallback_bot: String,
    lines: Vec<ReplayLine>,
    /// The most recently applied action, echoed on state pushes (with the
    /// bot note stripped for seated clients: notes discuss hidden cards).
    last: Option<ActionView>,
    info: Arc<Mutex<GameInfo>>,
    cmds: mpsc::UnboundedReceiver<GameCmd>,
    replays_dir: PathBuf,
    started: bool,
}

/// Spawn the game task. The config must be pre-validated by the caller
/// (known bot names, 2..=5 seats, enough tickets on the map).
pub fn spawn(
    id: GameId,
    map: Arc<Map>,
    map_name: String,
    config: &GameConfig,
    seed: u64,
    replays_dir: PathBuf,
) -> (mpsc::UnboundedSender<GameCmd>, Arc<Mutex<GameInfo>>) {
    let slots: Vec<SeatSlot> = config
        .seats
        .iter()
        .enumerate()
        .map(|(seat, s)| match s {
            SeatConfig::Human => SeatSlot::OpenHuman,
            SeatConfig::Bot(name) => SeatSlot::Bot(Some(
                create_bot(name, &map, bot_seed(seed, seat)).expect("bot name pre-validated"),
            )),
        })
        .collect();
    let labels: Vec<String> = config
        .seats
        .iter()
        .map(|s| match s {
            SeatConfig::Human => "human".to_string(),
            SeatConfig::Bot(name) => name.clone(),
        })
        .collect();
    let info = Arc::new(Mutex::new(GameInfo {
        id,
        map: map_name.clone(),
        seats: labels.clone(),
        open_seats: open_seats(&slots),
        over: false,
    }));
    let state = GameState::new(&map, slots.len() as u8, seed);
    let lines = vec![ReplayLine::Header {
        schema: REPLAY_SCHEMA,
        map_name: map.name.clone(),
        map: (*map).clone(),
        ruleset: config.ruleset,
        seed,
        seats: labels.clone(),
        mode: "live".to_string(),
    }];
    let (tx, rx) = mpsc::unbounded_channel();
    let game = Game {
        id,
        map,
        map_name,
        ruleset: config.ruleset,
        seed,
        state,
        slots,
        labels,
        spectators: Vec::new(),
        pace_ms: config.pace_ms,
        fallback_bot: config.fallback_bot.clone(),
        lines,
        last: None,
        info: info.clone(),
        cmds: rx,
        replays_dir,
        started: false,
    };
    tokio::spawn(game.run());
    (tx, info)
}

fn open_seats(slots: &[SeatSlot]) -> Vec<u8> {
    slots
        .iter()
        .enumerate()
        .filter(|(_, s)| matches!(s, SeatSlot::OpenHuman))
        .map(|(i, _)| i as u8)
        .collect()
}

impl Game {
    async fn run(mut self) {
        // Wait for every human seat to be filled. The registry keeps the
        // command sender alive, so `recv` returning `None` cannot happen; a
        // half-filled game simply sits in the lobby.
        while !open_seats(&self.slots).is_empty() {
            match self.cmds.recv().await {
                Some(cmd) => self.handle_cmd(cmd),
                None => return,
            }
        }
        self.started = true;
        self.broadcast_state();

        while !self.state.is_over() {
            // Serve queued commands (attaches, pace changes) even when no
            // await below would: a paceless bots-only game never blocks.
            while let Ok(cmd) = self.cmds.try_recv() {
                self.handle_cmd(cmd);
            }
            let seat = self.state.current;
            let legal = self.state.legal_actions(&self.map, &self.ruleset);
            let (action, elapsed_us, note) = if matches!(
                self.slots[seat as usize],
                SeatSlot::Human(_)
            ) {
                self.human_action(seat, &legal).await
            } else {
                self.bot_action(seat, &legal).await
            };
            let events = self
                .state
                .apply(&self.map, &self.ruleset, action)
                .expect("action was validated legal");
            self.last = Some(ActionView {
                seat,
                action,
                note: note.clone(),
            });
            self.lines.push(ReplayLine::Action {
                seat,
                action,
                elapsed_us,
                note,
            });
            self.broadcast_events(&events);
            self.broadcast_state();
        }
        self.finish();
    }

    /// Wait for the seated human's action, serving other commands meanwhile.
    /// If the seat is replaced by the fallback bot (disconnect/leave), the
    /// turn falls through to the bot path.
    async fn human_action(&mut self, seat: u8, legal: &[Action]) -> (Action, u64, Option<String>) {
        let t0 = Instant::now();
        loop {
            if !matches!(self.slots[seat as usize], SeatSlot::Human(_)) {
                return self.bot_action(seat, legal).await;
            }
            let Some(cmd) = self.cmds.recv().await else {
                unreachable!("registry keeps the sender alive");
            };
            match cmd {
                GameCmd::Act { client_id, action } => {
                    let is_actor = matches!(
                        &self.slots[seat as usize],
                        SeatSlot::Human(c) if c.id == client_id
                    );
                    if !is_actor {
                        self.error_to(client_id, "not your turn");
                    } else if !legal.contains(&action) {
                        self.error_to(client_id, "illegal action");
                        if let SeatSlot::Human(c) = &self.slots[seat as usize] {
                            c.send(ServerMsg::State {
                                view: self.state.view(seat),
                                legal: legal.to_vec(),
                                last: self.last_noteless(),
                            });
                        }
                    } else {
                        return (action, t0.elapsed().as_micros() as u64, None);
                    }
                }
                other => self.handle_cmd(other),
            }
        }
    }

    async fn bot_action(&mut self, seat: u8, legal: &[Action]) -> (Action, u64, Option<String>) {
        // Spectating pace: a delay before bot moves, still serving commands.
        if self.pace_ms > 0 {
            let sleep = tokio::time::sleep(Duration::from_millis(self.pace_ms));
            tokio::pin!(sleep);
            loop {
                tokio::select! {
                    _ = &mut sleep => break,
                    cmd = self.cmds.recv() => match cmd {
                        Some(c) => self.handle_cmd(c),
                        None => break,
                    },
                }
            }
        }
        let SeatSlot::Bot(slot) = &mut self.slots[seat as usize] else {
            unreachable!("bot_action called for a bot seat");
        };
        let mut bot = slot.take().expect("bot is home between turns");
        let map = self.map.clone();
        let view = self.state.view(seat);
        let legal_owned = legal.to_vec();
        let (bot, mut action, note, elapsed_us) = tokio::task::spawn_blocking(move || {
            let t0 = Instant::now();
            let action = bot.act(&map, &view, &legal_owned, None);
            let elapsed_us = t0.elapsed().as_micros() as u64;
            let note = bot.note();
            (bot, action, note, elapsed_us)
        })
        .await
        .expect("bot panicked");
        if let SeatSlot::Bot(slot) = &mut self.slots[seat as usize] {
            *slot = Some(bot);
        }
        if !legal.contains(&action) {
            // Bots are tested to be legal; keep a served game alive anyway.
            eprintln!(
                "game {}: bot at seat {seat} chose illegal {action:?}; substituting",
                self.id
            );
            action = legal[0];
        }
        (action, elapsed_us, note)
    }

    fn handle_cmd(&mut self, cmd: GameCmd) {
        match cmd {
            GameCmd::Attach { req, client, reply } => {
                let seat = match req {
                    SeatRequest::Spectator => None,
                    SeatRequest::FirstOpen => open_seats(&self.slots).first().copied(),
                    SeatRequest::Seat(s) => {
                        let ok = (s as usize) < self.slots.len()
                            && matches!(self.slots[s as usize], SeatSlot::OpenHuman);
                        if !ok {
                            let _ = reply.send(Err(format!("seat {s} is not open")));
                            return;
                        }
                        Some(s)
                    }
                };
                match seat {
                    Some(s) => self.slots[s as usize] = SeatSlot::Human(client.clone()),
                    None => self.spectators.push(client.clone()),
                }
                self.update_info();
                let _ = reply.send(Ok(seat));
                client.send(ServerMsg::GameStarted {
                    game: self.id,
                    map: Box::new((*self.map).clone()),
                    ruleset: self.ruleset,
                    seat,
                    seats: self.labels.clone(),
                });
                if self.started {
                    self.send_state_to(seat, &client);
                } else if seat.is_some() {
                    self.broadcast_seats();
                }
            }
            GameCmd::Detach { client_id } => {
                self.spectators.retain(|c| c.id != client_id);
                for seat in 0..self.slots.len() {
                    let is_here = matches!(
                        &self.slots[seat],
                        SeatSlot::Human(c) if c.id == client_id
                    );
                    if !is_here {
                        continue;
                    }
                    if self.started {
                        let bot = create_bot(
                            &self.fallback_bot,
                            &self.map,
                            bot_seed(self.seed, seat),
                        )
                        .expect("fallback bot name pre-validated");
                        println!(
                            "game {}: seat {seat} disconnected; {} takes over",
                            self.id,
                            self.fallback_bot
                        );
                        self.slots[seat] = SeatSlot::Bot(Some(bot));
                    } else {
                        self.slots[seat] = SeatSlot::OpenHuman;
                        self.broadcast_seats();
                    }
                }
                self.update_info();
            }
            // An Act landing here is out of turn (bot thinking, or waiting
            // for another seat); `human_action` handles the in-turn case.
            GameCmd::Act { client_id, .. } => self.error_to(client_id, "not your turn"),
            GameCmd::SetPace(ms) => self.pace_ms = ms,
        }
    }

    fn error_to(&self, client_id: u64, message: &str) {
        let found = self
            .slots
            .iter()
            .filter_map(|s| match s {
                SeatSlot::Human(c) => Some(c),
                _ => None,
            })
            .chain(&self.spectators)
            .find(|c| c.id == client_id);
        if let Some(c) = found {
            c.send(ServerMsg::Error {
                message: message.to_string(),
            });
        }
    }

    fn update_info(&self) {
        let mut info = self.info.lock().unwrap();
        info.open_seats = open_seats(&self.slots);
        info.over = self.state.is_over();
    }

    /// The last action with its bot note stripped, for seated clients:
    /// notes discuss the bot's hidden hand and tickets.
    fn last_noteless(&self) -> Option<ActionView> {
        self.last.clone().map(|mut a| {
            a.note = None;
            a
        })
    }

    /// Push fresh state to everyone: each seated human its own view (legal
    /// list only for the seat that must act), spectators all views.
    fn broadcast_state(&self) {
        let over = self.state.is_over();
        let legal = if over {
            Vec::new()
        } else {
            self.state.legal_actions(&self.map, &self.ruleset)
        };
        for (seat, slot) in self.slots.iter().enumerate() {
            if let SeatSlot::Human(c) = slot {
                let is_actor = !over && self.state.current as usize == seat;
                c.send(ServerMsg::State {
                    view: self.state.view(seat as u8),
                    legal: if is_actor { legal.clone() } else { Vec::new() },
                    last: self.last_noteless(),
                });
            }
        }
        if !self.spectators.is_empty() {
            let views: Vec<_> = (0..self.slots.len())
                .map(|s| self.state.view(s as u8))
                .collect();
            for c in &self.spectators {
                c.send(ServerMsg::SpectatorState {
                    views: views.clone(),
                    last: self.last.clone(),
                });
            }
        }
    }

    /// State push for a newly attached client on a running game.
    fn send_state_to(&self, seat: Option<u8>, client: &Client) {
        match seat {
            Some(s) => {
                let is_actor = !self.state.is_over() && self.state.current == s;
                client.send(ServerMsg::State {
                    view: self.state.view(s),
                    legal: if is_actor {
                        self.state.legal_actions(&self.map, &self.ruleset)
                    } else {
                        Vec::new()
                    },
                    last: self.last_noteless(),
                });
            }
            None => {
                let views = (0..self.slots.len())
                    .map(|s| self.state.view(s as u8))
                    .collect();
                client.send(ServerMsg::SpectatorState {
                    views,
                    last: self.last.clone(),
                });
            }
        }
    }

    /// Pre-start seat availability push: everyone attached to a waiting game
    /// sees joins and leaves; the game starts once `open` is empty.
    fn broadcast_seats(&self) {
        let msg = ServerMsg::SeatsUpdate {
            open: open_seats(&self.slots),
        };
        for slot in &self.slots {
            if let SeatSlot::Human(c) = slot {
                c.send(msg.clone());
            }
        }
        for c in &self.spectators {
            c.send(msg.clone());
        }
    }

    fn broadcast_events(&self, events: &[Event]) {
        for (seat, slot) in self.slots.iter().enumerate() {
            if let SeatSlot::Human(c) = slot {
                c.send(ServerMsg::Events {
                    events: events.iter().map(|e| e.redact_for(seat as u8)).collect(),
                });
            }
        }
        for c in &self.spectators {
            c.send(ServerMsg::Events {
                events: events.to_vec(),
            });
        }
    }

    /// Record first, announce second: a client reacting to `GameOver` (e.g.
    /// listing the lobby for the new replay) must find the books closed.
    fn finish(&mut self) {
        let scores = self
            .state
            .final_scores
            .clone()
            .expect("scores at game over");
        let routes_claimed = (0..self.slots.len())
            .map(|s| {
                self.state
                    .route_owner
                    .iter()
                    .filter(|o| **o == Some(s as u8))
                    .count() as u8
            })
            .collect();
        self.lines.push(ReplayLine::End {
            win_shares: win_shares(&scores),
            scores: scores.clone(),
            routes_claimed,
        });
        self.update_info();

        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let path = self
            .replays_dir
            .join(format!("live-{stamp}-{:04}.jsonl", self.id));
        if let Err(e) = std::fs::create_dir_all(&self.replays_dir)
            .and_then(|()| write_jsonl(&path, &self.lines))
        {
            eprintln!("game {}: writing replay {}: {e}", self.id, path.display());
        } else {
            println!(
                "game {} over ({} on {}); replay: {}",
                self.id,
                self.labels.join(" vs "),
                self.map_name,
                path.display()
            );
        }

        let msg = ServerMsg::GameOver { scores };
        for slot in &self.slots {
            if let SeatSlot::Human(c) = slot {
                c.send(msg.clone());
            }
        }
        for c in &self.spectators {
            c.send(msg.clone());
        }
    }
}
