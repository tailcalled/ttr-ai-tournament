//! HUD and the play/spectate screen: top bar (turn banner, face-up row,
//! decks, pace), per-seat panels, the move ticker, the waiting screen, and
//! the final-score overlay.

use std::collections::HashMap;

use ttr_engine::{
    Action, CityId, FinalScore, Map, PlayerView, RouteId, TicketId, ViewPhase, routes_connect,
    ticket_path,
};
use ttr_protocol::win_shares;

use crate::app::GameScreen;
use crate::dom::El;
use crate::input::{self, LegalIndex};
use crate::{board, fmt};

pub fn render_game(g: &GameScreen, hover: Option<(TicketId, u8)>) -> El {
    let Some(v0) = g.views.first() else {
        return waiting_screen(g);
    };
    let li = input::index_legal(&g.legal);
    let my_turn = !g.legal.is_empty();
    let marks = own_ticket_marks(g, v0);
    let (hl_cities, hl_routes) = hover_highlight(&g.map, v0, hover);
    let ctx = board::BoardCtx {
        map: &g.map,
        view: v0,
        claims: &li.claims,
        selected: g.chooser,
        marks: &marks,
        hl_cities: &hl_cities,
        hl_routes: &hl_routes,
    };

    // The keep-tickets chooser lives in the sidebar, not a modal: choosing
    // tickets is exactly when the player needs to study the map.
    let choosing = g.my_choosing().map(|drawn| {
        let min_keep = match &v0.phase {
            ViewPhase::ChoosingTickets { min_keep, .. } => *min_keep,
            _ => 1,
        };
        input::ticket_chooser(
            &g.map,
            g.seat.unwrap_or(v0.current),
            drawn,
            min_keep,
            g.ticket_sel,
            &li.keeps,
            v0.in_setup,
        )
    });

    let mut sidebar = El::new("div").class("sidebar");
    if let Some(chooser) = choosing {
        sidebar = sidebar.child(chooser);
    }
    sidebar = sidebar
        .child(seat_panels(&g.map, &g.labels, &g.views, g.seat))
        .child_if(!g.log.is_empty(), || ticker(&g.log));

    let mut root = El::new("div")
        .class("game")
        .child(topbar(g, v0, &li))
        .child(
            El::new("div")
                .class("main")
                .child(El::new("div").class("board-wrap").child(board::render(&ctx)))
                .child(sidebar),
        )
        .child(bottombar(g, v0, &li, my_turn));

    if let Some(route) = g.chooser {
        root = root.child(input::payment_chooser(
            &g.map,
            route,
            &input::claims_for(&g.legal, route),
        ));
    }
    if let Some(scores) = &g.scores
        && g.show_scores
    {
        root = root.child(scores_overlay(&g.labels, scores));
    }
    root
}

/// Board highlight for a hovered ticket (`(ticket, seat)` from a
/// `data-hover` attribute): its endpoint cities, plus a cheapest remaining
/// path from that seat's perspective — owned routes free, opponents'
/// blocked. No path when the ticket is no longer completable.
pub fn hover_highlight(
    map: &Map,
    v0: &PlayerView,
    hover: Option<(TicketId, u8)>,
) -> (Vec<CityId>, Vec<RouteId>) {
    let Some((t, seat)) = hover else {
        return (Vec::new(), Vec::new());
    };
    let Some(ticket) = map.tickets.get(t as usize) else {
        return (Vec::new(), Vec::new());
    };
    let routes = ticket_path(map, &v0.route_owner, Some(seat), ticket.from, ticket.to)
        .unwrap_or_default();
    (vec![ticket.from, ticket.to], routes)
}

