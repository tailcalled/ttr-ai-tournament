//! Final scoring: accumulated route points, ticket completion, and the
//! longest-continuous-route bonus.

use serde::{Deserialize, Serialize};

use crate::map::{CityId, Map, RouteId};
use crate::state::{GameState, LONGEST_ROUTE_BONUS};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FinalScore {
    pub route_points: i32,
    pub ticket_points: i32,
    pub tickets_completed: u8,
    pub tickets_failed: u8,
    /// Length (in train-car segments) of this player's longest trail.
    pub longest_route: u32,
    pub longest_route_bonus: i32,
    pub total: i32,
}

pub fn final_scores(map: &Map, state: &GameState) -> Vec<FinalScore> {
    let mut scores: Vec<FinalScore> = (0..state.num_players())
        .map(|seat| {
            let routes: Vec<RouteId> = state
                .route_owner
                .iter()
                .enumerate()
                .filter(|(_, o)| **o == Some(seat))
                .map(|(i, _)| i as RouteId)
                .collect();
            let reach = Reachability::new(map, &routes);
            let mut ticket_points = 0;
            let mut completed = 0;
            let mut failed = 0;
            for &t in &state.players[seat as usize].tickets {
                let ticket = &map.tickets[t as usize];
                if reach.connected(ticket.from, ticket.to) {
                    ticket_points += ticket.points as i32;
                    completed += 1;
                } else {
                    ticket_points -= ticket.points as i32;
                    failed += 1;
                }
            }
            let longest = longest_trail(map, &routes);
            FinalScore {
                route_points: state.players[seat as usize].route_points,
                ticket_points,
                tickets_completed: completed,
                tickets_failed: failed,
                longest_route: longest,
                longest_route_bonus: 0,
                total: 0,
            }
        })
        .collect();

    // All players tied for the longest route share the bonus.
    let best = scores.iter().map(|s| s.longest_route).max().unwrap_or(0);
    for s in &mut scores {
        if s.longest_route == best {
            s.longest_route_bonus = LONGEST_ROUTE_BONUS;
        }
        s.total = s.route_points + s.ticket_points + s.longest_route_bonus;
    }
    scores
}

/// Whether `routes` (one player's claimed set) connect `from` to `to`.
/// The UI uses this to show ticket completion while a game is running.
pub fn routes_connect(map: &Map, routes: &[RouteId], from: CityId, to: CityId) -> bool {
    Reachability::new(map, routes).connected(from, to)
}

/// Cheapest way for `seat` to finish connecting `from` to `to`: routes the
/// seat already owns cost nothing, unclaimed routes cost their length, and
/// routes owned by anyone else are impassable (a double route's free half
/// is its own entry, so it stays usable). Returns the route ids of one
/// cheapest path, or `None` when the cities can no longer be connected.
/// The UI uses this to sketch a ticket's remaining work on hover.
pub fn ticket_path(
    map: &Map,
    route_owner: &[Option<u8>],
    seat: Option<u8>,
    from: CityId,
    to: CityId,
) -> Option<Vec<RouteId>> {
    let n = map.cities.len();
    let mut dist = vec![u32::MAX; n];
    let mut via: Vec<Option<RouteId>> = vec![None; n];
    let mut heap = std::collections::BinaryHeap::new();
    dist[from as usize] = 0;
    heap.push(std::cmp::Reverse((0u32, from)));
    while let Some(std::cmp::Reverse((d, city))) = heap.pop() {
        if d > dist[city as usize] {
            continue;
        }
        if city == to {
            break;
        }
        for (id, route) in map.routes.iter().enumerate() {
            let next = if route.from == city {
                route.to
            } else if route.to == city {
                route.from
            } else {
                continue;
            };
            let cost = match route_owner[id] {
                Some(o) if seat == Some(o) => 0,
                Some(_) => continue,
                None => route.length as u32,
            };
            if d + cost < dist[next as usize] {
                dist[next as usize] = d + cost;
                via[next as usize] = Some(id as RouteId);
                heap.push(std::cmp::Reverse((d + cost, next)));
            }
        }
    }
    if dist[to as usize] == u32::MAX {
        return None;
    }
    let mut path = Vec::new();
    let mut city = to;
    while city != from {
        let id = via[city as usize].expect("predecessor on reached city");
        path.push(id);
        let r = &map.routes[id as usize];
        city = if r.from == city { r.to } else { r.from };
    }
    path.reverse();
    Some(path)
}

/// Union-find over cities via a player's claimed routes.
struct Reachability {
    parent: Vec<CityId>,
}

impl Reachability {
    fn new(map: &Map, routes: &[RouteId]) -> Reachability {
        let mut r = Reachability {
            parent: (0..map.cities.len() as CityId).collect(),
        };
        for &id in routes {
            let route = &map.routes[id as usize];
            let (a, b) = (r.find(route.from), r.find(route.to));
            if a != b {
                r.parent[a as usize] = b;
            }
        }
        r
    }

    fn find(&mut self, mut c: CityId) -> CityId {
        while self.parent[c as usize] != c {
            let up = self.parent[self.parent[c as usize] as usize];
            self.parent[c as usize] = up;
            c = up;
        }
        c
    }

    fn connected(&self, a: CityId, b: CityId) -> bool {
        // Non-mut find (paths already partially compressed in new()).
        let root = |mut c: CityId| {
            while self.parent[c as usize] != c {
                c = self.parent[c as usize];
            }
            c
        };
        root(a) == root(b)
    }
}

/// Longest trail: each route used at most once, cities may repeat.
/// Exhaustive DFS; player route sets are small enough (≤ ~45 segments).
pub fn longest_trail(map: &Map, routes: &[RouteId]) -> u32 {
    assert!(routes.len() <= 64, "trail search uses a u64 edge mask");
    let edges: Vec<(CityId, CityId, u32)> = routes
        .iter()
        .map(|&id| {
            let r = &map.routes[id as usize];
            (r.from, r.to, r.length as u32)
        })
        .collect();

    fn dfs(edges: &[(CityId, CityId, u32)], at: CityId, used: u64) -> u32 {
        let mut best = 0;
        for (i, &(a, b, len)) in edges.iter().enumerate() {
            if used & (1 << i) != 0 {
                continue;
            }
            let next = if a == at {
                b
            } else if b == at {
                a
            } else {
                continue;
            };
            best = best.max(len + dfs(edges, next, used | (1 << i)));
        }
        best
    }

    let mut starts: Vec<CityId> = edges.iter().flat_map(|&(a, b, _)| [a, b]).collect();
    starts.sort_unstable();
    starts.dedup();
    starts
        .into_iter()
        .map(|c| dfs(&edges, c, 0))
        .max()
        .unwrap_or(0)
}
