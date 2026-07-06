//! Replay viewer: the same board and omniscient seat panels as spectating,
//! plus a scrub bar, step buttons, autoplay, and the bot-note panel.
//! Stepping and autoplay are a client-driven stream of `Seek`s; the server
//! rebuilds each position.

use std::collections::HashMap;

use crate::app::ReplayScreen;
use crate::dom::El;
use crate::{board, hud};

pub fn render(r: &ReplayScreen) -> El {
    let Some(v0) = r.views.first() else {
        return El::new("div").class("loading").text("Loading replay…");
    };
    let claims = HashMap::new();
    let marks = HashMap::new();
    let ctx = board::BoardCtx {
        map: &r.map,
        view: v0,
        claims: &claims,
        selected: None,
        marks: &marks,
    };

    let notebox = {
        let mut b = El::new("div").class("ticker");
        match &r.cur {
            Some((text, note)) => {
                b = b.child(El::new("div").class("entry").text(text));
                if let Some(n) = note {
                    b = b.child(El::new("div").class("note").text(n));
                }
            }
            None => b = b.child(El::new("div").class("entry hint").text("Start of game.")),
        }
        b
    };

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
                .child(hud::supply(v0, None)),
        )
        .child(
            El::new("div")
                .class("main")
                .child(El::new("div").class("board-wrap").child(board::render(&ctx)))
                .child(
                    El::new("div")
                        .class("sidebar")
                        .child(hud::seat_panels(&r.map, &r.labels, &r.views, None))
                        .child(notebox),
                ),
        )
        .child(controls(r))
}

fn controls(r: &ReplayScreen) -> El {
    let btn = |ui: &str, label: &str, title: &str| {
        El::new("button")
            .attr("data-ui", ui)
            .attr("title", title)
            .text(label)
    };
    El::new("div")
        .class("bottombar controls")
        .child(btn("seek:0", "⏮", "start"))
        .child(btn("step:-1", "‹", "back one action"))
        .child(if r.playing.is_some() {
            btn("pause", "⏸", "pause")
        } else {
            btn("play", "▶", "autoplay")
        })
        .child(btn("step:1", "›", "forward one action"))
        .child(btn("seek:end", "⏭", "end"))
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
}
