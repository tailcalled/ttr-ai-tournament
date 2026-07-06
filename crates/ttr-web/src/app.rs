//! App state machine: one enum of screens, server-message handling, and
//! UI-command dispatch. Rendering is a full rebuild of `#app` per change —
//! TTR state is a few KB and updates are per-action; simplicity wins.

use std::cell::RefCell;
use std::rc::Rc;

use ttr_engine::{Action, FinalScore, Map, PlayerView, RouteId, TicketId, ViewPhase};
use ttr_protocol::{ActionView, ClientMsg, GameId, ServerMsg};
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;

use crate::net::Net;
use crate::{dom, fmt, hud, input, lobby, replay};

thread_local! {
    static APP: RefCell<Option<Rc<RefCell<App>>>> = const { RefCell::new(None) };
}

pub fn install(app: App) {
    APP.with(|a| *a.borrow_mut() = Some(Rc::new(RefCell::new(app))));
}

/// Run `f` on the app. Event handlers all enter through here; they must not
/// nest (the `RefCell` would panic), which holds because nothing in `App`
/// dispatches DOM events synchronously.
pub fn with_app(f: impl FnOnce(&mut App)) {
    APP.with(|a| {
        if let Some(app) = a.borrow().as_ref() {
            f(&mut app.borrow_mut());
        }
    });
}

pub struct App {
    pub net: Net,
    pub screen: Screen,
    pub connected: bool,
}

pub enum Screen {
    Lobby(LobbyScreen),
    Game(GameScreen),
    Replay(ReplayScreen),
}

#[derive(Default)]
pub struct LobbyScreen {
    pub data: Option<LobbyData>,
    /// Create-form seat list: `"human"` or a bot registry name.
    pub form_seats: Vec<String>,
}

pub struct LobbyData {
    pub maps: Vec<String>,
    pub bots: Vec<String>,
    pub games: Vec<ttr_protocol::GameInfo>,
    pub replays: Vec<String>,
}

pub struct GameScreen {
    pub id: GameId,
    pub map: Rc<Map>,
    /// `None` = spectating.
    pub seat: Option<u8>,
    pub labels: Vec<String>,
    /// Open human seats while the game is waiting to start.
    pub open: Vec<u8>,
    /// Seated: one element (own view). Spectating: one view per seat.
    /// Empty until the game starts.
    pub views: Vec<PlayerView>,
    pub legal: Vec<Action>,
    /// Ticker: formatted action text plus the bot's note (spectators only).
    pub log: Vec<(String, Option<String>)>,
    pub scores: Option<Vec<FinalScore>>,
    /// Route with the payment chooser open.
    pub chooser: Option<RouteId>,
    /// Checkbox state (bitmask over drawn tickets) while choosing tickets.
    pub ticket_sel: u8,
    pub pace_ms: u64,
    /// The final-score overlay can be dismissed to inspect the end board.
    pub show_scores: bool,
}

impl GameScreen {
    fn new(id: GameId, map: Rc<Map>, seat: Option<u8>, labels: Vec<String>) -> GameScreen {
        GameScreen {
            id,
            map,
            seat,
            labels,
            open: Vec::new(),
            views: Vec::new(),
            legal: Vec::new(),
            log: Vec::new(),
            scores: None,
            chooser: None,
            ticket_sel: 0,
            pace_ms: 400,
            show_scores: true,
        }
    }

    /// Append the producing action to the ticker. Runs before `views` is
    /// overwritten: the outgoing view is the state the action was taken in,
    /// which lets `DrawFaceUp` name the card that was actually taken.
    fn note_action(&mut self, last: Option<ActionView>) {
        if let Some(av) = last {
            let prev = self.views.first().map(|v| v.faceup.as_slice());
            let text = fmt::action_text(&self.map, &self.labels, &av, prev);
            self.log.push((text, av.note));
            if self.log.len() > 60 {
                self.log.remove(0);
            }
        }
    }

    fn after_state(&mut self) {
        self.chooser = None;
        self.ticket_sel = match self.my_choosing() {
            Some(drawn) => (1u8 << drawn.len()) - 1,
            None => 0,
        };
    }

    /// The tickets in front of this client's seat, if it is mid-choice.
    pub fn my_choosing(&self) -> Option<&[TicketId]> {
        let me = self.seat?;
        let v = self.views.first()?;
        if v.current != me {
            return None;
        }
        match &v.phase {
            ViewPhase::ChoosingTickets {
                drawn: Some(drawn), ..
            } => Some(drawn),
            _ => None,
        }
    }
}

pub struct ReplayScreen {
    pub map: Rc<Map>,
    pub labels: Vec<String>,
    pub num_actions: u32,
    pub index: u32,
    pub views: Vec<PlayerView>,
    /// Formatted action text + bot note at the current position.
    pub cur: Option<(String, Option<String>)>,
    pub playing: Option<Playing>,
    pub speed_ms: u32,
}

pub struct Playing {
    id: i32,
    _cb: Closure<dyn FnMut()>,
}

