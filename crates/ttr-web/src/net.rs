//! Websocket client: connect to the server's `/ws` endpoint and serialize
//! `ClientMsg`s. Incoming frames are wired to the app in `lib.rs`.

use ttr_protocol::ClientMsg;
use web_sys::WebSocket;

use crate::dom;

pub struct Net {
    pub ws: WebSocket,
}

impl Net {
    /// Connect to `/ws` on the serving host (`ws:`/`wss:` following the
    /// page's protocol).
    pub fn connect() -> Net {
        let location = dom::window().location();
        let host = location.host().unwrap_or_default();
        let host = if host.is_empty() {
            "127.0.0.1:8080".to_string() // opened as file://; assume defaults
        } else {
            host
        };
        let scheme = match location.protocol().as_deref() {
            Ok("https:") => "wss",
            _ => "ws",
        };
        let url = format!("{scheme}://{host}/ws");
        let ws = WebSocket::new(&url).expect("websocket connect");
        Net { ws }
    }

    pub fn send(&self, msg: &ClientMsg) {
        let text = serde_json::to_string(msg).expect("wire types serialize");
        // A send error means the socket is closed; the onclose handler
        // already shows the disconnect banner.
        let _ = self.ws.send_with_str(&text);
    }
}
