//! TicketFocusBot: work toward incomplete tickets along cheapest completion
//! paths, drafting the colors those routes need. Tickets that became
//! impossible (or too expensive for the trains left) are written off. When
//! every kept ticket is complete it draws fresh ones while trains allow;
//! otherwise it falls back to greedy route building.

use std::time::Duration;

use ttr_engine::{Action, Color, Map, PlayerView, RouteId, ViewPhase};

use crate::Bot;
use crate::path::{RouteGraph, best_claim, best_draw, choose_tickets, most_held, route_desc};

pub struct TicketFocusBot {
    graph: RouteGraph,
    note: Option<String>,
}

impl TicketFocusBot {
    pub fn new(map: &Map) -> TicketFocusBot {
        TicketFocusBot {
            graph: RouteGraph::new(map),
            note: None,
        }
    }
}

impl Bot for TicketFocusBot {
    fn name(&self) -> &str {
        "ticket"
    }

    fn note(&self) -> Option<String> {
        self.note.clone()
    }

    fn act(
        &mut self,
        map: &Map,
        view: &PlayerView,
        legal: &[Action],
        _budget: Option<Duration>,
    ) -> Action {
        if let ViewPhase::ChoosingTickets {
            drawn: Some(drawn),
            min_keep,
            ..
        } = &view.phase
        {
            let (action, note) = choose_tickets(&self.graph, map, view, drawn, *min_keep, true);
            self.note = Some(note);
            return action;
        }

        // Routes still needed by any live (completable within our trains) ticket.
        let trains = view.players[view.seat as usize].trains;
        let mut needed: Vec<RouteId> = Vec::new();
        let mut live = 0u32;
        let mut dead = 0u32;
        for &t in &view.tickets {
            let tk = &map.tickets[t as usize];
            match self.graph.cheapest_completion(map, view, tk.from, tk.to) {
                Some((0, _)) => {}
                Some((cost, routes)) if cost <= trains as u32 => {
                    live += 1;
                    needed.extend(routes);
                }
                _ => dead += 1,
            }
        }

        if !needed.is_empty() {
            if let Some(action) = best_claim(map, view, legal, |r| needed.contains(&r)) {
                let Action::ClaimRoute { route, .. } = action else {
                    unreachable!("best_claim returns claims")
                };
                self.note = Some(format!(
                    "claimed {} for {live} open ticket(s)",
                    route_desc(map, route)
                ));
                return action;
            }
            let wanted: Vec<Color> = needed
                .iter()
                .map(|&rid| match map.routes[rid as usize].color {
                    Some(c) => c,
                    None => most_held(&view.hand),
                })
                .collect();
            if let Some((action, how)) = best_draw(view, legal, &wanted) {
                self.note = Some(format!("{how}, drafting for {live} open ticket(s)"));
                return action;
            }
        }

        // All tickets complete: draw fresh ones while there are trains to
        // spend on them. Dead tickets disable this — the deficit is sunk, no
        // reason to gamble further.
        if needed.is_empty()
            && dead == 0
            && trains > map.trains_per_player / 3
            && legal.contains(&Action::DrawTickets)
        {
            self.note = Some("all tickets complete; drawing new tickets".into());
            return Action::DrawTickets;
        }

        // Nothing ticket-shaped to do: build like greedy.
        if let Some(action) = best_claim(map, view, legal, |_| true) {
            let Action::ClaimRoute { route, .. } = action else {
                unreachable!("best_claim returns claims")
            };
            self.note = Some(format!("no open tickets; claimed {}", route_desc(map, route)));
            return action;
        }
        if let Some((action, how)) = best_draw(view, legal, &[most_held(&view.hand)]) {
            self.note = Some(format!("no open tickets; {how}"));
            return action;
        }
        self.note = Some("no useful action; taking first legal".into());
        legal[0]
    }
}
