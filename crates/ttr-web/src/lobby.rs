//! Lobby screen: live games to join or spectate, the create-game form, and
//! the replay list.

use ttr_engine::{LocoDrawRule, Ruleset};
use ttr_protocol::{ClientMsg, GameConfig, SeatConfig};

use crate::app::{App, LobbyScreen, Screen};
use crate::dom::{self, El};

/// Form default: one human against the first two bots in the registry.
pub fn default_seats(bots: &[String]) -> Vec<String> {
    let bot = |i: usize| {
        bots.get(i)
            .or(bots.first())
            .cloned()
            .unwrap_or_else(|| "random".to_string())
    };
    vec!["human".to_string(), bot(1), bot(2)]
}

pub fn render(s: &LobbyScreen) -> El {
    let root = El::new("div").class("lobby").child(
        El::new("div")
            .class("lobby-head")
            .child(El::new("h1").text("Ticket to Ride — bot arena"))
            .child(
                El::new("button")
                    .attr("data-ui", "refresh")
                    .text("↻ Refresh"),
            ),
    );
    let Some(d) = &s.data else {
        return root.child(El::new("div").class("loading").text("Connecting…"));
    };

    let mut games = El::new("div").class("panel").child(El::new("h2").text("Live games"));
    let live: Vec<_> = d.games.iter().filter(|g| !g.over).collect();
    if live.is_empty() {
        games = games.child(El::new("p").class("hint").text("No games running."));
    }
    for gi in live {
        let mut row = El::new("div").class("game-row").child(
            El::new("span")
                .class("game-desc")
                .text(&format!("#{} {} — {}", gi.id, gi.map, gi.seats.join(", "))),
        );
        for &seat in &gi.open_seats {
            row = row.child(
                El::new("button")
                    .class("confirm")
                    .attr("data-ui", &format!("join:{}:{}", gi.id, seat))
                    .text(&format!("Join seat {seat}")),
            );
        }
        row = row.child(
            El::new("button")
                .attr("data-ui", &format!("spectate:{}", gi.id))
                .text("Spectate"),
        );
        games = games.child(row);
    }

    let mut create = El::new("div")
        .class("panel")
        .child(El::new("h2").text("New game"))
        .child(labeled("Map", {
            let mut sel = El::new("select").attr("id", "f-map");
            for m in &d.maps {
                sel = sel.child(
                    El::new("option")
                        .attr("value", m)
                        .attr_if(m == "usa", "selected", "")
                        .text(m),
                );
            }
            sel
        }))
        .child(labeled("Loco rule", {
            let mut sel = El::new("select").attr("id", "f-rule");
            for (v, label) in [
                ("official", "Official"),
                ("unrestricted", "Unrestricted"),
                ("second-blind", "Second must be blind"),
            ] {
                sel = sel.child(El::new("option").attr("value", v).text(label));
            }
            sel
        }));
    for (i, chosen) in s.form_seats.iter().enumerate() {
        let mut sel = El::new("select").attr("data-input", &format!("seat:{i}"));
        for name in std::iter::once("human").chain(d.bots.iter().map(String::as_str)) {
            sel = sel.child(
                El::new("option")
                    .attr("value", name)
                    .attr_if(name == chosen, "selected", "")
                    .text(name),
            );
        }
        let mut row = labeled(&format!("Seat {i}"), sel);
        if s.form_seats.len() > 2 {
            row = row.child(
                El::new("button")
                    .class("linkish")
                    .attr("data-ui", &format!("delseat:{i}"))
                    .text("✕"),
            );
        }
        create = create.child(row);
    }
    if s.form_seats.len() < 5 {
        create = create.child(
            El::new("button")
                .attr("data-ui", "addseat")
                .text("+ Add seat"),
        );
    }
    create = create
        .child(labeled(
            "Seed",
            El::new("input")
                .attr("id", "f-seed")
                .attr("placeholder", "random"),
        ))
        .child(labeled(
            "Bot pace (ms)",
            El::new("input")
                .attr("id", "f-pace")
                .attr("type", "number")
                .attr("value", "400"),
        ))
        .child(
            El::new("button")
                .class("confirm big")
                .attr("data-ui", "create")
                .text("Create game"),
        );

    let mut replays = El::new("div").class("panel").child(El::new("h2").text("Replays"));
    if d.replays.is_empty() {
        replays = replays.child(El::new("p").class("hint").text("No replays yet."));
    }
    let mut names = d.replays.clone();
    names.sort_by(|a, b| b.cmp(a)); // live-<stamp>… sorts newest first
    for name in &names {
        replays = replays.child(
            El::new("button")
                .class("linkish replay-link")
                .attr("data-ui", &format!("replay:{name}"))
                .text(name),
        );
    }

    root.child(
        El::new("div")
            .class("cols")
            .child(games)
            .child(create)
            .child(replays),
    )
}

fn labeled(label: &str, control: El) -> El {
    El::new("div")
        .class("form-row")
        .child(El::new("label").text(label))
        .child(control)
}

/// Read the create form and send `CreateGame`. The server validates and
/// replies with `GameStarted` (or an `Error` toast).
pub fn submit_create(app: &mut App) {
    let Screen::Lobby(s) = &app.screen else {
        return;
    };
    let map = dom::value_of("f-map");
    if map.is_empty() {
        dom::toast("no map selected");
        return;
    }
    let loco_draw = match dom::value_of("f-rule").as_str() {
        "unrestricted" => LocoDrawRule::Unrestricted,
        "second-blind" => LocoDrawRule::SecondMustBeBlind,
        _ => LocoDrawRule::Official,
    };
    let seats = s
        .form_seats
        .iter()
        .map(|n| {
            if n == "human" {
                SeatConfig::Human
            } else {
                SeatConfig::Bot(n.clone())
            }
        })
        .collect();
    let config = GameConfig {
        map,
        ruleset: Ruleset { loco_draw },
        seats,
        seed: dom::value_of("f-seed").trim().parse().ok(),
        fallback_bot: "random".to_string(),
        pace_ms: dom::value_of("f-pace").trim().parse().unwrap_or(400),
    };
    app.net.send(&ClientMsg::CreateGame { config });
}
