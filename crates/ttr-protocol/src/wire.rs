//! The websocket protocol. One socket, JSON text frames, tagged enums.
//!
//! Information discipline (clients are trusted, but the protocol still only
//! sends each seat what its player may know): a seated client receives its
//! own [`PlayerView`] and per-seat-redacted events, and the legal-action list
//! only when it is that seat's turn (legal claims enumerate affordable
//! payments, which would leak the current player's hand if broadcast).
//! Spectators and the replay viewer are omniscient: they receive every seat's
//! view (the union is full knowledge of hands and tickets; deck order stays
//! hidden) and unredacted events.

use serde::{Deserialize, Serialize};
use ttr_engine::{Action, Event, FinalScore, Map, PlayerView, Ruleset};

use crate::Summary;

pub type GameId = u32;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SeatConfig {
    Human,
    /// A bot registry name (`ttr_bots::BOT_NAMES`).
    Bot(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameConfig {
    /// A map name from [`ServerMsg::Lobby`] (asset file stem, e.g. `"usa"`).
    pub map: String,
    pub ruleset: Ruleset,
    pub seats: Vec<SeatConfig>,
    /// `None` = server entropy. Either way the seed is recorded in the replay.
    pub seed: Option<u64>,
    /// Bot substituted for a human seat that disconnects or leaves mid-game.
    pub fallback_bot: String,
    /// Initial delay between bot moves, for spectating; `SetPace` adjusts it.
    pub pace_ms: u64,
}

/// A tournament to run via the server's launcher: the same knobs as the
/// `ttr-runner` CLI (the server spawns the runner binary with these args).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TournamentConfig {
    /// Map name (asset file stem), like [`GameConfig::map`].
    pub map: String,
    /// Distinct bot registry names, >= 2.
    pub bots: Vec<String>,
    /// `"melee"` or `"duel"`.
    pub mode: String,
    /// Seats per melee game (ignored for duel).
    pub players: u8,
    pub ruleset: Ruleset,
    /// Total game budget (the runner rounds up to whole paired blocks).
    pub games: u64,
    /// `None` = server entropy, recorded in the output either way.
    pub seed: Option<u64>,
}

/// A launched tournament job in the lobby listing. Progress is the number
/// of replay files the runner has written so far; `total` is the requested
/// budget (the runner may round it up, so `done` can end above `total`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TournamentInfo {
    /// Output directory name under the replays dir.
    pub name: String,
    pub done: u64,
    pub total: u64,
    pub finished: bool,
    /// Runner exited nonzero (see `runner.log` in the output directory).
    pub failed: bool,
}

/// A parsed `summary.json` found under the replays dir, for the explorer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SummaryEntry {
    /// Directory name relative to the replays dir.
    pub name: String,
    pub summary: Summary,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameInfo {
    pub id: GameId,
    pub map: String,
    /// Bot registry name or `"human"` per seat.
    pub seats: Vec<String>,
    /// Human seats not yet filled; the game starts once these are empty.
    pub open_seats: Vec<u8>,
    pub over: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMsg {
    /// Re-request the lobby listing (it is also pushed on connect).
    ListLobby,
    /// Create a game; the creator is auto-seated at the first human seat,
    /// or attached as a spectator if there is none.
    CreateGame { config: GameConfig },
    /// `seat: None` joins as a spectator.
    Join { game: GameId, seat: Option<u8> },
    Act { action: Action },
    SetPace { ms: u64 },
    /// Leave the current game or replay. A vacated human seat in a running
    /// game is taken over by the fallback bot, exactly like a disconnect.
    Leave,
    /// `name` is a path from [`ServerMsg::Lobby`]'s replay list.
    LoadReplay { name: String },
    /// Scrub the loaded replay to the state after the first `index` actions.
    Seek { index: u32 },
    /// Attach a human note to position `index` of the loaded replay ("what
    /// should have been done here"). Empty text deletes the note. Persisted
    /// in a sidecar file next to the replay, never in the replay itself.
    Annotate { index: u32, text: String },
    /// Launch `ttr-runner` as a subprocess; progress appears in the lobby's
    /// tournament list and the summary in the explorer when it finishes.
    StartTournament { config: TournamentConfig },
}

/// An applied action with its seat and the acting bot's annotation: the
/// action at a replay position, and the `last` field on live state pushes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionView {
    pub seat: u8,
    pub action: Action,
    pub note: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMsg {
    Lobby {
        maps: Vec<String>,
        bots: Vec<String>,
        games: Vec<GameInfo>,
        replays: Vec<String>,
        /// Parsed `summary.json` files under the replays dir (explorer data).
        summaries: Vec<SummaryEntry>,
        /// Tournaments launched by this server, running or finished.
        tournaments: Vec<TournamentInfo>,
    },
    /// Sent on being attached to a game (as creator, joiner, or spectator).
    /// `seat: None` = spectating. The map arrives validated by construction.
    GameStarted {
        game: GameId,
        map: Box<Map>,
        ruleset: Ruleset,
        seat: Option<u8>,
        seats: Vec<String>,
    },
    /// Pushed to each seated client after every applied action (and on
    /// attach). `legal` is non-empty iff it is this client's turn to act.
    /// `last` is the action that produced this state (`None` before the
    /// first action) with the bot note stripped: notes discuss the bot's
    /// hidden hand and tickets, which opponents may not see.
    State {
        view: PlayerView,
        legal: Vec<Action>,
        last: Option<ActionView>,
    },
    /// Spectator counterpart of `State`: one view per seat, and the
    /// producing action with its bot note intact (spectators are omniscient).
    SpectatorState {
        views: Vec<PlayerView>,
        last: Option<ActionView>,
    },
    /// Pushed to everyone attached to a not-yet-started game whenever its
    /// open human seats change (a player joined or left). The game starts —
    /// first `State`/`SpectatorState` push — once `open` is empty.
    SeatsUpdate { open: Vec<u8> },
    /// What `apply` returned, redacted per recipient (unredacted for
    /// spectators). Supplementary to `State`; clients need not apply them.
    Events { events: Vec<Event> },
    GameOver { scores: Vec<FinalScore> },
    ReplayLoaded {
        map: Box<Map>,
        ruleset: Ruleset,
        seats: Vec<String>,
        num_actions: u32,
        /// `(seat, action)` per position, notes stripped: the client builds
        /// jump-to-decision navigation from this without a `Seek` per probe.
        actions: Vec<(u8, Action)>,
        /// Human annotations as `(position, text)` pairs, from the sidecar
        /// notes file. (A map keyed by `u32` would not survive the wire:
        /// this enum's internal tag makes serde buffer the content, which
        /// loses JSON's string-key-to-integer coercion.)
        notes: Vec<(u32, String)>,
    },
    /// Scrub result: the state after `index` actions, all seats' views, and
    /// the action that produced this state (`None` at index 0).
    ReplayState {
        index: u32,
        views: Vec<PlayerView>,
        last: Option<ActionView>,
    },
    Error { message: String },
}
