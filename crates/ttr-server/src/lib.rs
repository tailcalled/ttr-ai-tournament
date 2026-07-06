//! Axum server: `GET /` serves the built web bundle (when given a static
//! dir), `GET /ws` is the single websocket endpoint. Each live game is one
//! tokio task owning the `GameState`; connections talk to it over a command
//! channel. Replays are scrubbed server-side by re-applying action prefixes.

use std::path::PathBuf;
use std::sync::Arc;

use axum::Router;
use axum::routing::get;
use tower_http::services::ServeDir;

pub mod game;
pub mod state;
pub mod tournament;
pub mod ws;

pub use state::AppState;

pub fn app(state: Arc<AppState>, static_dir: Option<PathBuf>) -> Router {
    let router = Router::new().route("/ws", get(ws::ws_handler));
    let router = match static_dir {
        Some(dir) => router.fallback_service(ServeDir::new(dir)),
        None => router.route(
            "/",
            get(|| async { "ttr-server running; no web UI built (pass --static-dir)" }),
        ),
    };
    router.with_state(state)
}
