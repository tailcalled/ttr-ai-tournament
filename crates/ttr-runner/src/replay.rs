//! Replay format: one JSONL file per game. The header embeds the complete
//! source-form map JSON, so a replay is self-contained even if the map asset
//! is later edited; readers re-validate it through `Map::from_json`.

use serde::{Deserialize, Serialize};
use ttr_engine::{Action, FinalScore, Ruleset};

pub const REPLAY_SCHEMA: u32 = 1;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ReplayLine {
    Header {
        schema: u32,
        map_name: String,
        /// The full map, in the same source form as the JSON asset file.
        map: serde_json::Value,
        ruleset: Ruleset,
        seed: u64,
        /// Bot registry name per seat.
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

pub fn write_jsonl(path: &std::path::Path, lines: &[ReplayLine]) -> std::io::Result<()> {
    use std::io::Write;
    let mut w = std::io::BufWriter::new(std::fs::File::create(path)?);
    for line in lines {
        serde_json::to_writer(&mut w, line)?;
        w.write_all(b"\n")?;
    }
    Ok(())
}
