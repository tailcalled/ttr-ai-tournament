//! Shared server state: the game registry and the lobby listing (maps, bots,
//! running games, replay files).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64};
use std::sync::{Arc, Mutex};

use tokio::sync::mpsc;
use ttr_protocol::{GameId, GameInfo, ServerMsg};

use crate::game::GameCmd;

pub struct GameHandle {
    pub cmds: mpsc::UnboundedSender<GameCmd>,
    pub info: Arc<Mutex<GameInfo>>,
}

pub struct AppState {
    pub maps_dir: PathBuf,
    pub replays_dir: PathBuf,
    pub games: Mutex<HashMap<GameId, GameHandle>>,
    pub next_game_id: AtomicU32,
    pub next_client_id: AtomicU64,
}

impl AppState {
    pub fn new(maps_dir: PathBuf, replays_dir: PathBuf) -> AppState {
        AppState {
            maps_dir,
            replays_dir,
            games: Mutex::new(HashMap::new()),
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
        }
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
