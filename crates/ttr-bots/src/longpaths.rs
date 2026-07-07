//! LongPathsBot: chases the longest routes on the map, ignoring tickets and
//! existing infrastructure. It targets the longest route still claimable
//! within its remaining trains, hoards train cards until it can pay for a
//! route of that length, claims it, then moves on to the next-longest.
//! Forced ticket picks keep the lowest-point tickets, minimizing the
//! guaranteed loss from never playing toward them.

use std::time::Duration;

use ttr_engine::state::LOCO;
use ttr_engine::{Action, Map, PlayerView, RouteId, TicketId, ViewPhase};

use crate::Bot;
use crate::path::{best_claim, best_draw, most_held, route_desc, ticket_desc};

pub struct LongPathsBot {
    note: Option<String>,
}

impl LongPathsBot {
    pub fn new(_map: &Map) -> LongPathsBot {
        LongPathsBot { note: None }
    }
}

impl Bot for LongPathsBot {
    fn name(&self) -> &str {
        "longpaths"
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
            let (action, note) = keep_min_loss(map, drawn, *min_keep);
            self.note = Some(note);
            return action;
        }

        // Cards still missing before we can pay for `rid`: locomotives are
        // wild, gray routes pay with our strongest color.
        let missing = |rid: RouteId| -> i32 {
            let r = &map.routes[rid as usize];
            let color = r.color.unwrap_or_else(|| most_held(&view.hand));
            i32::from(r.length) - i32::from(view.hand[color.index()]) - i32::from(view.hand[LOCO])
        };

        // Target: the longest route still claimable within our trains; among
        // ties, the one we need the fewest more cards for.
        let trains = view.players[view.seat as usize].trains;
        let target = (0..map.routes.len() as RouteId)
            .filter(|&rid| view.route_claimable(map, rid) && map.routes[rid as usize].length <= trains)
            .max_by_key(|&rid| (map.routes[rid as usize].length, -missing(rid), RouteId::MAX - rid));

        if let Some(target) = target {
            let len = map.routes[target as usize].length;
            // Claim any route of the target length we can already pay for.
            if let Some(action) = best_claim(map, view, legal, |r| map.routes[r as usize].length == len) {
                let Action::ClaimRoute { route, .. } = action else {
                    unreachable!("best_claim returns claims")
                };
                self.note = Some(format!("claimed longest available: {}", route_desc(map, route)));
                return action;
            }
            // Not affordable yet: hoard cards for it, ignoring shorter claims.
            let wanted = vec![map.routes[target as usize].color.unwrap_or_else(|| most_held(&view.hand))];
            if let Some((action, how)) = best_draw(view, legal, &wanted) {
                self.note = Some(format!(
                    "{how}, saving for {} (need {} more)",
                    route_desc(map, target),
                    missing(target).max(0)
                ));
                return action;
            }
        }

        // No long route left to chase (or no cards to draw): grab what points
        // we can so the game still moves.
        if let Some(action) = best_claim(map, view, legal, |_| true) {
            let Action::ClaimRoute { route, .. } = action else {
                unreachable!("best_claim returns claims")
            };
            self.note = Some(format!("no target to save for; claimed {}", route_desc(map, route)));
            return action;
        }
        if let Some((action, how)) = best_draw(view, legal, &[most_held(&view.hand)]) {
            self.note = Some(format!("no target to save for; {how}"));
            return action;
        }
        self.note = Some("no useful action; taking first legal".into());
        legal[0]
    }
}

/// Keep the `min_keep` lowest-point tickets: this bot never plays toward
/// tickets, so the ones kept are pure losses and the cheapest lose the least.
fn keep_min_loss(map: &Map, drawn: &[TicketId], min_keep: u8) -> (Action, String) {
    let mut order: Vec<usize> = (0..drawn.len()).collect();
    order.sort_by_key(|&i| (map.tickets[drawn[i] as usize].points, i));

    let mut mask = 0u8;
    for &i in order.iter().take(min_keep as usize) {
        mask |= 1 << i;
    }

    let kept: Vec<String> = order
        .iter()
        .filter(|&&i| mask & (1 << i) != 0)
        .map(|&i| ticket_desc(map, drawn[i]))
        .collect();
    let returned: Vec<String> = order
        .iter()
        .filter(|&&i| mask & (1 << i) == 0)
        .map(|&i| ticket_desc(map, drawn[i]))
        .collect();
    let mut note = format!("kept cheapest-loss {}", kept.join(", "));
    if !returned.is_empty() {
        note.push_str(&format!("; returned {}", returned.join(", ")));
    }
    (Action::KeepTickets(mask), note)
}
