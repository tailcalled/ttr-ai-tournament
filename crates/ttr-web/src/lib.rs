//! WASM web UI: lobby, live play, spectating, and replay viewing against
//! `ttr-server`'s websocket protocol. No framework: `wasm-bindgen` +
//! `web-sys` building SVG/HTML DOM directly.
//!
//! Event handling is fully delegated: two document-level listeners dispatch
//! on `data-send` (a serialized `ClientMsg` to send verbatim) and `data-ui`
//! (a local `"verb:arg"` command), plus `change` on `data-input` controls.
//! No per-element closures, so full re-renders leak nothing.

mod app;
mod board;
mod dom;
mod explorer;
mod fmt;
mod hud;
mod input;
mod lobby;
mod net;
mod replay;

use ttr_protocol::ClientMsg;
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::prelude::*;
use web_sys::{Element, Event, MessageEvent};

#[wasm_bindgen(start)]
pub fn start() {
    std::panic::set_hook(Box::new(|info| {
        web_sys::console::error_1(&info.to_string().into());
    }));

    let net = net::Net::connect();
    let ws = net.ws.clone();
    app::install(app::App::new(net));

    let onmessage = Closure::wrap(Box::new(move |e: MessageEvent| {
        let Some(text) = e.data().as_string() else {
            return;
        };
        match serde_json::from_str(&text) {
            Ok(msg) => app::with_app(|a| a.handle(msg)),
            Err(err) => {
                web_sys::console::error_1(&format!("bad server message: {err}").into());
            }
        }
    }) as Box<dyn FnMut(MessageEvent)>);
    ws.set_onmessage(Some(onmessage.as_ref().unchecked_ref()));
    onmessage.forget();

    let onclose = Closure::wrap(Box::new(move |_: Event| {
        app::with_app(|a| a.disconnected());
    }) as Box<dyn FnMut(Event)>);
    ws.set_onclose(Some(onclose.as_ref().unchecked_ref()));
    onclose.forget();

    let doc = dom::document();
    let onclick = Closure::wrap(Box::new(|e: Event| {
        let Some(el) = e.target().and_then(|t| t.dyn_into::<Element>().ok()) else {
            return;
        };
        // data-send wins over data-ui, so a send button inside a
        // close-on-backdrop overlay sends rather than closes.
        if let Ok(Some(host)) = el.closest("[data-send]") {
            if let Some(json) = host.get_attribute("data-send") {
                match serde_json::from_str::<ClientMsg>(&json) {
                    Ok(msg) => app::with_app(|a| a.net.send(&msg)),
                    Err(err) => {
                        web_sys::console::error_1(&format!("bad data-send: {err}").into());
                    }
                }
            }
            return;
        }
        if let Ok(Some(host)) = el.closest("[data-ui]")
            && let Some(cmd) = host.get_attribute("data-ui")
            && cmd != "noop"
        {
            app::with_app(|a| a.ui(&cmd));
        }
    }) as Box<dyn FnMut(Event)>);
    doc.add_event_listener_with_callback("click", onclick.as_ref().unchecked_ref())
        .expect("click listener");
    onclick.forget();

    let onchange = Closure::wrap(Box::new(|e: Event| {
        let Some(el) = e.target().and_then(|t| t.dyn_into::<Element>().ok()) else {
            return;
        };
        if let Some(key) = el.get_attribute("data-input") {
            let value = dom::element_value(&el);
            app::with_app(|a| a.on_change(&key, &value));
        }
    }) as Box<dyn FnMut(Event)>);
    doc.add_event_listener_with_callback("change", onchange.as_ref().unchecked_ref())
        .expect("change listener");
    onchange.forget();

    // Hover targets carry `data-hover="ticket:<id>:<seat>"`. Moving onto
    // anything without one clears the highlight, so no mouseout pairing is
    // needed; the app only re-renders when the hovered ticket changes.
    let onover = Closure::wrap(Box::new(|e: Event| {
        let target = e
            .target()
            .and_then(|t| t.dyn_into::<Element>().ok())
            .and_then(|el| el.closest("[data-hover]").ok().flatten())
            .and_then(|host| host.get_attribute("data-hover"))
            .and_then(|v| {
                let mut parts = v.strip_prefix("ticket:")?.split(':');
                let ticket = parts.next()?.parse().ok()?;
                let seat = parts.next()?.parse().ok()?;
                Some((ticket, seat))
            });
        app::with_app(|a| a.hover(target));
    }) as Box<dyn FnMut(Event)>);
    doc.add_event_listener_with_callback("mouseover", onover.as_ref().unchecked_ref())
        .expect("mouseover listener");
    onover.forget();

    // Replay keyboard shortcuts. Form controls keep their native keys.
    let onkey = Closure::wrap(Box::new(|e: web_sys::KeyboardEvent| {
        if let Some(el) = e.target().and_then(|t| t.dyn_into::<Element>().ok())
            && matches!(el.tag_name().as_str(), "INPUT" | "SELECT" | "TEXTAREA")
        {
            return;
        }
        let key = e.key();
        let mut handled = false;
        app::with_app(|a| handled = a.key(&key));
        if handled {
            e.prevent_default();
        }
    }) as Box<dyn FnMut(web_sys::KeyboardEvent)>);
    doc.add_event_listener_with_callback("keydown", onkey.as_ref().unchecked_ref())
        .expect("keydown listener");
    onkey.forget();

    app::with_app(|a| a.render());
}
