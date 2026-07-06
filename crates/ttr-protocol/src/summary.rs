//! Tournament aggregates: the shape of the runner's `summary.json`. Lives
//! here (not in `ttr-runner`) because the server ships summaries to the web
//! client's tournament explorer.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Summary {
    pub map_name: String,
    pub mode: String,
    pub locomotive_rule: String,
    pub players: u8,
    pub games: u64,
    pub seed: u64,
    pub bots: BTreeMap<String, BotSummary>,
    /// Bot names by descending win rate.
    pub ranking: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BotSummary {
    /// Seat-occupancies, not games: a bot seated twice in a melee counts twice.
    pub seats_played: u64,
    pub win_rate: f64,
    pub mean_score: f64,
    pub mean_route_points: f64,
    pub mean_ticket_points: f64,
    pub mean_tickets_completed: f64,
    pub mean_tickets_failed: f64,
    pub mean_longest_route: f64,
}
