//! Pure Ticket To Ride rules engine: deterministic, IO-free, synchronous.
//! Driven entirely by `GameState::apply(action)` from outside; the same code
//! runs in the tournament runner, the server, and the WASM client.

pub mod actions;
pub mod apply;
pub mod map;
pub mod rng;
pub mod ruleset;
pub mod score;
pub mod state;
pub mod view;

pub use actions::Action;
pub use apply::{Event, IllegalAction};
pub use map::{City, CityId, Color, Map, MapError, Route, RouteId, Ticket, TicketId};
pub use rng::GameRng;
pub use ruleset::{LocoDrawRule, Ruleset};
pub use score::{FinalScore, final_scores, longest_trail, routes_connect, ticket_path};
pub use state::{Card, GameState, Hand, PlayerState, TurnPhase};
pub use view::{PlayerView, PublicPlayer, ViewPhase};
