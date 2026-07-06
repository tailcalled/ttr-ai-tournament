//! A game is fully described by (ruleset, map, seed, action log): replaying
//! the log against a fresh state with the same seed must reproduce the game
//! exactly, including through a JSON round-trip of the log.

mod common;

use common::*;
use ttr_engine::*;

#[test]
fn replay_reproduces_identical_states() {
    let map = test_map();
    for seed in 0..50u64 {
        let ruleset = Ruleset {
            loco_draw: match seed % 3 {
                0 => LocoDrawRule::Official,
                1 => LocoDrawRule::Unrestricted,
                _ => LocoDrawRule::SecondMustBeBlind,
            },
        };
        let players = 2 + (seed % 4) as u8;

        // play a random game, recording the action log and every event
        let mut state = GameState::new(&map, players, seed);
        let mut rng = GameRng::seed_from_u64(seed.wrapping_mul(31));
        let mut log = Vec::new();
        let mut all_events = Vec::new();
        while !state.is_over() {
            let legal = state.legal_actions(&map, &ruleset);
            let action = pick(&mut rng, &legal);
            all_events.extend(state.apply(&map, &ruleset, action).unwrap());
            log.push(action);
        }

        // round-trip the log through JSON (the replay format)
        let json = serde_json::to_string(&log).unwrap();
        let log: Vec<Action> = serde_json::from_str(&json).unwrap();

        // replay: every intermediate state and event must match
        let mut replayed = GameState::new(&map, players, seed);
        let mut replay_events = Vec::new();
        for action in &log {
            replay_events.extend(replayed.apply(&map, &ruleset, *action).unwrap());
        }
        assert_eq!(state, replayed, "final states differ (seed={seed})");
        assert_eq!(all_events, replay_events, "event streams differ (seed={seed})");
        assert_eq!(state.final_scores, replayed.final_scores);
    }
}

#[test]
fn different_seeds_differ() {
    // sanity: the seed actually feeds the shuffle
    let map = test_map();
    let a = GameState::new(&map, 2, 1);
    let b = GameState::new(&map, 2, 2);
    assert_ne!(a.deck, b.deck);
}
