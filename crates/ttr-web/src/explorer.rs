//! Tournament explorer: summary tables for one or more runs. A single run
//! shows the full per-bot stats; several runs show win rate and mean score
//! side by side per bot — the comparison view for house-rule questions
//! ("does the loco rule reorder the bots? by how much?").

use ttr_protocol::SummaryEntry;

use crate::app::ExplorerScreen;
use crate::dom::El;

pub fn render(x: &ExplorerScreen) -> El {
    let mut root = El::new("div").class("lobby explorer").child(
        El::new("div")
            .class("lobby-head")
            .child(
                El::new("button")
                    .class("linkish")
                    .attr("data-ui", "backlobby")
                    .text("← Lobby"),
            )
            .child(El::new("h1").text("Tournament explorer")),
    );

    root = root.child(
        El::new("div")
            .class("panel")
            .child(El::new("h2").text("Runs"))
            .child(config_table(&x.entries)),
    );

    let table = if x.entries.len() == 1 {
        detail_table(&x.entries[0])
    } else {
        compare_table(&x.entries)
    };
    root.child(
        El::new("div")
            .class("panel wide")
            .child(El::new("h2").text("Results by bot"))
            .child(table),
    )
}

fn config_table(entries: &[SummaryEntry]) -> El {
    let mut table = El::new("table").class("scores").child(
        El::new("tr")
            .child(El::new("th").text("run"))
            .child(El::new("th").text("map"))
            .child(El::new("th").text("mode"))
            .child(El::new("th").text("players"))
            .child(El::new("th").text("loco rule"))
            .child(El::new("th").text("games"))
            .child(El::new("th").text("seed")),
    );
    for e in entries {
        let s = &e.summary;
        table = table.child(
            El::new("tr")
                .child(El::new("td").text(&e.name))
                .child(El::new("td").text(&s.map_name))
                .child(El::new("td").text(&s.mode))
                .child(El::new("td").text(&s.players.to_string()))
                .child(El::new("td").text(&s.locomotive_rule))
                .child(El::new("td").text(&s.games.to_string()))
                .child(El::new("td").text(&s.seed.to_string())),
        );
    }
    table
}

/// Bots in a stable, meaningful order: the first run's ranking, then any
/// bots only later runs know about.
fn bot_order(entries: &[SummaryEntry]) -> Vec<String> {
    let mut order: Vec<String> = Vec::new();
    for e in entries {
        for name in &e.summary.ranking {
            if !order.contains(name) {
                order.push(name.clone());
            }
        }
    }
    order
}

fn detail_table(e: &SummaryEntry) -> El {
    let mut table = El::new("table").class("scores").child(
        El::new("tr")
            .child(El::new("th").text("bot"))
            .child(El::new("th").text("seats"))
            .child(El::new("th").text("win%"))
            .child(El::new("th").text("mean score"))
            .child(El::new("th").text("route pts"))
            .child(El::new("th").text("ticket pts"))
            .child(El::new("th").text("tickets ✓"))
            .child(El::new("th").text("tickets ✗"))
            .child(El::new("th").text("longest")),
    );
    for name in &e.summary.ranking {
        let b = &e.summary.bots[name];
        table = table.child(
            El::new("tr")
                .child(El::new("td").text(name))
                .child(El::new("td").text(&b.seats_played.to_string()))
                .child(El::new("td").text(&format!("{:.1}%", b.win_rate * 100.0)))
                .child(El::new("td").class("total").text(&format!("{:.1}", b.mean_score)))
                .child(El::new("td").text(&format!("{:.1}", b.mean_route_points)))
                .child(El::new("td").text(&format!("{:.1}", b.mean_ticket_points)))
                .child(El::new("td").text(&format!("{:.2}", b.mean_tickets_completed)))
                .child(El::new("td").text(&format!("{:.2}", b.mean_tickets_failed)))
                .child(El::new("td").text(&format!("{:.1}", b.mean_longest_route))),
        );
    }
    table
}

fn compare_table(entries: &[SummaryEntry]) -> El {
    let mut head1 = El::new("tr").child(El::new("th").text(""));
    for e in entries {
        head1 = head1.child(
            El::new("th")
                .attr("colspan", "2")
                .class("run-head")
                .text(&e.name),
        );
    }
    let mut head2 = El::new("tr").child(El::new("th").text("bot"));
    for _ in entries {
        head2 = head2
            .child(El::new("th").text("win%"))
            .child(El::new("th").text("mean score"));
    }
    let mut table = El::new("table").class("scores").child(head1).child(head2);
    for name in bot_order(entries) {
        let mut row = El::new("tr").child(El::new("td").text(&name));
        for e in entries {
            match e.summary.bots.get(&name) {
                Some(b) => {
                    // Mark the run's winner: rankings differing across runs
                    // is exactly what the comparison is for.
                    let top = e.summary.ranking.first() == Some(&name);
                    row = row
                        .child(
                            El::new("td")
                                .class(if top { "total" } else { "" })
                                .text(&format!("{:.1}%", b.win_rate * 100.0)),
                        )
                        .child(El::new("td").text(&format!("{:.1}", b.mean_score)));
                }
                None => {
                    row = row
                        .child(El::new("td").class("hint").text("—"))
                        .child(El::new("td").class("hint").text("—"));
                }
            }
        }
        table = table.child(row);
    }
    table
}
