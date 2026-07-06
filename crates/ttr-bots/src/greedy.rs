//! GreedyRouteBot: claim the most valuable affordable route; otherwise draw
//! cards toward the longest route still open. Tickets are an afterthought —
//! when forced to choose it keeps the minimum, cheapest-to-complete first.

use std::time::Duration;

use ttr_engine::{Action, Color, Map, PlayerView, RouteId, ViewPhase};

use crate::Bot;
use crate::path::{RouteGraph, best_claim, best_draw, choose_tickets, most_held, route_desc};

pub struct GreedyRouteBot {
    graph: RouteGraph,
    note: Option<String>,
}

impl GreedyRouteBot {
    pub fn new(map: &Map) -> GreedyRouteBot {
        GreedyRouteBot {
            graph: RouteGraph::new(map),
            note: None,
        }
    }
}

impl Bot for GreedyRouteBot {
    fn name(&self) -> &str {
        "greedy"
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
            let (action, note) = choose_tickets(&self.graph, map, view, drawn, *min_keep, false);
            self.note = Some(note);
            return action;
        }

        if let Some(action) = best_claim(map, view, legal, |_| true) {
            let Action::ClaimRoute { route, .. } = action else {
                unreachable!("best_claim returns claims")
            };
            self.note = Some(format!("claimed {}", route_desc(map, route)));
            return action;
        }

        // No claim affordable: draw toward the longest route still open to us.
        let trains = view.players[view.seat as usize].trains;
        let target: Option<RouteId> = (0..map.routes.len() as RouteId)
            .filter(|&rid| view.route_claimable(map, rid) && map.routes[rid as usize].length <= trains)
            .max_by_key(|&rid| (map.routes[rid as usize].length, RouteId::MAX - rid));
        let wanted: Vec<Color> = match target.map(|rid| map.routes[rid as usize].color) {
            Some(Some(c)) => vec![c],
            Some(None) => vec![most_held(&view.hand)], // gray: build our strongest color
            None => vec![],
        };
        if let Some((action, how)) = best_draw(view, legal, &wanted) {
            self.note = Some(match target {
                Some(rid) => format!("{how}, building toward {}", route_desc(map, rid)),
                None => how,
            });
            return action;
        }

        // Nothing to claim or draw: forced tickets, an unwanted face-up, or a pass.
        self.note = Some("no useful action; taking first legal".into());
        legal[0]
    }
}