fn waiting_screen(g: &GameScreen) -> El {
    let mut modal = El::new("div")
        .class("modal")
        .attr("data-ui", "noop")
        .child(El::new("h3").text(&format!("Game #{} — waiting for players", g.id)));
    for (i, label) in g.labels.iter().enumerate() {
        let open = g.open.contains(&(i as u8));
        let me = g.seat == Some(i as u8);
        let status = if open {
            "open"
        } else if me {
            "you"
        } else {
            "ready"
        };
        modal = modal.child(
            El::new("div")
                .class(if open { "seat-line open" } else { "seat-line" })
                .text(&format!("seat {i}: {label} — {status}")),
        );
    }
    let modal = modal
        .child(
            El::new("div")
                .class("hint")
                .text("The game starts when every human seat is filled."),
        )
        .child(
            El::new("button")
                .class("cancel")
                .attr("data-ui", "leave")
                .text("Back to lobby"),
        );
    El::new("div")
        .class("overlay")
        .attr("data-ui", "noop")
        .child(modal)
}

fn topbar(g: &GameScreen, v0: &PlayerView, li: &LegalIndex) -> El {
    let over = g.scores.is_some();
    El::new("div")
        .class("topbar")
        .child(
            El::new("button")
                .class("linkish")
                .attr("data-ui", "leave")
                .text("← Lobby"),
        )
        .child(El::new("div").class("title").text(&g.map.name))
        .child(El::new("div").class("turn").text(&turn_text(g, v0)))
        .child(supply(v0, if over { None } else { Some(li) }))
        .child_if(over && !g.show_scores, || {
            El::new("button")
                .class("confirm")
                .attr("data-ui", "showscores")
                .text("Final scores")
        })
        .child_if(!over, || {
            El::new("div")
                .class("pace")
                .child(El::new("span").text("pace"))
                .child(
                    El::new("input")
                        .attr("type", "range")
                        .attr("min", "0")
                        .attr("max", "2000")
                        .attr("step", "100")
                        .attr("value", &g.pace_ms.to_string())
                        .attr("data-input", "pace")
                        .attr("title", "delay before bot moves"),
                )
        })
}

/// Face-up row, draw deck, and ticket deck. `li` enables the click targets
/// on the viewer's turn.
pub fn supply(v0: &PlayerView, li: Option<&LegalIndex>) -> El {
    let mut row = El::new("div").class("supply");
    for (i, card) in v0.faceup.iter().enumerate() {
        let idx = card.index();
        let clickable = li.is_some_and(|l| l.faceup.contains(&(i as u8)));
        let mut c = El::new("div")
            .class(if clickable { "card act" } else { "card" })
            .attr(
                "style",
                &format!(
                    "background:{};color:{}",
                    fmt::card_hex(idx),
                    fmt::card_text_on(idx)
                ),
            )
            .text(if idx == ttr_engine::state::LOCO {
                "★"
            } else {
                fmt::card_label(idx)
            });
        if clickable {
            c = c.attr("data-send", &input::send_act(Action::DrawFaceUp(i as u8)));
        }
        row = row.child(c);
    }
    let blind = li.is_some_and(|l| l.blind);
    let mut deck = El::new("div")
        .class(if blind { "card back act" } else { "card back" })
        .text(&format!("deck {}", v0.deck_count))
        .attr("title", "draw blind");
    if blind {
        deck = deck.attr("data-send", &input::send_act(Action::DrawBlind));
    }
    let tickets_ok = li.is_some_and(|l| l.tickets);
    let mut tix = El::new("div")
        .class(if tickets_ok { "card tix act" } else { "card tix" })
        .text(&format!("tickets {}", v0.ticket_deck_count))
        .attr("title", "draw 3 tickets, keep at least 1");
    if tickets_ok {
        tix = tix.attr("data-send", &input::send_act(Action::DrawTickets));
    }
    row.child(deck).child(tix)
}

fn turn_text(g: &GameScreen, v0: &PlayerView) -> String {
    if g.scores.is_some() || matches!(v0.phase, ViewPhase::GameOver) {
        return "Game over".to_string();
    }
    let who = if g.seat == Some(v0.current) {
        "you".to_string()
    } else {
        format!("{} #{}", g.labels[v0.current as usize], v0.current)
    };
    let mut t = if v0.in_setup {
        format!("setup: {who} choosing starting tickets")
    } else {
        match v0.phase {
            ViewPhase::DrawingSecond { .. } => format!("{who} drawing a second card"),
            ViewPhase::ChoosingTickets { .. } => format!("{who} choosing tickets"),
            _ => format!("{who} to act"),
        }
    };
    if let Some(n) = v0.turns_remaining {
        t.push_str(&format!(" — final round, {n} turn(s) left"));
    }
    t
}

