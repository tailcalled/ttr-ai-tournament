//! Play-mode input: indexing the legal-action list for the renderer, the
//! payment chooser (a claimed route with several affordable payments), and
//! the ticket-keep chooser. All actions sent to the server come verbatim
//! from the legal list, mirroring the bot contract.

use std::collections::HashMap;

use ttr_engine::{Action, Map, RouteId, TicketId};
use ttr_protocol::ClientMsg;

use crate::dom::El;
use crate::fmt;

/// The legal list broken up by what the renderer needs to know.
#[derive(Default)]
pub struct LegalIndex {
    pub claims: HashMap<RouteId, Vec<Action>>,
    /// Face-up row indices that may be drawn.
    pub faceup: Vec<u8>,
    pub blind: bool,
    pub tickets: bool,
    pub pass: bool,
    /// Legal `KeepTickets` bitmasks.
    pub keeps: Vec<u8>,
}

pub fn index_legal(legal: &[Action]) -> LegalIndex {
    let mut ix = LegalIndex::default();
    for a in legal {
        match *a {
            Action::ClaimRoute { route, .. } => ix.claims.entry(route).or_default().push(*a),
            Action::DrawFaceUp(i) => ix.faceup.push(i),
            Action::DrawBlind => ix.blind = true,
            Action::DrawTickets => ix.tickets = true,
            Action::KeepTickets(mask) => ix.keeps.push(mask),
            Action::Pass => ix.pass = true,
        }
    }
    ix
}

/// The legal payments for one route.
pub fn claims_for(legal: &[Action], route: RouteId) -> Vec<Action> {
    legal
        .iter()
        .filter(|a| matches!(a, Action::ClaimRoute { route: r, .. } if *r == route))
        .copied()
        .collect()
}

/// Serialized `Act` message for a `data-send` attribute.
pub fn send_act(action: Action) -> String {
    serde_json::to_string(&ClientMsg::Act { action }).expect("wire types serialize")
}

/// Modal listing the payment options for `route`. Clicking the backdrop
/// cancels (`data-ui="close"`).
pub fn payment_chooser(map: &Map, route: RouteId, options: &[Action]) -> El {
    let r = &map.routes[route as usize];
    let mut modal = El::new("div")
        .class("modal chooser")
        .attr("data-ui", "noop")
        .child(
            El::new("h3").text(&format!(
                "Claim {} ({}, {})",
                fmt::route_name(map, route),
                fmt::color_name(r.color),
                r.length
            )),
        );
    for opt in options {
        let Action::ClaimRoute { color, locos, .. } = *opt else {
            continue;
        };
        modal = modal.child(
            El::new("button")
                .class("pay")
                .attr("data-send", &send_act(*opt))
                .text(&fmt::payment_label(r.length, color, locos)),
        );
    }
    let modal = modal.child(
        El::new("button")
            .class("cancel")
            .attr("data-ui", "close")
            .text("Cancel"),
    );
    El::new("div")
        .class("overlay")
        .attr("data-ui", "close")
        .child(modal)
}

/// Sidebar panel for the keep-tickets choice (not a modal: the map must
/// stay visible while weighing tickets, and hovering an option highlights
/// its cities and a cheapest path on the board). It cannot be dismissed —
/// a `KeepTickets` is the only legal move. `sel` is the checkbox bitmask.
pub fn ticket_chooser(
    map: &Map,
    seat: u8,
    drawn: &[TicketId],
    min_keep: u8,
    sel: u8,
    keeps: &[u8],
    in_setup: bool,
) -> El {
    let title = if in_setup {
        "Choose your starting tickets"
    } else {
        "Choose tickets to keep"
    };
    let mut panel = El::new("div")
        .class("chooser-panel")
        .child(El::new("h3").text(title));
    for (i, &t) in drawn.iter().enumerate() {
        let ticket = &map.tickets[t as usize];
        let on = sel & (1 << i) != 0;
        panel = panel.child(
            El::new("button")
                .class(if on { "tick on" } else { "tick" })
                .attr("data-ui", &format!("ticket:{i}"))
                .attr("data-hover", &format!("ticket:{t}:{seat}"))
                .text(&format!(
                    "{} {} – {} ({})",
                    if on { "☑" } else { "☐" },
                    map.cities[ticket.from as usize].name,
                    map.cities[ticket.to as usize].name,
                    ticket.points
                )),
        );
    }
    let ok = keeps.contains(&sel);
    panel
        .child(El::new("div").class("hint").text(&format!(
            "Keep at least {min_keep}; the rest go back under the deck. \
             Hover a ticket to see it on the map."
        )))
        .child(
            El::new("button")
                .class("confirm")
                .attr("data-ui", "keep")
                .attr_if(!ok, "disabled", "")
                .text(&format!("Keep {}", sel.count_ones())),
        )
}
