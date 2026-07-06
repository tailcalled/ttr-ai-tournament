//! Aggregate results into `summary.json`: per-bot win rates (fractional
//! shares for ties after official tiebreakers) and mean scores.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use ttr_engine::FinalScore;

use crate::run::{Config, GameResult};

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

/// 1/k to each of the k winners. Official tiebreakers: highest score, then
/// most completed tickets, then holding the longest-route bonus; a residual
/// tie splits the win.
pub fn win_shares(scores: &[FinalScore]) -> Vec<f64> {
    let key = |s: &FinalScore| (s.total, s.tickets_completed, s.longest_route_bonus);
    let best = scores.iter().map(key).max().expect("at least one player");
    let winners = scores.iter().filter(|s| key(s) == best).count();
    scores
        .iter()
        .map(|s| if key(s) == best { 1.0 / winners as f64 } else { 0.0 })
        .collect()
}

pub fn summarize(config: &Config, results: &[GameResult]) -> Summary {
    #[derive(Default)]
    struct Acc {
        seats: u64,
        shares: f64,
        score: i64,
        route_points: i64,
        ticket_points: i64,
        completed: u64,
        failed: u64,
        longest: u64,
    }
    let mut accs: BTreeMap<&str, Acc> = BTreeMap::new();
    for r in results {
        for (seat, &b) in r.seats.iter().enumerate() {
            let acc = accs.entry(config.pool[b].as_str()).or_default();
            let s = &r.scores[seat];
            acc.seats += 1;
            acc.shares += r.win_shares[seat];
            acc.score += s.total as i64;
            acc.route_points += s.route_points as i64;
            acc.ticket_points += s.ticket_points as i64;
            acc.completed += s.tickets_completed as u64;
            acc.failed += s.tickets_failed as u64;
            acc.longest += s.longest_route as u64;
        }
    }

    let bots: BTreeMap<String, BotSummary> = accs
        .into_iter()
        .map(|(name, a)| {
            let n = a.seats as f64;
            (
                name.to_string(),
                BotSummary {
                    seats_played: a.seats,
                    win_rate: a.shares / n,
                    mean_score: a.score as f64 / n,
                    mean_route_points: a.route_points as f64 / n,
                    mean_ticket_points: a.ticket_points as f64 / n,
                    mean_tickets_completed: a.completed as f64 / n,
                    mean_tickets_failed: a.failed as f64 / n,
                    mean_longest_route: a.longest as f64 / n,
                },
            )
        })
        .collect();

    let mut ranking: Vec<String> = bots.keys().cloned().collect();
    ranking.sort_by(|a, b| {
        bots[b]
            .win_rate
            .partial_cmp(&bots[a].win_rate)
            .expect("win rates are finite")
            .then_with(|| a.cmp(b))
    });

    Summary {
        map_name: config.map.name.clone(),
        mode: config.mode.as_str().to_string(),
        locomotive_rule: rule_name(config.ruleset.loco_draw),
        players: config.players,
        games: results.len() as u64,
        seed: config.seed,
        bots,
        ranking,
    }
}

fn rule_name(rule: ttr_engine::LocoDrawRule) -> String {
    serde_json::to_value(rule)
        .expect("enum serializes")
        .as_str()
        .expect("string variant")
        .to_string()
}