impl ReplayScreen {
    fn new(map: Rc<Map>, labels: Vec<String>, num_actions: u32) -> ReplayScreen {
        ReplayScreen {
            map,
            labels,
            num_actions,
            index: 0,
            views: Vec::new(),
            cur: None,
            playing: None,
            speed_ms: 600,
        }
    }

    fn start(&mut self, net: &Net) {
        if self.playing.is_some() {
            return;
        }
        // Nudge immediately, then on every tick; the Seek round-trip
        // advances `index`, and the end-of-replay handler stops us.
        if self.index < self.num_actions {
            net.send(&ClientMsg::Seek {
                index: self.index + 1,
            });
        }
        let cb = Closure::wrap(Box::new(|| {
            with_app(|app| {
                if let Screen::Replay(r) = &app.screen
                    && r.playing.is_some()
                    && r.index < r.num_actions
                {
                    app.net.send(&ClientMsg::Seek { index: r.index + 1 });
                }
            });
        }) as Box<dyn FnMut()>);
        let id = dom::window()
            .set_interval_with_callback_and_timeout_and_arguments_0(
                cb.as_ref().unchecked_ref(),
                self.speed_ms as i32,
            )
            .expect("set_interval");
        self.playing = Some(Playing { id, _cb: cb });
    }

    pub fn stop(&mut self) {
        if let Some(p) = self.playing.take() {
            dom::window().clear_interval_with_handle(p.id);
        }
    }
}

impl App {
    pub fn new(net: Net) -> App {
        App {
            net,
            screen: Screen::Lobby(LobbyScreen::default()),
            connected: true,
        }
    }

    pub fn handle(&mut self, msg: ServerMsg) {
        match msg {
            ServerMsg::Lobby {
                maps,
                bots,
                games,
                replays,
            } => {
                if let Screen::Lobby(s) = &mut self.screen {
                    if s.form_seats.is_empty() {
                        s.form_seats = lobby::default_seats(&bots);
                    }
                    s.data = Some(LobbyData {
                        maps,
                        bots,
                        games,
                        replays,
                    });
                }
            }
            ServerMsg::GameStarted {
                game,
                map,
                seat,
                seats,
                ..
            } => {
                self.screen = Screen::Game(GameScreen::new(game, Rc::new(*map), seat, seats));
            }
            ServerMsg::SeatsUpdate { open } => {
                if let Screen::Game(g) = &mut self.screen {
                    g.open = open;
                }
            }
            ServerMsg::State { view, legal, last } => {
                if let Screen::Game(g) = &mut self.screen {
                    g.note_action(last);
                    g.views = vec![view];
                    g.legal = legal;
                    g.after_state();
                }
            }
            ServerMsg::SpectatorState { views, last } => {
                if let Screen::Game(g) = &mut self.screen {
                    g.note_action(last);
                    g.views = views;
                    g.legal = Vec::new();
                    g.after_state();
                }
            }
            // The ticker renders from `last` on state pushes; events are
            // redundant for this client (kept for future animation).
            ServerMsg::Events { .. } => return,
            ServerMsg::GameOver { scores } => {
                if let Screen::Game(g) = &mut self.screen {
                    g.scores = Some(scores);
                }
            }
            ServerMsg::ReplayLoaded {
                map,
                seats,
                num_actions,
                ..
            } => {
                self.screen =
                    Screen::Replay(ReplayScreen::new(Rc::new(*map), seats, num_actions));
            }
            ServerMsg::ReplayState { index, views, last } => {
                if let Screen::Replay(r) = &mut self.screen {
                    r.cur = last.map(|av| {
                        // The outgoing views are the pre-action state only
                        // when stepping forward by exactly one.
                        let prev = (index == r.index + 1)
                            .then(|| r.views.first().map(|v| v.faceup.as_slice()))
                            .flatten();
                        (fmt::action_text(&r.map, &r.labels, &av, prev), av.note)
                    });
                    r.index = index;
                    r.views = views;
                    if r.index >= r.num_actions {
                        r.stop();
                    }
                }
            }
            ServerMsg::Error { message } => {
                dom::toast(&message);
                return;
            }
        }
        self.render();
    }

