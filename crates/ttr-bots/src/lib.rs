//! The `Bot` trait and the initial strategy stable. Bots only ever pick from
//! the engine's legal-action list; they never construct actions from scratch.

use std::time::Duration;

use ttr_engine::{Action, Map, PlayerView};

mod greedy;
mod path;
mod random;
mod ticket;

pub use greedy::GreedyRouteBot;
pub use path::RouteGraph;
pub use random::RandomBot;
pub use ticket::TicketFocusBot;

pub trait Bot {
    fn name(&self) -> &str;

    /// Choose one of `legal`. `budget` is an advisory deadline for search
    /// bots; the heuristic bots ignore it.
    fn act(
        &mut self,
        map: &Map,
        view: &PlayerView,
        legal: &[Action],
        budget: Option<Duration>,
    ) -> Action;

    /// Annotation explaining the last `act`, stored per-action in replays.
    fn note(&self) -> Option<String> {
        None
    }
}

/// Registry names accepted by [`create_bot`] and the runner's `--bots` flag.
pub const BOT_NAMES: [&str; 3] = ["random", "greedy", "ticket"];

/// Construct a bot by registry name. Bots are created fresh per game: `map`
/// allows construction-time precomputation, and `seed` makes stochastic bots
/// deterministic per (game, seat) so whole tournaments replay bit-identically
/// regardless of thread scheduling.
pub fn create_bot(name: &str, map: &Map, seed: u64) -> Option<Box<dyn Bot>> {
    match name {
        "random" => Some(Box::new(RandomBot::new(seed))),
        "greedy" => Some(Box::new(GreedyRouteBot::new(map))),
        "ticket" => Some(Box::new(TicketFocusBot::new(map))),
        _ => None,
    }
}
