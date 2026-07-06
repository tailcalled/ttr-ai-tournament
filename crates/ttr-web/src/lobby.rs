//! Lobby screen: live games to join or spectate, the create-game form, the
//! replay list (tournament folders collapsed), and the tournaments panel
//! (running jobs, explorer entry point, run-tournament form).

use std::collections::BTreeMap;

use ttr_engine::{LocoDrawRule, Ruleset};
use ttr_protocol::{ClientMsg, GameConfig, SeatConfig, TournamentConfig, TournamentInfo};

use crate::app::{App, LobbyData, LobbyScreen, Screen};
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

    root.child(
        El::new("div")
            .class("cols")
            .child(games)
            .child(create)
            .child(replays_panel(s, d))
            .child(tournaments_panel(s, d)),
    )
}

/// Replay list: loose files (live games) newest first, then one collapsed
/// group per directory — tournament runs hold hundreds of files.
fn replays_panel(s: &LobbyScreen, d: &LobbyData) -> El {
    let mut replays = El::new("div").class("panel").child(El::new("h2").text("Replays"));
    if d.replays.is_empty() {
        replays = replays.child(El::new("p").class("hint").text("No replays yet."));
    }
    let mut loose: Vec<&str> = Vec::new();
    let mut folders: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for name in &d.replays {
        match name.split_once('/') {
            Some((dir, _)) => folders.entry(dir).or_default().push(name),
            None => loose.push(name),
        }
    }
    loose.sort_by(|a, b| b.cmp(a)); // live-<stamp>… sorts newest first
    for name in loose {
        replays = replays.child(replay_link(name, name));
    }
    for (dir, entries) in folders {
        let open = s.open_folders.contains(dir);
        replays = replays.child(
            El::new("button")
                .class("linkish folder")
                .attr("id", &format!("folder-{dir}"))
                .attr("data-ui", &format!("folder:{dir}"))
                .text(&folder_line(dir, open, entries.len())),
        );
        if open {
            for name in entries {
                let label = name.split_once('/').map_or(name, |(_, rest)| rest);
                replays = replays.child(replay_link(name, label));
            }
        }
    }
    replays
}

fn replay_link(name: &str, label: &str) -> El {
    El::new("button")
        .class("linkish replay-link")
        .attr("data-ui", &format!("replay:{name}"))
        .text(label)
}

