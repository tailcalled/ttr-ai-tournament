//! Replay format: one JSONL file per game. The header embeds the complete map
//! in source form (via `Map`'s round-tripping serde), so a replay is
//! self-contained even if the map asset is later edited; deserializing the
//! header re-validates the map.

use serde::{Deserialize, Serialize};
use ttr_engine::{Action, FinalScore, Map, Ruleset};

pub const REPLAY_SCHEMA: u32 = 1;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ReplayLine {
    Header {
        schema: u32,
        map_name: String,
        /// The full map; serializes to the same source form as the asset file.
        map: Map,
        ruleset: Ruleset,
        seed: u64,
        /// Bot registry name (or `"human"`) per seat.
        seats: Vec<String>,
        mode: String,
    },
    Action {
        seat: u8,
        action: Action,
        elapsed_us: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        note: Option<String>,
    },
    End {
        scores: Vec<FinalScore>,
        /// 1/k for each of the k winners after official tiebreakers
        /// (score, then tickets completed, then longest-route bonus).
        win_shares: Vec<f64>,
        routes_claimed: Vec<u8>,
    },
}

/// 1/k to each of the k winners. Official tiebreakers: highest score, then
/// most completed tickets, then holding the longest-route bonus; a residual
/// tie splits the win. Lives with the replay format because `End` lines
/// record it; the runner's summaries and the server both use it.
pub fn win_shares(scores: &[FinalScore]) -> Vec<f64> {
    let key = |s: &FinalScore| (s.total, s.tickets_completed, s.longest_route_bonus);
    let best = scores.iter().map(key).max().expect("at least one player");
    let winners = scores.iter().filter(|s| key(s) == best).count();
    scores
        .iter()
        .map(|s| if key(s) == best { 1.0 / winners as f64 } else { 0.0 })
        .collect()
}

pub fn write_jsonl(path: &std::path::Path, lines: &[ReplayLine]) -> std::io::Result<()> {
    use std::io::Write;
    let mut w = std::io::BufWriter::new(std::fs::File::create(path)?);
    for line in lines {
        serde_json::to_writer(&mut w, line)?;
        w.write_all(b"\n")?;
    }
    Ok(())
}
