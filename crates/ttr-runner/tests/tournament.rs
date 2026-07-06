//! Lineup math, tie handling, and an end-to-end mini-tournament: results
//! must be identical across thread counts, and greedy must beat random.

use std::path::PathBuf;

use ttr_engine::{FinalScore, Map, Ruleset};
use ttr_runner::lineup::{duel_lineups, melee_lineups, rotations};
use ttr_runner::run::{Config, Mode, run_tournament};
use ttr_runner::summary::win_shares;

#[test]
fn melee_lineups_are_multisets_without_mirrors() {
    // 3 bots over 4 seats: C(3+4-1, 4) = 15 multisets, minus 3 pure mirrors.
    let lineups = melee_lineups(3, 4);
    assert_eq!(lineups.len(), 12);
    for l in &lineups {
        assert!(l.windows(2).all(|w| w[0] <= w[1]), "canonical order");
        assert!(l.iter().any(|&b| b != l[0]), "no pure mirrors");
    }
    assert_eq!(duel_lineups(3), vec![vec![0, 1], vec![0, 2], vec![1, 2]]);
}

#[test]
fn rotations_are_distinct_and_cyclic() {
    assert_eq!(rotations(&[0, 1]).len(), 2);
    assert_eq!(rotations(&[0, 0, 1, 2]).len(), 4);
    assert_eq!(rotations(&[0, 0, 1, 1]).len(), 4);
    assert_eq!(rotations(&[1, 1, 1]).len(), 1); // pure mirror collapses
}

fn score(total: i32, completed: u8, bonus: i32) -> FinalScore {
    FinalScore {
        route_points: total,
        ticket_points: 0,
        tickets_completed: completed,
        tickets_failed: 0,
        longest_route: 0,
        longest_route_bonus: bonus,
        total,
    }
}

#[test]
fn win_shares_use_official_tiebreakers() {
    // Clear winner on points.
    assert_eq!(win_shares(&[score(10, 0, 0), score(20, 0, 0)]), vec![0.0, 1.0]);
    // Tied points: most completed tickets wins.
    assert_eq!(win_shares(&[score(20, 2, 0), score(20, 1, 0)]), vec![1.0, 0.0]);
    // Tied points and tickets: the longest-route bonus holder wins.
    assert_eq!(win_shares(&[score(20, 1, 0), score(20, 1, 10)]), vec![0.0, 1.0]);
    // Residual tie splits the win.
    assert_eq!(
        win_shares(&[score(20, 1, 10), score(20, 1, 10), score(5, 0, 0)]),
        vec![0.5, 0.5, 0.0]
    );
}

fn test_config(out: PathBuf, threads: usize) -> Config {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/maps/testmap.json"
    );
    let text = std::fs::read_to_string(path).expect("test map file");
    Config {
        map: Map::from_json(&text).expect("valid test map"),
        map_json: serde_json::from_str(&text).expect("valid JSON"),
        ruleset: Ruleset::default(),
        pool: vec!["random".into(), "greedy".into()],
        mode: Mode::Melee,
        players: 3,
        games: 24,
        seed: 42,
        out,
        threads,
    }
}

#[test]
fn tournament_is_thread_count_independent_and_greedy_beats_random() {
    let base = std::env::temp_dir().join(format!("ttr-runner-test-{}", std::process::id()));
    let out1 = base.join("t1");
    let out4 = base.join("t4");
    let s1 = run_tournament(&test_config(out1.clone(), 1)).expect("run ok");
    let s4 = run_tournament(&test_config(out4.clone(), 4)).expect("run ok");
    assert_eq!(s1, s4, "summary must not depend on thread count");

    // 2 bots over 3 seats: 2 lineups x 3 rotations = block of 6;
    // 24 games / 6 = 4 seeds exactly.
    assert_eq!(s1.games, 24);
    assert!(out1.join("game-00023.jsonl").exists());
    assert!(out1.join("summary.json").exists());

    let greedy = &s1.bots["greedy"];
    let random = &s1.bots["random"];
    assert_eq!(greedy.seats_played + random.seats_played, 24 * 3);
    assert!(
        greedy.win_rate > random.win_rate + 0.2,
        "greedy {:.2} vs random {:.2}",
        greedy.win_rate,
        random.win_rate
    );

    std::fs::remove_dir_all(&base).ok();
}
