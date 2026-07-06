//! Validation of the real USA map data (milestone 2.5): counts, per-color
//! totals, double-route pairing, connectivity, spot checks against the
//! physical board, and a random-game smoke test.

mod common;

use common::*;
use std::collections::{HashMap, HashSet};
use ttr_engine::*;

#[test]
fn counts_and_defaults() {
    let map = usa_map();
    assert_eq!(map.name, "USA");
    assert_eq!(map.cities.len(), 36);
    assert_eq!(map.routes.len(), 100); // claimable entries, doubles counted twice
    assert_eq!(map.tickets.len(), 30);
    assert_eq!(map.double_route_min_players, 4);
    assert_eq!(map.trains_per_player, 45);
}

/// The official map is color-balanced: every one of the 8 colors marks
/// exactly 7 routes totalling 27 train slots; the other 44 entries are gray
/// and total 93.
#[test]
fn per_color_totals() {
    let map = usa_map();
    let mut count: HashMap<Option<Color>, u32> = HashMap::new();
    let mut trains: HashMap<Option<Color>, u32> = HashMap::new();
    for r in &map.routes {
        *count.entry(r.color).or_default() += 1;
        *trains.entry(r.color).or_default() += r.length as u32;
    }
    for c in Color::ALL {
        assert_eq!(count[&Some(c)], 7, "{c:?} route count");
        assert_eq!(trains[&Some(c)], 27, "{c:?} train total");
    }
    assert_eq!(count[&None], 44, "gray route count");
    assert_eq!(trains[&None], 93, "gray train total");
    // Total board capacity: 8 * 27 + 93.
    assert_eq!(map.routes.iter().map(|r| r.length as u32).sum::<u32>(), 309);
}

#[test]
fn double_route_pairs() {
    let map = usa_map();
    let doubles: Vec<_> = map
        .routes
        .iter()
        .enumerate()
        .filter_map(|(i, r)| r.double_with.map(|d| (i as RouteId, d)))
        .collect();
    assert_eq!(doubles.len(), 44, "22 double pairs = 44 paired entries");
    for (i, d) in doubles {
        let (a, b) = (&map.routes[i as usize], &map.routes[d as usize]);
        assert_eq!(b.double_with, Some(i), "double_with is symmetric");
        assert_eq!(a.length, b.length, "twins have equal length");
        let pa = (a.from.min(a.to), a.from.max(a.to));
        let pb = (b.from.min(b.to), b.from.max(b.to));
        assert_eq!(pa, pb, "twins share endpoints");
        if a.color.is_some() {
            assert_ne!(a.color, b.color, "colored twins differ in color");
        }
    }
}

/// Every city is reachable from every other, so no ticket is impossible on an
/// empty board.
#[test]
fn map_is_connected() {
    let map = usa_map();
    let mut adj: HashMap<CityId, Vec<CityId>> = HashMap::new();
    for r in &map.routes {
        adj.entry(r.from).or_default().push(r.to);
        adj.entry(r.to).or_default().push(r.from);
    }
    let mut seen = HashSet::new();
    let mut stack = vec![0 as CityId];
    while let Some(c) = stack.pop() {
        if seen.insert(c) {
            stack.extend(adj.get(&c).into_iter().flatten());
        }
    }
    assert_eq!(seen.len(), map.cities.len());
}

