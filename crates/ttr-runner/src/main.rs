use std::path::PathBuf;

use ttr_engine::{LocoDrawRule, Map, Ruleset};
use ttr_runner::run::{Config, Mode, run_tournament};
use ttr_runner::summary::Summary;

const USAGE: &str = "\
ttr-runner: play a round-robin bot tournament and write JSONL replays.

Usage:
  ttr-runner --map <map.json> --bots <name,name,...> [options]

Options:
  --map PATH               map asset file (required)
  --bots NAMES             comma-separated distinct bot names (required, >= 2)
                           available: random, greedy, ticket
  --mode melee|duel        melee = N-player lineups, duel = 1v1 pairs [melee]
  --players N              seats per melee game, 2..=5 [4]
  --locomotive-rule RULE   official | unrestricted | second-blind [official]
  --games N                total game budget; rounded UP to whole paired
                           blocks (every lineup x every seat rotation sharing
                           each seed) [500]
  --seed N                 tournament seed; everything derives from it [42]
  --out DIR                output directory for replays + summary.json [replays]
  --threads N              worker threads [all cores]
";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args.iter().any(|a| a == "--help" || a == "-h") {
        print!("{USAGE}");
        return;
    }
    let config = match build_config(&args) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: {e}\n\n{USAGE}");
            std::process::exit(2);
        }
    };
    match run_tournament(&config) {
        Ok(summary) => print_summary(&config, &summary),
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    }
}

fn build_config(args: &[String]) -> Result<Config, String> {
    let mut map_path: Option<PathBuf> = None;
    let mut bots: Option<Vec<String>> = None;
    let mut mode = Mode::Melee;
    let mut players: Option<u8> = None;
    let mut rule = LocoDrawRule::Official;
    let mut games: u64 = 500;
    let mut seed: u64 = 42;
    let mut out = PathBuf::from("replays");
    let mut threads = std::thread::available_parallelism().map_or(1, |n| n.get());

    let mut it = args.iter();
    while let Some(flag) = it.next() {
        let value = it
            .next()
            .ok_or_else(|| format!("{flag} needs a value"))?
            .as_str();
        match flag.as_str() {
            "--map" => map_path = Some(PathBuf::from(value)),
            "--bots" => bots = Some(value.split(',').map(str::to_string).collect()),
            "--mode" => {
                mode = match value {
                    "melee" => Mode::Melee,
                    "duel" => Mode::Duel,
                    _ => return Err(format!("unknown mode {value:?}")),
                }
            }
            "--players" => {
                players = Some(value.parse().map_err(|_| format!("bad --players {value:?}"))?)
            }
            "--locomotive-rule" => {
                rule = match value {
                    "official" => LocoDrawRule::Official,
                    "unrestricted" => LocoDrawRule::Unrestricted,
                    "second-blind" => LocoDrawRule::SecondMustBeBlind,
                    _ => return Err(format!("unknown locomotive rule {value:?}")),
                }
            }
            "--games" => games = value.parse().map_err(|_| format!("bad --games {value:?}"))?,
            "--seed" => seed = value.parse().map_err(|_| format!("bad --seed {value:?}"))?,
            "--out" => out = PathBuf::from(value),
            "--threads" => {
                threads = value.parse().map_err(|_| format!("bad --threads {value:?}"))?
            }
            _ => return Err(format!("unknown flag {flag:?}")),
        }
    }

    let map_path = map_path.ok_or("--map is required")?;
    let pool = bots.ok_or("--bots is required")?;
    for name in &pool {
        if !ttr_bots::BOT_NAMES.contains(&name.as_str()) {
            return Err(format!(
                "unknown bot {name:?}; available: {}",
                ttr_bots::BOT_NAMES.join(", ")
            ));
        }
    }
    let mut deduped = pool.clone();
    deduped.sort();
    deduped.dedup();
    if deduped.len() != pool.len() {
        return Err("--bots must be distinct (lineups add duplicates themselves)".into());
    }
    if pool.len() < 2 {
        return Err("need at least two bots to compare".into());
    }
    let players = match mode {
        Mode::Duel => match players {
            None | Some(2) => 2,
            Some(n) => return Err(format!("duel is 2-player, got --players {n}")),
        },
        Mode::Melee => {
            let n = players.unwrap_or(4);
            if !(2..=5).contains(&n) {
                return Err(format!("--players must be 2..=5, got {n}"));
            }
            n
        }
    };
    if games == 0 {
        return Err("--games must be positive".into());
    }

    let map_text = std::fs::read_to_string(&map_path)
        .map_err(|e| format!("reading {}: {e}", map_path.display()))?;
    let map = Map::from_json(&map_text).map_err(|e| format!("{}: {e}", map_path.display()))?;
    let map_json: serde_json::Value =
        serde_json::from_str(&map_text).expect("already parsed as a map");

    Ok(Config {
        map,
        map_json,
        ruleset: Ruleset { loco_draw: rule },
        pool,
        mode,
        players,
        games,
        seed,
        out,
        threads,
    })
}

fn print_summary(config: &Config, summary: &Summary) {
    println!(
        "{} games ({} {}p, {}, seed {}) -> {}",
        summary.games,
        summary.mode,
        summary.players,
        summary.locomotive_rule,
        summary.seed,
        config.out.display()
    );
    println!(
        "{:<4} {:<10} {:>7} {:>11} {:>9} {:>9}",
        "rank", "bot", "win%", "mean score", "tickets+", "tickets-"
    );
    for (i, name) in summary.ranking.iter().enumerate() {
        let b = &summary.bots[name];
        println!(
            "{:<4} {:<10} {:>6.1}% {:>11.1} {:>9.2} {:>9.2}",
            i + 1,
            name,
            b.win_rate * 100.0,
            b.mean_score,
            b.mean_tickets_completed,
            b.mean_tickets_failed
        );
    }
}
