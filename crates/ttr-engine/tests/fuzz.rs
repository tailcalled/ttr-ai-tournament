//! Fuzz: thousands of seeded random games must terminate with conservation
//! invariants held at every step, and the legal-action list must agree with
//! what `apply` accepts.

mod common;

use common::*;
use ttr_engine::*;

const MAX_ACTIONS_PER_GAME: usize = 5_000;

fn games_to_play() -> u64 {
    std::env::var("FUZZ_GAMES")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(10_000)
}

fn run_random_game(map: &Map, ruleset: &Ruleset, players: u8, seed: u64) -> GameState {
    let mut state = GameState::new(map, players, seed);
    let mut rng = GameRng::seed_from_u64(seed ^ 0xF00D);
    let mut steps = 0usize;
    while !state.is_over() {
        assert!(
            steps < MAX_ACTIONS_PER_GAME,
            "game did not terminate (players={players}, seed={seed})"
        );
        let legal = state.legal_actions(map, ruleset);
        assert!(!legal.is_empty(), "no legal actions but game not over");

        // Sampled cross-check: every listed action must be accepted, and a
        // handful of arbitrary actions must be accepted iff listed.
        if steps.is_multiple_of(61) {
            for &a in &legal {
                let mut clone = state.clone();
                clone
                    .apply(map, ruleset, a)
                    .unwrap_or_else(|e| panic!("legal action {a:?} rejected: {e}"));
            }
            for probe in probe_actions(&mut rng, map) {
                let listed = legal.contains(&probe);
                let accepted = state.clone().apply(map, ruleset, probe).is_ok();
                assert_eq!(
                    listed, accepted,
                    "legality mismatch for {probe:?} (listed={listed}, seed={seed})"
                );
            }
        }

        let action = pick(&mut rng, &legal);
        state.apply(map, ruleset, action).unwrap();
        state
            .check_invariants(map)
            .unwrap_or_else(|e| panic!("invariant broken after {action:?} (seed={seed}): {e}"));
        steps += 1;
    }
    assert!(state.final_scores.is_some());
    state
}

/// A few arbitrary (mostly illegal) actions to probe legality agreement.
fn probe_actions(rng: &mut GameRng, map: &Map) -> Vec<Action> {
    let route = (rng.next_u64() % map.routes.len() as u64) as RouteId;
    let color = match rng.next_u64() % 9 {
        8 => None,
        c => Some(Color::ALL[c as usize]),
    };
    vec![
        Action::ClaimRoute {
            route,
            color,
            locos: (rng.next_u64() % 3) as u8,
        },
        Action::DrawFaceUp((rng.next_u64() % 6) as u8),
        Action::DrawBlind,
        Action::DrawTickets,
        Action::KeepTickets((rng.next_u64() % 8) as u8),
        Action::Pass,
    ]
}

#[test]
fn fuzz_random_games() {
    let map = test_map();
    let rulesets = [
        LocoDrawRule::Official,
        LocoDrawRule::Unrestricted,
        LocoDrawRule::SecondMustBeBlind,
    ];
    let mut games_ended_by_trains = 0u64;
    let n = games_to_play();
    for seed in 0..n {
        let ruleset = Ruleset {
            loco_draw: rulesets[(seed % 3) as usize],
        };
        let players = 2 + (seed % 4) as u8; // 2..=5
        let state = run_random_game(&map, &ruleset, players, seed);
        if state.turns_remaining == Some(0) {
            games_ended_by_trains += 1;
        }
    }
    // The final-round trigger must actually be exercised by the fuzz.
    assert!(
        games_ended_by_trains > n / 10,
        "too few games ended via the train-exhaustion trigger: {games_ended_by_trains}/{n}"
    );
}
