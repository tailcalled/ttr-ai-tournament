//! Tournament launcher: validates a [`TournamentConfig`] and spawns the
//! `ttr-runner` binary as a subprocess. The runner stays the single
//! implementation of lineups/pairing, the OS isolates its CPU use from the
//! live-game loops, and its stdout/stderr go to `runner.log` in the output
//! directory for post-mortems. Progress is read from the filesystem (replay
//! files appearing), so the server holds no channel to the child.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use ttr_engine::LocoDrawRule;
use ttr_protocol::TournamentConfig;

use crate::state::{AppState, TournamentJob};

pub fn start(app: &AppState, config: &TournamentConfig) -> Result<String, String> {
    let map_path = validate(app, config)?;
    let rule = match config.ruleset.loco_draw {
        LocoDrawRule::Official => "official",
        LocoDrawRule::Unrestricted => "unrestricted",
        LocoDrawRule::SecondMustBeBlind => "second-blind",
    };
    let seed = config.seed.unwrap_or_else(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as u64)
    });

    // Output directory: descriptive, unique via a numeric suffix if needed.
    let base = format!("{}-{}-{}-s{}", config.map, config.mode, rule, seed);
    let mut name = base.clone();
    let mut n = 1;
    while app.replays_dir.join(&name).exists() {
        n += 1;
        name = format!("{base}-{n}");
    }
    let out_dir = app.replays_dir.join(&name);
    std::fs::create_dir_all(&out_dir).map_err(|e| format!("creating {name:?}: {e}"))?;

    let log = std::fs::File::create(out_dir.join("runner.log"))
        .map_err(|e| format!("creating runner.log: {e}"))?;
    // Leave headroom for the server's own work while the tournament runs.
    let threads = std::thread::available_parallelism().map_or(1, |c| c.get().saturating_sub(2).max(1));
    let mut cmd = Command::new(runner_binary()?);
    cmd.arg("--map")
        .arg(&map_path)
        .arg("--bots")
        .arg(config.bots.join(","))
        .arg("--mode")
        .arg(&config.mode);
    if config.mode == "melee" {
        // Duel is always 2-player; the runner rejects an explicit override.
        cmd.arg("--players").arg(config.players.to_string());
    }
    let mut child = cmd
        .arg("--locomotive-rule")
        .arg(rule)
        .arg("--games")
        .arg(config.games.to_string())
        .arg("--seed")
        .arg(seed.to_string())
        .arg("--out")
        .arg(&out_dir)
        .arg("--threads")
        .arg(threads.to_string())
        .stdout(Stdio::from(log.try_clone().map_err(|e| e.to_string())?))
        .stderr(Stdio::from(log))
        .spawn()
        .map_err(|e| format!("spawning ttr-runner: {e}"))?;

    let status = Arc::new(Mutex::new((false, false)));
    app.tournaments.lock().unwrap().push(TournamentJob {
        name: name.clone(),
        total: config.games,
        status: status.clone(),
    });
    tokio::task::spawn_blocking(move || {
        let failed = !child.wait().map(|s| s.success()).unwrap_or(false);
        *status.lock().unwrap() = (true, failed);
    });
    Ok(name)
}

/// The runner ships next to the server binary (both are workspace bins).
/// The parent directory is also tried: test binaries live in
/// `target/debug/deps/` one level below the workspace bins.
fn runner_binary() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| format!("locating server binary: {e}"))?;
    let file = if cfg!(windows) { "ttr-runner.exe" } else { "ttr-runner" };
    let beside = exe.with_file_name(file);
    if beside.exists() {
        return Ok(beside);
    }
    if let Some(above) = exe.parent().and_then(|d| d.parent()) {
        let p = above.join(file);
        if p.exists() {
            return Ok(p);
        }
    }
    Err(format!(
        "ttr-runner binary not found at {} (build it alongside the server)",
        beside.display()
    ))
}

fn validate(app: &AppState, config: &TournamentConfig) -> Result<PathBuf, String> {
    if config.map.contains(['/', '\\']) || config.map.contains("..") {
        return Err(format!("bad map name {:?}", config.map));
    }
    let map_path = app.maps_dir.join(format!("{}.json", config.map));
    if !map_path.exists() {
        return Err(format!("no map {:?}", config.map));
    }
    if config.bots.len() < 2 {
        return Err("need at least two bots to compare".into());
    }
    let mut deduped = config.bots.clone();
    deduped.sort();
    deduped.dedup();
    if deduped.len() != config.bots.len() {
        return Err("tournament bots must be distinct".into());
    }
    for name in &config.bots {
        if !ttr_bots::BOT_NAMES.contains(&name.as_str()) {
            return Err(format!("unknown bot {name:?}"));
        }
    }
    match config.mode.as_str() {
        "melee" => {
            if !(2..=5).contains(&config.players) {
                return Err(format!("players must be 2..=5, got {}", config.players));
            }
        }
        "duel" => {}
        m => return Err(format!("unknown mode {m:?}")),
    }
    if config.games == 0 {
        return Err("games must be positive".into());
    }
    Ok(map_path)
}
