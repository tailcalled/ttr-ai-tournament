//! The `Bot` trait and the initial strategy stable. Bots only ever pick from
//! the engine's legal-action list; they never construct actions from scratch.

use std::time::Duration;

use ttr_engine::{Action, Map, PlayerView};

mod greedy;
mod longpaths;
mod path;
mod random;
mod ticket;

pub use greedy::GreedyRouteBot;
pub use longpaths::LongPathsBot;
pub use path::RouteGraph;
pub use random::RandomBot;
pub use ticket::TicketFocusBot;

/// `Send` because the server moves bots into `spawn_blocking` closures; all
/// bots are plain data plus an RNG, so this costs nothing.
pub trait Bot: Send {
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
pub const BOT_NAMES: [&str; 4] = ["random", "greedy", "ticket", "longpaths"];

/// Construct a bot by registry name. Bots are created fresh per game: `map`
/// allows construction-time precomputation, and `seed` makes stochastic bots
/// deterministic per (game, seat) so whole tournaments replay bit-identically
/// regardless of thread scheduling.
pub fn create_bot(name: &str, map: &Map, seed: u64) -> Option<Box<dyn Bot>> {
    match name {
        "random" => Some(Box::new(RandomBot::new(seed))),
        "greedy" => Some(Box::new(GreedyRouteBot::new(map))),
        "ticket" => Some(Box::new(TicketFocusBot::new(map))),
        "longpaths" => Some(Box::new(LongPathsBot::new(map))),
        _ => None,
    }
}

/// Per-(game, seat) bot seed: deterministic, uncorrelated with the game seed
/// that drives the deck (so a bot cannot accidentally "know" the shuffle).
/// Shared by the tournament runner and the server so a live game and a
/// simulated game with the same seed use identical bots.
pub fn bot_seed(game_seed: u64, seat: usize) -> u64 {
    splitmix64(game_seed ^ (seat as u64 + 1).wrapping_mul(0xA24B_AED4_963E_E407))
}

fn splitmix64(x: u64) -> u64 {
    let mut z = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}