/// Spot checks against the physical board.
#[test]
fn spot_checks() {
    let map = usa_map();

    // Longest and shortest tickets.
    let seattle_ny = &map.tickets[ticket_id(&map, "seattle", "new_york") as usize];
    assert_eq!(seattle_ny.points, 22);
    let denver_ep = &map.tickets[ticket_id(&map, "denver", "el_paso") as usize];
    assert_eq!(denver_ep.points, 4);
    assert!(map.tickets.iter().all(|t| (4..=22).contains(&t.points)));
    assert_eq!(map.tickets.iter().map(|t| t.points as u32).sum::<u32>(), 349);

    // Los Angeles–El Paso: the black 6.
    let la_ep = &map.routes[route_id(&map, "los_angeles", "el_paso", Some(Color::Black)) as usize];
    assert_eq!(la_ep.length, 6);
    assert_eq!(la_ep.double_with, None);

    // Salt Lake City–Denver: red/yellow double, length 3.
    let slc_d = &map.routes
        [route_id(&map, "salt_lake_city", "denver", Some(Color::Red)) as usize];
    assert_eq!(slc_d.length, 3);
    let twin = &map.routes[slc_d.double_with.expect("is a double") as usize];
    assert_eq!(twin.color, Some(Color::Yellow));

    // Vancouver–Seattle: gray/gray double, length 1.
    let vs = &map.routes[route_id(&map, "vancouver", "seattle", None) as usize];
    assert_eq!(vs.length, 1);
    let vs_twin = &map.routes[vs.double_with.expect("is a double") as usize];
    assert_eq!(vs_twin.color, None);
    assert_eq!(vs_twin.length, 1);

    // Nashville–Atlanta is the only length-1 single route.
    let singles_of_len_1: Vec<_> = map
        .routes
        .iter()
        .filter(|r| r.length == 1 && r.double_with.is_none())
        .collect();
    assert_eq!(singles_of_len_1.len(), 1);
    let na = singles_of_len_1[0];
    let names = [&map.cities[na.from as usize].key, &map.cities[na.to as usize].key];
    assert!(names.contains(&&"nashville".to_string()) && names.contains(&&"atlanta".to_string()));

    // Exactly nine length-6 routes on the board.
    assert_eq!(map.routes.iter().filter(|r| r.length == 6).count(), 9);

    // Helena is the biggest hub: 7 distinct neighbors.
    let helena = map.city_index("helena").unwrap();
    let neighbors: HashSet<CityId> = map
        .routes
        .iter()
        .filter_map(|r| match (r.from, r.to) {
            (f, t) if f == helena => Some(t),
            (f, t) if t == helena => Some(f),
            _ => None,
        })
        .collect();
    assert_eq!(neighbors.len(), 7);
}

/// Render geometry sanity: every route has a path whose endpoints sit near
/// its cities (within the double-route lane offset).
#[test]
fn paths_match_cities() {
    let map = usa_map();
    for r in &map.routes {
        assert!(r.path.len() >= 2, "route has a path");
        let close = |p: &[f32; 2], c: &City| {
            let (dx, dy) = (p[0] - c.x, p[1] - c.y);
            (dx * dx + dy * dy).sqrt() <= 6.0
        };
        let first = r.path.first().unwrap();
        let last = r.path.last().unwrap();
        let (from, to) = (&map.cities[r.from as usize], &map.cities[r.to as usize]);
        assert!(
            (close(first, from) && close(last, to)) || (close(first, to) && close(last, from)),
            "path endpoints match cities for {}-{}",
            from.key,
            to.key
        );
    }
}

/// Smoke test: seeded random games on the real map terminate with the
/// engine's conservation invariants held at every step, under every loco rule.
#[test]
fn random_games_smoke() {
    let map = usa_map();
    let rulesets = [
        LocoDrawRule::Official,
        LocoDrawRule::Unrestricted,
        LocoDrawRule::SecondMustBeBlind,
    ];
    for seed in 0..60u64 {
        let ruleset = Ruleset {
            loco_draw: rulesets[(seed % 3) as usize],
        };
        let players = 2 + (seed % 4) as u8; // 2..=5
        let mut state = GameState::new(&map, players, seed);
        let mut rng = GameRng::seed_from_u64(seed ^ 0xF00D);
        let mut steps = 0usize;
        while !state.is_over() {
            assert!(steps < 20_000, "game did not terminate (seed={seed})");
            let legal = state.legal_actions(&map, &ruleset);
            assert!(!legal.is_empty());
            let action = pick(&mut rng, &legal);
            state.apply(&map, &ruleset, action).unwrap();
            state
                .check_invariants(&map)
                .unwrap_or_else(|e| panic!("invariant broken (seed={seed}): {e}"));
            steps += 1;
        }
        assert!(state.final_scores.is_some());
    }
}
