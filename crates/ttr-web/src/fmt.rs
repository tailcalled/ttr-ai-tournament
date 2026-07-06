//! Names, colors, and human-readable action text shared by the board, HUD,
//! and ticker.

use ttr_engine::{Action, Card, Color, Map, RouteId, state::LOCO};
use ttr_protocol::ActionView;

/// Fill colors for the five seats (train cars, HUD chips).
pub const SEAT_COLORS: [&str; 5] = ["#1e88e5", "#e53935", "#43a047", "#fdd835", "#8e24aa"];

pub fn seat_color(seat: u8) -> &'static str {
    SEAT_COLORS[seat as usize % SEAT_COLORS.len()]
}

/// Fill for a route / train card color (`None` = gray route).
pub fn color_hex(c: Option<Color>) -> &'static str {
    match c {
        None => "#a8a29a",
        Some(Color::Purple) => "#a15ac2",
        Some(Color::Blue) => "#3d9fd6",
        Some(Color::Orange) => "#e8842c",
        Some(Color::White) => "#f2ede3",
        Some(Color::Green) => "#57a943",
        Some(Color::Yellow) => "#eecb32",
        Some(Color::Black) => "#3a3f46",
        Some(Color::Red) => "#d84339",
    }
}

/// Text color that survives on top of [`color_hex`].
pub fn text_on(c: Option<Color>) -> &'static str {
    match c {
        Some(Color::White) | Some(Color::Yellow) | None => "#222",
        _ => "#fff",
    }
}

pub fn color_name(c: Option<Color>) -> &'static str {
    match c {
        None => "gray",
        Some(Color::Purple) => "purple",
        Some(Color::Blue) => "blue",
        Some(Color::Orange) => "orange",
        Some(Color::White) => "white",
        Some(Color::Green) => "green",
        Some(Color::Yellow) => "yellow",
        Some(Color::Black) => "black",
        Some(Color::Red) => "red",
    }
}

/// Hand index (0..=8) to card label; 8 is the locomotive.
pub fn card_label(i: usize) -> &'static str {
    if i == LOCO {
        "loco"
    } else {
        color_name(Some(Color::ALL[i]))
    }
}

pub fn card_hex(i: usize) -> &'static str {
    if i == LOCO {
        "#cfc4e8"
    } else {
        color_hex(Some(Color::ALL[i]))
    }
}

pub fn card_text_on(i: usize) -> &'static str {
    if i == LOCO { "#222" } else { text_on(Some(Color::ALL[i])) }
}

pub fn route_name(map: &Map, route: RouteId) -> String {
    let r = &map.routes[route as usize];
    format!(
        "{} – {}",
        map.cities[r.from as usize].name, map.cities[r.to as usize].name
    )
}

/// Canonical payment as text: "3× yellow + 1× loco", "4× loco".
pub fn payment_label(length: u8, color: Option<Color>, locos: u8) -> String {
    let colored = length - locos;
    let mut parts = Vec::new();
    if colored > 0 {
        parts.push(format!("{colored}× {}", color_name(color)));
    }
    if locos > 0 {
        parts.push(format!("{locos}× loco"));
    }
    parts.join(" + ")
}

/// One-line description of an applied action for the ticker / note panel.
/// `prev_faceup` is the face-up row *before* the action (when the caller
/// still has it), which names the card a `DrawFaceUp` took.
pub fn action_text(
    map: &Map,
    labels: &[String],
    av: &ActionView,
    prev_faceup: Option<&[Card]>,
) -> String {
    let who = format!("{} #{}", labels[av.seat as usize], av.seat);
    match av.action {
        Action::ClaimRoute { route, color, locos } => {
            let len = map.routes[route as usize].length;
            format!(
                "{who} claimed {} ({})",
                route_name(map, route),
                payment_label(len, color, locos)
            )
        }
        Action::DrawFaceUp(i) => match prev_faceup.and_then(|f| f.get(i as usize)) {
            Some(card) => format!("{who} took face-up {}", card_label(card.index())),
            None => format!("{who} took a face-up card"),
        },
        Action::DrawBlind => format!("{who} drew from the deck"),
        Action::DrawTickets => format!("{who} drew tickets"),
        Action::KeepTickets(mask) => {
            format!("{who} kept {} ticket(s)", mask.count_ones())
        }
        Action::Pass => format!("{who} passed"),
    }
}
