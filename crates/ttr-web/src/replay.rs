//! Replay viewer: the board plus either omniscient seat panels or a single
//! seat's perspective, a scrub bar, step buttons (also ←/→/Space/Home/End),
//! autoplay, jump-to-decision navigation, the bot-note panel, and human
//! annotations ("what should have been done here"), persisted server-side.
//! Stepping and autoplay are a client-driven stream of `Seek`s; the server
//! rebuilds each position.

use std::collections::HashMap;

use ttr_engine::TicketId;

use crate::app::ReplayScreen;
use crate::dom::El;
use crate::{board, hud};

pub fn render(r: &ReplayScreen, hover: Option<(TicketId, u8)>) -> El {
    let Some(v0) = r.views.first() else {
        return El::new("div").class("loading").text("Loading replay…");
    };
    let claims = HashMap::new();
    let marks = HashMap::new();
    let (hl_cities, hl_routes) = hud::hover_highlight(&r.map, v0, hover);
    let ctx = board::BoardCtx {
        map: &r.map,
        view: v0,
        claims: &claims,
        selected: None,
        marks: &marks,
        hl_cities: &hl_cities,
        hl_routes: &hl_routes,
    };

    // Perspective: omniscient (all views) or a single seat's own view. The
    // board is public state either way; the panels and notes are not.
    let perspective = r.perspective.filter(|&p| (p as usize) < r.views.len());
    let panels = match perspective {
        Some(p) => hud::seat_panels(
            &r.map,
            &r.labels,
            std::slice::from_ref(&r.views[p as usize]),
            Some(p),
        ),
        None => hud::seat_panels(&r.map, &r.labels, &r.views, None),
    };

    let notebox = {
        let mut b = El::new("div").class("ticker");
        match &r.cur {
            Some((seat, text, note)) => {
                b = b.child(El::new("div").class("entry").text(text));
                // A bot's note discusses its hidden hand and tickets: from a
                // single seat's perspective, only that seat's notes show.
                let visible = perspective.is_none_or(|p| p == *seat);
                if let Some(n) = note
                    && visible
                {
                    b = b.child(El::new("div").class("note").text(n));
                }
            }
            None => b = b.child(El::new("div").class("entry hint").text("Start of game.")),
        }
        b
    };

    let mut persp_sel = El::new("select")
        .attr("data-input", "perspective")
        .attr("title", "watch as");
    persp_sel = persp_sel.child(
        El::new("option")
            .attr("value", "all")
            .attr_if(perspective.is_none(), "selected", "")
            .text("everyone"),
    );
    for (i, label) in r.labels.iter().enumerate() {
        persp_sel = persp_sel.child(
            El::new("option")
                .attr("value", &i.to_string())
                .attr_if(perspective == Some(i as u8), "selected", "")
                .text(&format!("{label} #{i}")),
        );
    }

    El::new("div")
        .class("game replay")
        .child(
            El::new("div")
                .class("topbar")
                .child(
                    El::new("button")
                        .class("linkish")
                        .attr("data-ui", "leave")
                        .text("← Lobby"),
                )
                .child(El::new("div").class("title").text(&format!("{} (replay)", r.map.name)))
                .child(
                    El::new("div")
                        .class("turn")
                        .text(&format!("move {} / {}", r.index, r.num_actions)),
                )
                .child(
                    El::new("div")
                        .class("pace")
                        .child(El::new("span").text("view as"))
                        .child(persp_sel),
                )
                .child(hud::supply(v0, None)),
        )
        .child(
            El::new("div")
                .class("main")
                .child(El::new("div").class("board-wrap").child(board::render(&ctx)))
                .child(
                    El::new("div")
                        .class("sidebar")
                        .child(panels)
                        .child(notebox)
                        .child(annotation_panel(r)),
                ),
        )
        .child(controls(r))
}

/// The human-annotation editor for the current position, plus quick links
/// to every annotated position in this replay.
fn annotation_panel(r: &ReplayScreen) -> El {
    let current = r.notes.get(&r.index).map(String::as_str).unwrap_or("");
    let mut panel = El::new("div")
        .class("notes-panel")
        .child(El::new("h3").text(&format!("Your note at move {}", r.index)))
        .child(
            El::new("textarea")
                .attr("id", "f-note")
                .attr("rows", "3")
                .attr("placeholder", "what should have been done here?")
                .text(current),
        )
        .child(
            El::new("button")
                .class("confirm")
                .attr("data-ui", "savenote")
                .text("Save note"),
        );
    if !r.notes.is_empty() {
        let mut row = El::new("div")
            .class("note-links")
            .child(El::new("span").class("hint").text("notes at: "));
        for &idx in r.notes.keys() {
            row = row.child(
                El::new("button")
                    .class("linkish")
                    .attr("data-ui", &format!("seek:{idx}"))
                    .text(&idx.to_string()),
            );
        }
        panel = panel.child(row);
    }
    panel
}

fn controls(r: &ReplayScreen) -> El {
    let btn = |ui: &str, label: &str, title: &str| {
        El::new("button")
            .attr("data-ui", ui)
            .attr("title", title)
            .text(label)
    };

    let mut seat_sel = El::new("select")
        .attr("data-input", "jumpseat")
        .attr("title", "jump: acting seat");
    seat_sel = seat_sel.child(
        El::new("option")
            .attr("value", "any")
            .attr_if(r.jump_seat.is_none(), "selected", "")
            .text("any seat"),
    );
    for (i, label) in r.labels.iter().enumerate() {
        seat_sel = seat_sel.child(
            El::new("option")
                .attr("value", &i.to_string())
                .attr_if(r.jump_seat == Some(i as u8), "selected", "")
                .text(&format!("{label} #{i}")),
        );
    }
    let mut kind_sel = El::new("select")
        .attr("data-input", "jumpkind")
        .attr("title", "jump: action kind");
    for (v, label) in [
        ("any", "any move"),
        ("claim", "route claims"),
        ("draw", "card draws"),
        ("tickets", "ticket draws/keeps"),
        ("pass", "passes"),
    ] {
        kind_sel = kind_sel.child(
            El::new("option")
                .attr("value", v)
                .attr_if(r.jump_kind == v, "selected", "")
                .text(label),
        );
    }

    El::new("div")
        .class("bottombar controls")
        .child(btn("seek:0", "⏮", "start (Home)"))
        .child(btn("step:-1", "‹", "back one action (←)"))
        .child(if r.playing.is_some() {
            btn("pause", "⏸", "pause (Space)")
        } else {
            btn("play", "▶", "autoplay (Space)")
        })
        .child(btn("step:1", "›", "forward one action (→)"))
        .child(btn("seek:end", "⏭", "end (End)"))
        .child(
            El::new("input")
                .class("scrub")
                .attr("type", "range")
                .attr("min", "0")
                .attr("max", &r.num_actions.to_string())
                .attr("value", &r.index.to_string())
                .attr("data-input", "scrub"),
        )
        .child({
            let mut sel = El::new("select").attr("data-input", "speed").attr("title", "autoplay speed");
            for (ms, label) in [(1200, "slow"), (600, "normal"), (250, "fast"), (80, "turbo")] {
                sel = sel.child(
                    El::new("option")
                        .attr("value", &ms.to_string())
                        .attr_if(r.speed_ms == ms, "selected", "")
                        .text(label),
                );
            }
            sel
        })
        .child(El::new("span").class("jump-label hint").text("jump:"))
        .child(seat_sel)
        .child(kind_sel)
        .child(btn("jump:-1", "⇠", "previous matching move"))
        .child(btn("jump:1", "⇢", "next matching move"))
}
