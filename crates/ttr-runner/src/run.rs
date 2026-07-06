//! Tournament execution: expand the config into game specs (paired seeds ×
//! seat rotations × lineups), play them on a worker pool, write replays and
//! the summary. Everything is a pure function of the config — bot seeds
//! derive from (game seed, seat), so results are independent of thread count.

use std::error::Error;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use ttr_bots::{Bot, create_bot};
use ttr_engine::{FinalScore, GameRng, GameState, Map, Ruleset};

use crate::lineup::{duel_lineups, melee_lineups, rotations};
use crate::replay::{REPLAY_SCHEMA, ReplayLine, write_jsonl};
use crate::summary::{Summary, summarize, win_shares};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Melee,
    Duel,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Melee => "melee",
            Mode::Duel => "duel",
        }
    }
}

pub struct Config {
    pub map: Map,
    /// The map asset in source form, embedded into every replay header.
    pub map_json: serde_json::Value,
    pub ruleset: Ruleset,
    /// Distinct bot registry names; lineups are multisets over this pool.
    pub pool: Vec<String>,
    pub mode: Mode,
    pub players: u8,
    /// Total game budget; rounded up to whole paired blocks.
    pub games: u64,
    pub seed: u64,
    pub out: PathBuf,
    pub threads: usize,
}

pub struct GameSpec {
    pub index: usize,
    /// Pool index per seat.
    pub seats: Vec<usize>,
    pub seed: u64,
}

pub struct GameResult {
    pub seats: Vec<usize>,
    pub scores: Vec<FinalScore>,
    pub win_shares: Vec<f64>,
}

pub fn run_tournament(config: &Config) -> Result<Summary, Box<dyn Error>> {
    let lineups = match config.mode {
        Mode::Melee => melee_lineups(config.pool.len(), config.players as usize),
        Mode::Duel => duel_lineups(config.pool.len()),
    };
    if lineups.is_empty() {
        return Err("no lineups: need at least two distinct bots".into());
    }
    // One block = every lineup in every distinct seat rotation, all sharing
    // one game seed (the paired-seeds design).
    let block: Vec<Vec<usize>> = lineups.iter().flat_map(|l| rotations(l)).collect();
    let num_seeds = config.games.div_ceil(block.len() as u64);
    let mut seed_rng = GameRng::seed_from_u64(config.seed);
    let seeds: Vec<u64> = (0..num_seeds).map(|_| seed_rng.next_u64()).collect();

    let specs: Vec<GameSpec> = seeds
        .iter()
        .flat_map(|&seed| block.iter().map(move |seats| (seats.clone(), seed)))
        .enumerate()
        .map(|(index, (seats, seed))| GameSpec { index, seats, seed })
        .collect();

    std::fs::create_dir_all(&config.out)?;

    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<Option<GameResult>>> =
        Mutex::new((0..specs.len()).map(|_| None).collect());
    let io_error: Mutex<Option<std::io::Error>> = Mutex::new(None);
    let workers = config.threads.clamp(1, specs.len().max(1));
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= specs.len() || io_error.lock().unwrap().is_some() {
                        break;
                    }
                    let spec = &specs[i];
                    let (lines, result) = play_game(config, spec);
                    let path = config.out.join(format!("game-{:05}.jsonl", spec.index));
                    if let Err(e) = write_jsonl(&path, &lines) {
                        *io_error.lock().unwrap() = Some(e);
                        break;
                    }
                    results.lock().unwrap()[i] = Some(result);
                }
            });
        }
    });
    if let Some(e) = io_error.into_inner().unwrap() {
        return Err(Box::new(e));
    }

    let results: Vec<GameResult> = results
        .into_inner()
        .unwrap()
        .into_iter()
        .map(|r| r.expect("all games played"))
        .collect();
    let summary = summarize(config, &results);
    let summary_path = config.out.join("summary.json");
    std::fs::write(&summary_path, serde_json::to_string_pretty(&summary)?)?;
    Ok(summary)
}

pub fn play_game(config: &Config, spec: &GameSpec) -> (Vec<ReplayLine>, GameResult) {
    let map = &config.map;
    let seat_names: Vec<String> = spec.seats.iter().map(|&b| config.pool[b].clone()).collect();
    let mut bots: Vec<Box<dyn Bot>> = spec
        .seats
        .iter()
        .enumerate()
        .map(|(seat, &b)| {
            create_bot(&config.pool[b], map, bot_seed(spec.seed, seat)).expect("known bot name")
        })
        .collect();

    let mut lines = vec![ReplayLine::Header {
        schema: REPLAY_SCHEMA,
        map_name: map.name.clone(),
        map: config.map_json.clone(),
        ruleset: config.ruleset,
        seed: spec.seed,
        seats: seat_names.clone(),
        mode: config.mode.as_str().to_string(),
    }];

    let mut state = GameState::new(map, spec.seats.len() as u8, spec.seed);
    let mut steps = 0u32;
    while !state.is_over() {
        steps += 1;
        assert!(
            steps <= 20_000,
            "runaway game (seed {}, seats {seat_names:?})",
            spec.seed
        );
        let legal = state.legal_actions(map, &config.ruleset);
        let seat = state.current;
        let view = state.view(seat);
        let t0 = Instant::now();
        let action = bots[seat as usize].act(map, &view, &legal, None);
        let elapsed_us = t0.elapsed().as_micros() as u64;
        assert!(
            legal.contains(&action),
            "bot {:?} (seat {seat}) chose illegal {action:?}",
            seat_names[seat as usize]
        );
        state
            .apply(map, &config.ruleset, action)
            .expect("legal action applies");
        lines.push(ReplayLine::Action {
            seat,
            action,
            elapsed_us,
            note: bots[seat as usize].note(),
        });
    }

    let scores = state.final_scores.clone().expect("scores at game over");
    let shares = win_shares(&scores);
    let routes_claimed = (0..spec.seats.len())
        .map(|s| {
            state
                .route_owner
                .iter()
                .filter(|o| **o == Some(s as u8))
                .count() as u8
        })
        .collect();
    lines.push(ReplayLine::End {
        scores: scores.clone(),
        win_shares: shares.clone(),
        routes_claimed,
    });
    let result = GameResult {
        seats: spec.seats.clone(),
        scores,
        win_shares: shares,
    };
    (lines, result)
}

/// Per-(game, seat) bot seed: deterministic, uncorrelated with the game seed
/// that drives the deck (so a bot cannot accidentally "know" the shuffle).
pub fn bot_seed(game_seed: u64, seat: usize) -> u64 {
    splitmix64(game_seed ^ (seat as u64 + 1).wrapping_mul(0xA24B_AED4_963E_E407))
}

fn splitmix64(x: u64) -> u64 {
    let mut z = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}
