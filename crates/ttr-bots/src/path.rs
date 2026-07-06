//! Shared planning helpers: cheapest-completion pathfinding over the route
//! graph, the ticket-choice policy, and claim/draw pickers.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use ttr_engine::state::ROUTE_POINTS;
use ttr_engine::{Action, Card, CityId, Color, Hand, Map, PlayerView, RouteId, TicketId};

/// Per-city route adjacency, precomputed once per game at bot construction.
pub struct RouteGraph {
    by_city: Vec<Vec<RouteId>>,
}

impl RouteGraph {
    pub fn new(map: &Map) -> RouteGraph {
        let mut by_city = vec![Vec::new(); map.cities.len()];
        for (i, r) in map.routes.iter().enumerate() {
            by_city[r.from as usize].push(i as RouteId);
            by_city[r.to as usize].push(i as RouteId);
        }
        RouteGraph { by_city }
    }

    /// Cheapest way for the viewing seat to connect `from` and `to`: own
    /// routes cost nothing, unclaimed routes open to this seat cost their
    /// length, everything else is impassable. Returns the cost in trains and
    /// the routes still to claim — `(0, [])` when already connected — or
    /// `None` when disconnected. Card affordability is deliberately ignored.
    pub fn cheapest_completion(
        &self,
        map: &Map,
        view: &PlayerView,
        from: CityId,
        to: CityId,
    ) -> Option<(u32, Vec<RouteId>)> {
        const INF: u32 = u32::MAX;
        let mut dist = vec![INF; map.cities.len()];
        let mut via: Vec<Option<(RouteId, CityId)>> = vec![None; map.cities.len()];
        let mut heap = BinaryHeap::new();
        dist[from as usize] = 0;
        heap.push(Reverse((0u32, from)));
        while let Some(Reverse((d, city))) = heap.pop() {
            if d > dist[city as usize] {
                continue;
            }
            if city == to {
                break;
            }
            for &rid in &self.by_city[city as usize] {
                let r = &map.routes[rid as usize];
                let cost = match view.route_owner[rid as usize] {
                    Some(o) if o == view.seat => 0,
                    Some(_) => continue,
                    None if view.route_claimable(map, rid) => r.length as u32,
                    None => continue,
                };
                let next = if r.from == city { r.to } else { r.from };
                if d + cost < dist[next as usize] {
                    dist[next as usize] = d + cost;
                    via[next as usize] = Some((rid, city));
                    heap.push(Reverse((d + cost, next)));
                }
            }
        }
        if dist[to as usize] == INF {
            return None;
        }
        let mut need = Vec::new();
        let mut city = to;
        while let Some((rid, prev)) = via[city as usize] {
            if view.route_owner[rid as usize].is_none() {
                need.push(rid);
            }
            city = prev;
        }
        Some((dist[to as usize], need))
    }
}