/// Tournament jobs with progress, explorer selection, and the run form.
fn tournaments_panel(s: &LobbyScreen, d: &LobbyData) -> El {
    let mut panel = El::new("div")
        .class("panel")
        .child(El::new("h2").text("Tournaments"));

    for job in &d.tournaments {
        panel = panel.child(
            El::new("div")
                .class("job-row")
                .child(El::new("span").class("job-name").text(&job.name))
                .child(
                    El::new("span")
                        .class("hint")
                        .attr("id", &format!("job-{}", job.name))
                        .text(&job_line(job)),
                ),
        );
    }

    if d.summaries.is_empty() {
        panel = panel.child(
            El::new("p")
                .class("hint")
                .text("No summaries yet — run a tournament (or ttr-runner) first."),
        );
    }
    for e in &d.summaries {
        let on = s.sel_summaries.contains(&e.name);
        panel = panel.child(
            El::new("button")
                .class(if on { "tick on sum" } else { "tick sum" })
                .attr("data-ui", &format!("selsum:{}", e.name))
                .text(&format!(
                    "{} {} — {} games, {} {}p, {}",
                    if on { "☑" } else { "☐" },
                    e.name,
                    e.summary.games,
                    e.summary.mode,
                    e.summary.players,
                    e.summary.locomotive_rule,
                )),
        );
    }
    if !d.summaries.is_empty() {
        panel = panel.child(
            El::new("button")
                .class("confirm")
                .attr("data-ui", "explore")
                .text("Explore selected (all if none ticked)"),
        );
    }

    panel = panel
        .child(El::new("h2").class("form-title").text("Run tournament"))
        .child(labeled("Map", {
            let mut sel = El::new("select").attr("id", "ft-map");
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
        .child(labeled("Bots", {
            let mut boxes = El::new("div").class("botchecks");
            for b in &d.bots {
                boxes = boxes
                    .child(
                        El::new("input")
                            .attr("type", "checkbox")
                            .attr("id", &format!("ft-bot-{b}"))
                            .attr("checked", ""),
                    )
                    .child(El::new("label").attr("for", &format!("ft-bot-{b}")).text(b));
            }
            boxes
        }))
        .child(labeled("Mode", {
            let mut sel = El::new("select").attr("id", "ft-mode");
            for m in ["melee", "duel"] {
                sel = sel.child(El::new("option").attr("value", m).text(m));
            }
            sel
        }))
        .child(labeled(
            "Players",
            El::new("input")
                .attr("id", "ft-players")
                .attr("type", "number")
                .attr("min", "2")
                .attr("max", "5")
                .attr("value", "4"),
        ))
        .child(labeled("Loco rule", {
            let mut sel = El::new("select").attr("id", "ft-rule");
            for (v, label) in [
                ("official", "Official"),
                ("unrestricted", "Unrestricted"),
                ("second-blind", "Second must be blind"),
            ] {
                sel = sel.child(El::new("option").attr("value", v).text(label));
            }
            sel
        }))
        .child(labeled(
            "Games",
            El::new("input")
                .attr("id", "ft-games")
                .attr("type", "number")
                .attr("value", "500"),
        ))
        .child(labeled(
            "Seed",
            El::new("input")
                .attr("id", "ft-seed")
                .attr("placeholder", "random"),
        ))
        .child(
            El::new("button")
                .class("confirm big")
                .attr("data-ui", "runtournament")
                .text("Run tournament"),
        );
    panel
}

fn job_line(job: &TournamentInfo) -> String {
    if job.failed {
        format!("failed after {} games (see runner.log)", job.done)
    } else if job.finished {
        format!("finished — {} games", job.done)
    } else {
        format!("running — {} / ~{} games", job.done, job.total)
    }
}

fn folder_line(dir: &str, open: bool, count: usize) -> String {
    format!("{} {dir} — {count} games", if open { "▾" } else { "▸" })
}

/// True when only tournament progress can differ — job counters, and replay
/// files accumulating inside a *running* job's directory. The lobby then
/// patches those texts in place instead of re-rendering, so the 2s progress
/// poll never clobbers half-filled forms.
pub fn same_except_progress(old: &LobbyData, new: &LobbyData) -> bool {
    let running: Vec<&str> = new
        .tournaments
        .iter()
        .filter(|t| !t.finished)
        .map(|t| t.name.as_str())
        .collect();
    let stable = |replays: &[String]| -> Vec<String> {
        replays
            .iter()
            .filter(|r| {
                r.split_once('/')
                    .is_none_or(|(dir, _)| !running.contains(&dir))
            })
            .cloned()
            .collect()
    };
    old.maps == new.maps
        && old.bots == new.bots
        && old.games == new.games
        && stable(&old.replays) == stable(&new.replays)
        && old.summaries == new.summaries
        && old.tournaments.len() == new.tournaments.len()
        && old
            .tournaments
            .iter()
            .zip(&new.tournaments)
            .all(|(a, b)| a.name == b.name && a.finished == b.finished && a.failed == b.failed)
}

/// In-place update of job progress and running-folder counts (see
/// `same_except_progress`). Entries inside an open running folder refresh
/// on the next full render (toggling the folder forces one).
pub fn patch_tournaments(s: &LobbyScreen, d: &LobbyData) {
    for job in &d.tournaments {
        if let Some(el) = dom::by_id(&format!("job-{}", job.name)) {
            el.set_text_content(Some(&job_line(job)));
        }
        if let Some(el) = dom::by_id(&format!("folder-{}", job.name)) {
            let count = d
                .replays
                .iter()
                .filter(|r| r.split_once('/').is_some_and(|(dir, _)| dir == job.name))
                .count();
            let open = s.open_folders.contains(&job.name);
            el.set_text_content(Some(&folder_line(&job.name, open, count)));
        }
    }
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

/// Read the run-tournament form and send `StartTournament`. The server
/// validates and answers with a fresh lobby (or an `Error` toast).
pub fn submit_tournament(app: &mut App) {
    let Screen::Lobby(s) = &app.screen else {
        return;
    };
    let Some(d) = &s.data else {
        return;
    };
    let bots: Vec<String> = d
        .bots
        .iter()
        .filter(|b| dom::checked_of(&format!("ft-bot-{b}")))
        .cloned()
        .collect();
    if bots.len() < 2 {
        dom::toast("pick at least two bots");
        return;
    }
    let loco_draw = match dom::value_of("ft-rule").as_str() {
        "unrestricted" => LocoDrawRule::Unrestricted,
        "second-blind" => LocoDrawRule::SecondMustBeBlind,
        _ => LocoDrawRule::Official,
    };
    let config = TournamentConfig {
        map: dom::value_of("ft-map"),
        bots,
        mode: dom::value_of("ft-mode"),
        players: dom::value_of("ft-players").trim().parse().unwrap_or(4),
        ruleset: Ruleset { loco_draw },
        games: dom::value_of("ft-games").trim().parse().unwrap_or(500),
        seed: dom::value_of("ft-seed").trim().parse().ok(),
    };
    app.net.send(&ClientMsg::StartTournament { config });
}
