//! Uniform over the legal list. Doubles as the engine fuzzer.

use std::time::Duration;

use ttr_engine::{Action, GameRng, Map, PlayerView};

use crate::Bot;

pub struct RandomBot {
    rng: GameRng,
}

impl RandomBot {
    pub fn new(seed: u64) -> RandomBot {
        RandomBot {
            rng: GameRng::seed_from_u64(seed),
        }
    }
}

impl Bot for RandomBot {
    fn name(&self) -> &str {
        "random"
    }

    fn act(
        &mut self,
        _map: &Map,
        _view: &PlayerView,
        legal: &[Action],
        _budget: Option<Duration>,
    ) -> Action {
        legal[(self.rng.next_u64() % legal.len() as u64) as usize]
    }
}
