#![allow(dead_code)] // each test binary uses a different subset of these

use ttr_engine::*;

pub fn test_map() -> Map {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/maps/testmap.json"
    );
    Map::from_json(&std::fs::read_to_string(path).expect("test map file")).expect("valid test map")
}

pub fn usa_map() -> Map {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/maps/usa.json");
    Map::from_json(&std::fs::read_to_string(path).expect("usa map file")).expect("valid usa map")
}

/// Look up a route by city keys and color name (`None` = gray).
pub fn route_id(map: &Map, from: &str, to: &str, color: Option<Color>) -> RouteId {
    let from = map.city_index(from).unwrap();
    let to = map.city_index(to).unwrap();
    map.routes
        .iter()
        .position(|r| {
            ((r.from, r.to) == (from, to) || (r.from, r.to) == (to, from)) && r.color == color
        })
        .expect("route exists") as RouteId
}

pub fn ticket_id(map: &Map, from: &str, to: &str) -> TicketId {
    let from = map.city_index(from).unwrap();
    let to = map.city_index(to).unwrap();
    map.tickets
        .iter()
        .position(|t| (t.from, t.to) == (from, to))
        .expect("ticket exists") as TicketId
}

/// A game fast-forwarded past setup: everyone kept all 3 initial tickets,
/// so it sits at Main phase, seat 0, turn 1.
pub fn started_game(map: &Map, players: u8, seed: u64) -> GameState {
    let ruleset = Ruleset::default();
    let mut state = GameState::new(map, players, seed);
    for _ in 0..players {
        state.apply(map, &ruleset, Action::KeepTickets(0b111)).unwrap();
    }
    assert_eq!(state.phase, TurnPhase::Main);
    assert_eq!(state.current, 0);
    state
}

/// Uniform random choice using the engine's own RNG (avoids extra dev-deps).
pub fn pick<T: Copy>(rng: &mut GameRng, xs: &[T]) -> T {
    xs[(rng.next_u64() % xs.len() as u64) as usize]
}
