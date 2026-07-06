//! SVG board renderer: cities, routes as strings of train-car rectangles
//! subdivided along the route's polyline, claim coloring, and click targets.
//! Renders purely from `(map, PlayerView)`; play, spectate, and replay all
//! use it.

use std::collections::HashMap;

use ttr_engine::{Action, CityId, Map, PlayerView, Route, RouteId};

use crate::dom::El;
use crate::fmt;

pub struct BoardCtx<'a> {
    pub map: &'a Map,
    /// Any seat's view: the board only reads public state, which all views
    /// agree on.
    pub view: &'a PlayerView,
    /// Routes the viewer may claim right now (legal payments by route);
    /// empty when it is not their turn or they are not playing.
    pub claims: &'a HashMap<RouteId, Vec<Action>>,
    /// Route with the payment chooser open.
    pub selected: Option<RouteId>,
    /// City rings for the viewer's ticket endpoints: `true` = ticket done.
    pub marks: &'a HashMap<CityId, bool>,
    /// Hovered-ticket highlight: its endpoint cities and a cheapest
    /// remaining path between them (empty when unreachable).
    pub hl_cities: &'a [CityId],
    pub hl_routes: &'a [RouteId],
}

pub fn render(ctx: &BoardCtx<'_>) -> El {
    let map = ctx.map;
    let (min, max) = bounds(map);
    let pad = 28.0;
    let mut svg = El::svg("svg").class("board").attr(
        "viewBox",
        &format!(
            "{:.0} {:.0} {:.0} {:.0}",
            min.0 - pad,
            min.1 - pad,
            (max.0 - min.0) + 2.0 * pad,
            (max.1 - min.1) + 2.0 * pad
        ),
    );

    for (i, route) in map.routes.iter().enumerate() {
        svg = svg.child(render_route(ctx, i as RouteId, route));
    }
    for (i, city) in map.cities.iter().enumerate() {
        let mut g = El::svg("g").class("city");
        if ctx.hl_cities.contains(&(i as CityId)) {
            g = g.child(
                El::svg("circle")
                    .class("mark hl")
                    .attr("cx", &fx(city.x))
                    .attr("cy", &fx(city.y))
                    .attr("r", "11"),
            );
        }
        if let Some(&done) = ctx.marks.get(&(i as CityId)) {
            g = g.child(
                El::svg("circle")
                    .class(if done { "mark done" } else { "mark todo" })
                    .attr("cx", &fx(city.x))
                    .attr("cy", &fx(city.y))
                    .attr("r", "8.5"),
            );
        }
        svg = svg.child(
            g.child(
                El::svg("circle")
                    .class("dot")
                    .attr("cx", &fx(city.x))
                    .attr("cy", &fx(city.y))
                    .attr("r", "4.5"),
            )
            .child(
                El::svg("text")
                    .class("label")
                    .attr("x", &fx(city.x))
                    .attr("y", &fx(city.y - 8.0))
                    .text(&city.name),
            ),
        );
    }
    svg
}

