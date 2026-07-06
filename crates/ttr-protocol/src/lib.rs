//! Shared wire and replay formats: the JSONL replay schema (written by the
//! runner and the server, read by the server's replay scrubber) and the
//! websocket protocol between `ttr-server` and its clients. Pure serde data —
//! no IO, no async — so it compiles for both native and WASM.

mod replay;
mod summary;
mod wire;

pub use replay::{REPLAY_SCHEMA, ReplayLine, win_shares, write_jsonl};
pub use summary::{BotSummary, Summary};
pub use wire::{
    ActionView, ClientMsg, GameConfig, GameId, GameInfo, SeatConfig, ServerMsg, SummaryEntry,
    TournamentConfig, TournamentInfo,
};