/// One panel per seat. A seat's hand and tickets appear when its full view
/// is available: the viewer's own seat, or every seat for spectators and
/// the replay viewer (`my_seat == None` with all views present).
pub fn seat_panels(
    map: &Map,
    labels: &[String],
    views: &[PlayerView],
    my_seat: Option<u8>,
) -> El {
    let v0 = &views[0];
    let mut col = El::new("div").class("seats");
    for i in 0..labels.len() as u8 {
        let full = match my_seat {
            Some(me) if me == i => views.first(),
            None => views.get(i as usize),
            _ => None,
        };
        col = col.child(seat_panel(map, labels, v0, i, full, my_seat));
    }
    col
}

fn seat_panel(
    map: &Map,
    labels: &[String],
    v0: &PlayerView,
    i: u8,
    full: Option<&PlayerView>,
    my_seat: Option<u8>,
) -> El {
    let p = &v0.players[i as usize];
    let current = v0.current == i && !matches!(v0.phase, ViewPhase::GameOver);
    let name = if my_seat == Some(i) {
        format!("{} #{i} (you)", labels[i as usize])
    } else {
        format!("{} #{i}", labels[i as usize])
    };
    let mut panel = El::new("div")
        .class(if current { "seat cur" } else { "seat" })
        .child(
            El::new("div")
                .class("seat-head")
                .child(
                    El::new("span")
                        .class("chip")
                        .attr("style", &format!("background:{}", fmt::seat_color(i))),
                )
                .child(El::new("strong").text(&name)),
        )
        .child(El::new("div").class("stats").text(&format!(
            "{} trains · {} cards · {} tickets · {} pts",
            p.trains, p.hand_size, p.ticket_count, p.route_points
        )));

    let Some(fv) = full else {
        return panel;
    };
    let mut hand = El::new("div").class("hand");
    for idx in 0..fv.hand.len() {
        if fv.hand[idx] > 0 {
            hand = hand.child(
                El::new("span")
                    .class("chip n")
                    .attr(
                        "style",
                        &format!(
                            "background:{};color:{}",
                            fmt::card_hex(idx),
                            fmt::card_text_on(idx)
                        ),
                    )
                    .attr("title", fmt::card_label(idx))
                    .text(&fv.hand[idx].to_string()),
            );
        }
    }
    panel = panel.child(hand);

    let mine: Vec<RouteId> = v0
        .route_owner
        .iter()
        .enumerate()
        .filter(|(_, o)| **o == Some(i))
        .map(|(r, _)| r as RouteId)
        .collect();
    let mut list = El::new("div").class("tickets");
    for &t in &fv.tickets {
        let ticket = &map.tickets[t as usize];
        let done = routes_connect(map, &mine, ticket.from, ticket.to);
        list = list.child(
            El::new("div")
                .class(if done { "ticket done" } else { "ticket" })
                .attr("data-hover", &format!("ticket:{t}:{i}"))
                .text(&format!(
                    "{} {} – {} ({})",
                    if done { "✓" } else { "✗" },
                    map.cities[ticket.from as usize].name,
                    map.cities[ticket.to as usize].name,
                    ticket.points
                )),
        );
    }
    panel.child(list)
}

/// The move log, newest first; the bot's note is shown for the newest entry.
pub fn ticker(log: &[(String, Option<String>)]) -> El {
    let mut t = El::new("div").class("ticker");
    for (j, (text, note)) in log.iter().rev().take(10).enumerate() {
        t = t.child(El::new("div").class("entry").text(text));
        if j == 0 && let Some(n) = note {
            t = t.child(El::new("div").class("note").text(n));
        }
    }
    t
}