fn render_route(ctx: &BoardCtx<'_>, id: RouteId, route: &Route) -> El {
    let map = ctx.map;
    let pts = polyline(map, route);
    let owner = ctx.view.route_owner[id as usize];
    let claimable = ctx.claims.contains_key(&id);

    let mut class = String::from("route");
    if owner.is_some() {
        class.push_str(" owned");
    }
    if claimable {
        class.push_str(" can-claim");
    }
    if ctx.selected == Some(id) {
        class.push_str(" sel");
    }
    let mut g = El::svg("g").class(&class);

    // Every car draws its route-colored slot; a claimed car adds a smaller
    // seat-colored train inset on top, so the slot outline stays visible as
    // a second border and built trains read differently from empty routes.
    for (cx, cy, angle, len) in cars(&pts, route.length) {
        let w = (len - 3.5).max(3.0);
        let place = format!("translate({} {}) rotate({})", fx(cx), fx(cy), fx(angle));
        g = g.child(
            El::svg("rect")
                .attr("x", &fx(-w / 2.0))
                .attr("y", "-4")
                .attr("width", &fx(w))
                .attr("height", "8")
                .attr("rx", "1.5")
                .attr("fill", fmt::color_hex(route.color))
                .attr("transform", &place),
        );
        if let Some(seat) = owner {
            let tw = (w - 3.0).max(2.0);
            g = g.child(
                El::svg("rect")
                    .class("train")
                    .attr("x", &fx(-tw / 2.0))
                    .attr("y", "-2.5")
                    .attr("width", &fx(tw))
                    .attr("height", "5")
                    .attr("rx", "1")
                    .attr("fill", fmt::seat_color(seat))
                    .attr("transform", &place),
            );
        }
    }

    let points: Vec<String> = pts.iter().map(|p| format!("{},{}", fx(p.0), fx(p.1))).collect();
    if ctx.hl_routes.contains(&id) {
        g = g.child(
            El::svg("polyline")
                .class("suggest-line")
                .attr("points", &points.join(" ")),
        );
    }
    let mut hit = El::svg("polyline")
        .class("hit")
        .attr("points", &points.join(" "));
    if claimable {
        hit = hit.attr("data-ui", &format!("route:{id}"));
    }
    g.child(hit).child(El::svg("title").text(&format!(
        "{} ({}, {})",
        fmt::route_name(map, id),
        fmt::color_name(route.color),
        route.length
    )))
}

fn bounds(map: &Map) -> ((f32, f32), (f32, f32)) {
    let mut min = (f32::MAX, f32::MAX);
    let mut max = (f32::MIN, f32::MIN);
    let mut take = |x: f32, y: f32| {
        min.0 = min.0.min(x);
        min.1 = min.1.min(y);
        max.0 = max.0.max(x);
        max.1 = max.1.max(y);
    };
    for c in &map.cities {
        take(c.x, c.y);
    }
    for r in &map.routes {
        for p in &r.path {
            take(p[0], p[1]);
        }
    }
    (min, max)
}

/// Render geometry: the map's polyline, or the straight city-to-city
/// segment when the map file gives none.
fn polyline(map: &Map, route: &Route) -> Vec<(f32, f32)> {
    if route.path.len() >= 2 {
        route.path.iter().map(|p| (p[0], p[1])).collect()
    } else {
        let a = &map.cities[route.from as usize];
        let b = &map.cities[route.to as usize];
        vec![(a.x, a.y), (b.x, b.y)]
    }
}

/// Subdivide a polyline into `n` equal-arclength cars: midpoint position,
/// angle (degrees), and car length.
fn cars(pts: &[(f32, f32)], n: u8) -> Vec<(f32, f32, f32, f32)> {
    let segs: Vec<(f32, f32, f32, f32, f32)> = pts
        .windows(2)
        .map(|w| {
            let (dx, dy) = (w[1].0 - w[0].0, w[1].1 - w[0].1);
            (w[0].0, w[0].1, dx, dy, (dx * dx + dy * dy).sqrt())
        })
        .collect();
    let total: f32 = segs.iter().map(|s| s.4).sum();
    if total <= 0.0 {
        return Vec::new();
    }
    let car = total / n as f32;
    (0..n)
        .map(|i| {
            let target = (i as f32 + 0.5) * car;
            let mut walked = 0.0;
            for &(x, y, dx, dy, len) in &segs {
                if walked + len >= target && len > 0.0 {
                    let t = (target - walked) / len;
                    let angle = dy.atan2(dx).to_degrees();
                    return (x + dx * t, y + dy * t, angle, car);
                }
                walked += len;
            }
            let &(x, y, dx, dy, _) = segs.last().expect("nonempty polyline");
            (x + dx, y + dy, dy.atan2(dx).to_degrees(), car)
        })
        .collect()
}

/// Compact coordinate formatting for attributes.
fn fx(v: f32) -> String {
    format!("{v:.1}")
}
