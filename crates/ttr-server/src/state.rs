//! Shared server state: the game registry, launched tournament jobs, and
//! the lobby listing (maps, bots, running games, replay files, summaries).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64};
use std::sync::{Arc, Mutex};

use tokio::sync::mpsc;
use ttr_protocol::{GameId, GameInfo, ServerMsg, Summary, SummaryEntry, TournamentInfo};

use crate::game::GameCmd;

pub struct GameHandle {
    pub cmds: mpsc::UnboundedSender<GameCmd>,
    pub info: Arc<Mutex<GameInfo>>,
}

/// A `ttr-runner` subprocess launched by this server. Progress is derived
/// at query time by counting replay files in its output directory.
pub struct TournamentJob {
    /// Output directory name under the replays dir.
    pub name: String,
    /// Requested game budget (the runner may round it up).
    pub total: u64,
    /// `(finished, failed)`, set by the task waiting on the child process.
    pub status: Arc<Mutex<(bool, bool)>>,
}

pub struct AppState {
    pub maps_dir: PathBuf,
    pub replays_dir: PathBuf,
    pub games: Mutex<HashMap<GameId, GameHandle>>,
    pub tournaments: Mutex<Vec<TournamentJob>>,
    pub next_game_id: AtomicU32,
    pub next_client_id: AtomicU64,
}

impl AppState {
    pub fn new(maps_dir: PathBuf, replays_dir: PathBuf) -> AppState {
        AppState {
            maps_dir,
            replays_dir,
            games: Mutex::new(HashMap::new()),
            tournaments: Mutex::new(Vec::new()),
            next_game_id: AtomicU32::new(1),
            next_client_id: AtomicU64::new(1),
        }
    }

    pub fn lobby_msg(&self) -> ServerMsg {
        let mut games: Vec<GameInfo> = self
            .games
            .lock()
            .unwrap()
            .values()
            .map(|h| h.info.lock().unwrap().clone())
            .collect();
        games.sort_by_key(|g| g.id);
        ServerMsg::Lobby {
            maps: list_stems(&self.maps_dir, "json"),
            bots: ttr_bots::BOT_NAMES.iter().map(|s| s.to_string()).collect(),
            games,
            replays: list_replays(&self.replays_dir),
            summaries: list_summaries(&self.replays_dir),
            tournaments: self.tournament_infos(),
        }
    }

    fn tournament_infos(&self) -> Vec<TournamentInfo> {
        self.tournaments
            .lock()
            .unwrap()
            .iter()
            .map(|job| {
                let (finished, failed) = *job.status.lock().unwrap();
                let dir = self.replays_dir.join(&job.name);
                let done = std::fs::read_dir(&dir)
                    .map(|entries| {
                        entries
                            .flatten()
                            .filter(|e| e.path().extension().is_some_and(|x| x == "jsonl"))
                            .count() as u64
                    })
                    .unwrap_or(0);
                TournamentInfo {
                    name: job.name.clone(),
                    done,
                    total: job.total,
                    finished,
                    failed,
                }
            })
            .collect()
    }
}

fn list_stems(dir: &Path, ext: &str) -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == ext)
                && let Some(stem) = p.file_stem().and_then(|s| s.to_str())
            {
                out.push(stem.to_string());
            }
        }
    }
    out.sort();
    out
}

/// Relative paths of `.jsonl` files under the replays dir, a few levels deep
/// (tournament runs write into subdirectories).
fn list_replays(root: &Path) -> Vec<String> {
    fn walk(root: &Path, dir: &Path, depth: u32, out: &mut Vec<String>) {
        if depth > 3 {
            return;
        }
        if let Ok(entries) = std::fs::read_dir(dir) {
            for e in entries.flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(root, &p, depth + 1, out);
                } else if p.extension().is_some_and(|x| x == "jsonl")
                    && let Ok(rel) = p.strip_prefix(root)
                    && let Some(s) = rel.to_str()
                {
                    out.push(s.to_string());
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, 0, &mut out);
    out.sort();
    out
}

/// Parsed `summary.json` files under the replays dir (same depth limit as
/// the replay walk), named by their directory relative to the root.
fn list_summaries(root: &Path) -> Vec<SummaryEntry> {
    fn walk(root: &Path, dir: &Path, depth: u32, out: &mut Vec<SummaryEntry>) {
        if depth > 3 {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(root, &p, depth + 1, out);
            } else if p.file_name().is_some_and(|n| n == "summary.json")
                && let Ok(text) = std::fs::read_to_string(&p)
                && let Ok(summary) = serde_json::from_str::<Summary>(&text)
                && let Some(name) = dir.strip_prefix(root).ok().and_then(|r| r.to_str())
            {
                out.push(SummaryEntry {
                    name: name.to_string(),
                    summary,
                });
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, 0, &mut out);
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}