fn bottombar(g: &GameScreen, v0: &PlayerView, li: &LegalIndex, my_turn: bool) -> El {
    let bar = El::new("div").class("bottombar");
    if g.scores.is_some() {
        return bar.text("Game over.");
    }
    if my_turn {
        if li.pass && g.legal.len() == 1 {
            return bar.text("No legal moves — you must pass. ").child(
                El::new("button")
                    .class("confirm")
                    .attr("data-send", &input::send_act(Action::Pass))
                    .text("Pass"),
            );
        }
        let hint = match v0.phase {
            ViewPhase::DrawingSecond { .. } => {
                "Your turn: draw a second card (face-up or from the deck)."
            }
            _ => "Your turn: click a highlighted route, a face-up card, the deck, or the ticket stack.",
        };
        return bar.class("bottombar my-turn").text(hint);
    }
    if g.seat.is_some() {
        return bar.text(&format!("Waiting for {}…", {
            let c = v0.current as usize;
            format!("{} #{c}", g.labels[c])
        }));
    }
    bar.text("Spectating — every hand is open. Adjust the pace up top.")
}

fn scores_overlay(labels: &[String], scores: &[FinalScore]) -> El {
    let shares = win_shares(scores);
    let mut table = El::new("table").class("scores").child(
        El::new("tr")
            .child(El::new("th").text("seat"))
            .child(El::new("th").text("routes"))
            .child(El::new("th").text("tickets"))
            .child(El::new("th").text("longest"))
            .child(El::new("th").text("total")),
    );
    for (i, s) in scores.iter().enumerate() {
        let win = shares[i] > 0.0;
        table = table.child(
            El::new("tr")
                .class(if win { "win" } else { "" })
                .child(
                    El::new("td")
                        .child(
                            El::new("span")
                                .class("chip")
                                .attr("style", &format!("background:{}", fmt::seat_color(i as u8))),
                        )
                        .text(&format!(
                            " {} #{i}{}",
                            labels[i],
                            if win { " 🏆" } else { "" }
                        )),
                )
                .child(El::new("td").text(&s.route_points.to_string()))
                .child(El::new("td").text(&format!(
                    "{:+} ({}✓ {}✗)",
                    s.ticket_points, s.tickets_completed, s.tickets_failed
                )))
                .child(El::new("td").text(&format!(
                    "{}{}",
                    s.longest_route,
                    if s.longest_route_bonus > 0 { " (+10)" } else { "" }
                )))
                .child(El::new("td").class("total").text(&s.total.to_string())),
        );
    }
    El::new("div").class("overlay").attr("data-ui", "noop").child(
        El::new("div")
            .class("modal wide")
            .attr("data-ui", "noop")
            .child(El::new("h3").text("Final scores"))
            .child(table)
            .child(
                El::new("button")
                    .attr("data-ui", "hidescores")
                    .text("Inspect board"),
            )
            .child(
                El::new("button")
                    .class("confirm")
                    .attr("data-ui", "leave")
                    .text("Back to lobby"),
            ),
    )
}

/// City rings for the seated player's ticket endpoints (green = completed).
/// A city on several tickets stays "pending" until all of them are done.
fn own_ticket_marks(g: &GameScreen, v0: &PlayerView) -> HashMap<CityId, bool> {
    let mut marks = HashMap::new();
    let Some(me) = g.seat else {
        return marks;
    };
    let mine: Vec<RouteId> = v0
        .route_owner
        .iter()
        .enumerate()
        .filter(|(_, o)| **o == Some(me))
        .map(|(r, _)| r as RouteId)
        .collect();
    for &t in &v0.tickets {
        let ticket = &g.map.tickets[t as usize];
        let done = routes_connect(&g.map, &mine, ticket.from, ticket.to);
        for city in [ticket.from, ticket.to] {
            let e = marks.entry(city).or_insert(done);
            *e = *e && done;
        }
    }
    marks
}
