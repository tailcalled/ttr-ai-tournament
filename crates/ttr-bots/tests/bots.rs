//! Every bot must play full games picking only legal actions, terminate, and
//! be deterministic for a fixed seed.

use ttr_bots::create_bot;
use ttr_engine::*;

fn test_map() -> Map {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/maps/testmap.json"
    );
    Map::from_json(&std::fs::read_to_string(path).expect("test map file")).expect("valid test map")
}

/// Play one full game; returns the action log and final totals.
fn play(map: &Map, ruleset: &Ruleset, names: &[&str], seed: u64) -> (Vec<Action>, Vec<i32>) {
    let mut bots: Vec<_> = names
        .iter()
        .enumerate()
        .map(|(seat, n)| create_bot(n, map, seed ^ (seat as u64 + 1)).expect("known bot"))
        .collect();
    let mut state = GameState::new(map, names.len() as u8, seed);
    let mut log = Vec::new();
    for _ in 0..20_000 {
        if state.is_over() {
            let scores = state
                .final_scores
                .as_ref()
                .expect("scores at game over")
                .iter()
                .map(|s| s.total)
                .collect();
            return (log, scores);
        }
        let legal = state.legal_actions(map, ruleset);
        let seat = state.current;
        let view = state.view(seat);
        let action = bots[seat as usize].act(map, &view, &legal, None);
        assert!(
            legal.contains(&action),
            "bot {:?} chose illegal {:?}; legal: {:?}",
            names[seat as usize],
            action,
            legal
        );
        state.apply(map, ruleset, action).expect("legal action applies");
        state.check_invariants(map).expect("invariants hold");
        log.push(action);
    }
    panic!("game did not terminate");
}

#[test]
fn all_bots_play_legal_terminating_games() {
    let map = test_map();
    let lineups: [&[&str]; 6] = [
        &["random", "greedy", "ticket"],
        &["greedy", "ticket"],
        &["random", "random", "greedy", "ticket"],
        &["ticket", "greedy", "ticket"],
        &["longpaths", "greedy", "ticket"],
        &["longpaths", "longpaths", "longpaths"],
    ];
    for rule in [
        LocoDrawRule::Official,
        LocoDrawRule::Unrestricted,
        LocoDrawRule::SecondMustBeBlind,
    ] {
        let ruleset = Ruleset { loco_draw: rule };
        for (i, lineup) in lineups.iter().enumerate() {
            for seed in 0..8 {
                play(&map, &ruleset, lineup, seed * 31 + i as u64);
            }
        }
    }
}

#[test]
fn bots_are_deterministic() {
    let map = test_map();
    let ruleset = Ruleset::default();
    for seed in [7, 42, 1234] {
        let a = play(&map, &ruleset, &["random", "greedy", "ticket", "longpaths"], seed);
        let b = play(&map, &ruleset, &["random", "greedy", "ticket", "longpaths"], seed);
        assert_eq!(a, b, "same seed must replay identically");
    }
}