    /// Local UI commands from `data-ui="verb:arg"` attributes.
    pub fn ui(&mut self, cmd: &str) {
        let (verb, arg) = cmd.split_once(':').unwrap_or((cmd, ""));
        match verb {
            "refresh" => {
                self.net.send(&ClientMsg::ListLobby);
                return; // render on the reply
            }
            "create" => {
                lobby::submit_create(self);
                return;
            }
            "addseat" => {
                if let Screen::Lobby(s) = &mut self.screen
                    && s.form_seats.len() < 5
                {
                    let bot = s
                        .data
                        .as_ref()
                        .and_then(|d| d.bots.first().cloned())
                        .unwrap_or_else(|| "random".to_string());
                    s.form_seats.push(bot);
                }
            }
            "delseat" => {
                if let Screen::Lobby(s) = &mut self.screen
                    && let Ok(i) = arg.parse::<usize>()
                    && s.form_seats.len() > 2
                    && i < s.form_seats.len()
                {
                    s.form_seats.remove(i);
                }
            }
            "join" => {
                if let Some((game, seat)) = arg.split_once(':')
                    && let (Ok(game), Ok(seat)) = (game.parse(), seat.parse())
                {
                    self.net.send(&ClientMsg::Join {
                        game,
                        seat: Some(seat),
                    });
                }
                return;
            }
            "spectate" => {
                if let Ok(game) = arg.parse() {
                    self.net.send(&ClientMsg::Join { game, seat: None });
                }
                return;
            }
            "replay" => {
                self.net.send(&ClientMsg::LoadReplay {
                    name: arg.to_string(),
                });
                return;
            }
            "leave" => {
                if let Screen::Replay(r) = &mut self.screen {
                    r.stop();
                }
                self.net.send(&ClientMsg::Leave);
                self.net.send(&ClientMsg::ListLobby);
                self.screen = Screen::Lobby(LobbyScreen::default());
                return; // render on the lobby reply
            }
            "route" => {
                if let Screen::Game(g) = &mut self.screen
                    && let Ok(route) = arg.parse::<RouteId>()
                {
                    let options = input::claims_for(&g.legal, route);
                    match options.len() {
                        0 => return,
                        1 => {
                            self.net.send(&ClientMsg::Act { action: options[0] });
                            return;
                        }
                        _ => g.chooser = Some(route),
                    }
                }
            }
            "close" => {
                if let Screen::Game(g) = &mut self.screen {
                    g.chooser = None;
                }
            }
            "hidescores" | "showscores" => {
                if let Screen::Game(g) = &mut self.screen {
                    g.show_scores = verb == "showscores";
                }
            }
            "ticket" => {
                if let Screen::Game(g) = &mut self.screen
                    && let Ok(i) = arg.parse::<u8>()
                {
                    g.ticket_sel ^= 1 << i;
                }
            }
            "keep" => {
                if let Screen::Game(g) = &self.screen {
                    self.net.send(&ClientMsg::Act {
                        action: Action::KeepTickets(g.ticket_sel),
                    });
                }
                return;
            }
            "step" => {
                if let Screen::Replay(r) = &mut self.screen
                    && let Ok(delta) = arg.parse::<i64>()
                {
                    r.stop();
                    let index =
                        (r.index as i64 + delta).clamp(0, r.num_actions as i64) as u32;
                    self.net.send(&ClientMsg::Seek { index });
                }
                return;
            }
            "seek" => {
                if let Screen::Replay(r) = &mut self.screen {
                    r.stop();
                    let index = if arg == "end" { r.num_actions } else { 0 };
                    self.net.send(&ClientMsg::Seek { index });
                }
                return;
            }
            "play" => {
                if let Screen::Replay(r) = &mut self.screen {
                    // Restart from the top when play is hit at the end.
                    if r.index >= r.num_actions {
                        self.net.send(&ClientMsg::Seek { index: 0 });
                    }
                    r.start(&self.net);
                }
            }
            "pause" => {
                if let Screen::Replay(r) = &mut self.screen {
                    r.stop();
                }
            }
            _ => {}
        }
        self.render();
    }

    /// `change` events from `data-input="key"` form controls.
    pub fn on_change(&mut self, key: &str, value: &str) {
        let (verb, arg) = key.split_once(':').unwrap_or((key, ""));
        match verb {
            "pace" => {
                let ms = value.parse().unwrap_or(400);
                if let Screen::Game(g) = &mut self.screen {
                    g.pace_ms = ms;
                }
                self.net.send(&ClientMsg::SetPace { ms });
            }
            "scrub" => {
                if let Screen::Replay(r) = &mut self.screen {
                    r.stop();
                    if let Ok(index) = value.parse() {
                        self.net.send(&ClientMsg::Seek { index });
                    }
                }
            }
            "speed" => {
                if let Screen::Replay(r) = &mut self.screen
                    && let Ok(ms) = value.parse()
                {
                    r.speed_ms = ms;
                    if r.playing.is_some() {
                        r.stop();
                        r.start(&self.net);
                    }
                }
            }
            "seat" => {
                if let Screen::Lobby(s) = &mut self.screen
                    && let Ok(i) = arg.parse::<usize>()
                    && i < s.form_seats.len()
                {
                    s.form_seats[i] = value.to_string();
                }
            }
            _ => {}
        }
        // No render: these controls hold their own state, and replacing a
        // slider or select underneath the user's pointer is janky.
    }

    pub fn disconnected(&mut self) {
        self.connected = false;
        self.render();
    }

    pub fn render(&self) {
        let content = match &self.screen {
            Screen::Lobby(s) => lobby::render(s),
            Screen::Game(g) => hud::render_game(g),
            Screen::Replay(r) => replay::render(r),
        };
        let wrapped = dom::El::new("div").class("screen").child(content).child_if(
            !self.connected,
            || {
                dom::El::new("div")
                    .class("overlay")
                    .child(dom::El::new("div").class("modal").text(
                        "Connection lost — reload the page to reconnect.",
                    ))
            },
        );
        dom::mount(wrapped);
    }
}