/// Ticket-choice policy shared by the heuristic bots: keep the `min_keep`
/// most attractive of `drawn` — completable tickets first (cheapest
/// completion, higher points on ties), dead ones last (lowest points first,
/// minimizing the forced loss). Tickets whose completion would cost more
/// trains than the seat has left count as dead. With `keep_free`, tickets the
/// current network already completes are kept too (free points).
pub fn choose_tickets(
    graph: &RouteGraph,
    map: &Map,
    view: &PlayerView,
    drawn: &[TicketId],
    min_keep: u8,
    keep_free: bool,
) -> (Action, String) {
    let trains = view.players[view.seat as usize].trains as u32;
    let mut evals: Vec<(usize, Option<u32>)> = drawn
        .iter()
        .enumerate()
        .map(|(i, &t)| {
            let tk = &map.tickets[t as usize];
            let cost = graph
                .cheapest_completion(map, view, tk.from, tk.to)
                .map(|(c, _)| c)
                .filter(|&c| c <= trains);
            (i, cost)
        })
        .collect();
    evals.sort_by_key(|&(i, cost)| {
        let points = map.tickets[drawn[i] as usize].points;
        match cost {
            Some(c) => (0u8, c, -(points as i32)),
            None => (1, points as u32, 0),
        }
    });

    let mut mask = 0u8;
    for &(i, _) in evals.iter().take(min_keep as usize) {
        mask |= 1 << i;
    }
    if keep_free {
        for &(i, cost) in &evals {
            if cost == Some(0) {
                mask |= 1 << i;
            }
        }
    }

    let describe = |i: usize, cost: Option<u32>| match cost {
        Some(c) => format!("{} (cost {c})", ticket_desc(map, drawn[i])),
        None => format!("{} (dead)", ticket_desc(map, drawn[i])),
    };
    let kept: Vec<String> = evals
        .iter()
        .filter(|&&(i, _)| mask & (1 << i) != 0)
        .map(|&(i, cost)| describe(i, cost))
        .collect();
    let returned: Vec<String> = evals
        .iter()
        .filter(|&&(i, _)| mask & (1 << i) == 0)
        .map(|&(i, cost)| describe(i, cost))
        .collect();
    let mut note = format!("kept {}", kept.join(", "));
    if !returned.is_empty() {
        note.push_str(&format!("; returned {}", returned.join(", ")));
    }
    (Action::KeepTickets(mask), note)
}

/// The most valuable claim in `legal` whose route passes `allow`: most
/// points, then longest, then fewest locomotives spent, then paying the color
/// we hold most of (gray routes), then lowest route id.
pub fn best_claim(
    map: &Map,
    view: &PlayerView,
    legal: &[Action],
    allow: impl Fn(RouteId) -> bool,
) -> Option<Action> {
    type ClaimKey = (i32, u8, i32, i32, i32);
    let mut best: Option<(ClaimKey, Action)> = None;
    for &a in legal {
        let Action::ClaimRoute { route, color, locos } = a else {
            continue;
        };
        if !allow(route) {
            continue;
        }
        let r = &map.routes[route as usize];
        let held = color.map_or(0, |c| view.hand[c.index()] as i32);
        let key = (
            ROUTE_POINTS[r.length as usize],
            r.length,
            -(locos as i32),
            held,
            -(route as i32),
        );
        if best.as_ref().is_none_or(|(k, _)| key > *k) {
            best = Some((key, a));
        }
    }
    best.map(|(_, a)| a)
}

/// Preferred card draw: a face-up card of a wanted color, else a face-up
/// locomotive, else blind. Returns `None` when none of those are legal.
pub fn best_draw(
    view: &PlayerView,
    legal: &[Action],
    wanted: &[Color],
) -> Option<(Action, String)> {
    for (i, card) in view.faceup.iter().enumerate() {
        if let Card::Color(c) = card
            && wanted.contains(c)
            && legal.contains(&Action::DrawFaceUp(i as u8))
        {
            return Some((Action::DrawFaceUp(i as u8), format!("took face-up {c:?}")));
        }
    }
    for (i, card) in view.faceup.iter().enumerate() {
        if card.is_loco() && legal.contains(&Action::DrawFaceUp(i as u8)) {
            return Some((Action::DrawFaceUp(i as u8), "took face-up locomotive".into()));
        }
    }
    if legal.contains(&Action::DrawBlind) {
        return Some((Action::DrawBlind, "drew blind".into()));
    }
    None
}

/// The color with the most cards in `hand` (last on ties, deterministic).
pub fn most_held(hand: &Hand) -> Color {
    *Color::ALL
        .iter()
        .max_by_key(|c| hand[c.index()])
        .expect("ALL is non-empty")
}

pub fn ticket_desc(map: &Map, t: TicketId) -> String {
    let tk = &map.tickets[t as usize];
    format!(
        "{}→{} ({}p)",
        map.cities[tk.from as usize].name, map.cities[tk.to as usize].name, tk.points
    )
}

pub fn route_desc(map: &Map, route: RouteId) -> String {
    let r = &map.routes[route as usize];
    format!(
        "{}–{} (len {})",
        map.cities[r.from as usize].name, map.cities[r.to as usize].name, r.length
    )
}
