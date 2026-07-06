//! Map data: cities, routes, tickets. Loaded from JSON at runtime; string city
//! ids in the file are interned to dense indices for the engine.
//!
//! `Map` round-trips through its *source form*: `Serialize` projects back to
//! the asset-file shape (string city ids, `"gray"`, no derived fields) and
//! `Deserialize` runs the full validation, so every door into the type checks
//! structure. A consequence: re-serializing emits the canonical source form,
//! not the original file bytes — unknown extra fields do not survive.

use serde::de::Error as _;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt;

/// The eight train-card / route colors. Locomotives are not a `Color`; see
/// [`crate::state::Card`]. Gray routes are `Option<Color>::None`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Color {
    Purple,
    Blue,
    Orange,
    White,
    Green,
    Yellow,
    Black,
    Red,
}

impl Color {
    pub const ALL: [Color; 8] = [
        Color::Purple,
        Color::Blue,
        Color::Orange,
        Color::White,
        Color::Green,
        Color::Yellow,
        Color::Black,
        Color::Red,
    ];

    pub fn index(self) -> usize {
        self as usize
    }
}

pub type CityId = u16;
pub type RouteId = u16;
pub type TicketId = u16;

#[derive(Clone, Debug)]
pub struct City {
    /// Stable string id from the JSON file (used in route/ticket references).
    pub key: String,
    pub name: String,
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Debug)]
pub struct Route {
    pub from: CityId,
    pub to: CityId,
    pub length: u8,
    /// `None` = gray (any single color pays).
    pub color: Option<Color>,
    /// Render geometry; unused by the rules.
    pub path: Vec<[f32; 2]>,
    /// The other half of a double route, if any.
    pub double_with: Option<RouteId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ticket {
    pub from: CityId,
    pub to: CityId,
    pub points: u8,
}

#[derive(Clone, Debug)]
pub struct Map {
    pub name: String,
    pub cities: Vec<City>,
    pub routes: Vec<Route>,
    pub tickets: Vec<Ticket>,
    /// Double routes are only both usable at or above this player count;
    /// below it, claiming one closes its twin for everyone.
    pub double_route_min_players: u8,
    pub trains_per_player: u8,
}

#[derive(Debug)]
pub enum MapError {
    Json(serde_json::Error),
    DuplicateCity(String),
    UnknownCity(String),
    BadRouteLength { from: String, to: String, length: u8 },
    BadColor(String),
    TripleRoute(String, String),
    SelfLoop(String),
    DegenerateTicket(String),
}

impl fmt::Display for MapError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MapError::Json(e) => write!(f, "map JSON: {e}"),
            MapError::DuplicateCity(c) => write!(f, "duplicate city id {c:?}"),
            MapError::UnknownCity(c) => write!(f, "reference to unknown city {c:?}"),
            MapError::BadRouteLength { from, to, length } => {
                write!(f, "route {from}-{to} has length {length} (must be 1..=6)")
            }
            MapError::BadColor(c) => write!(f, "unknown color {c:?}"),
            MapError::TripleRoute(a, b) => {
                write!(f, "more than two routes between {a} and {b}")
            }
            MapError::SelfLoop(c) => write!(f, "route from {c} to itself"),
            MapError::DegenerateTicket(c) => write!(f, "ticket from {c} to itself"),
        }
    }
}

impl std::error::Error for MapError {}

#[derive(Deserialize)]
struct RawMap {
    name: String,
    cities: Vec<RawCity>,
    routes: Vec<RawRoute>,
    tickets: Vec<RawTicket>,
    #[serde(default = "default_double_min")]
    double_route_min_players: u8,
    #[serde(default = "default_trains")]
    trains_per_player: u8,
}

fn default_double_min() -> u8 {
    4
}

fn default_trains() -> u8 {
    45
}

#[derive(Deserialize)]
struct RawCity {
    id: String,
    name: String,
    x: f32,
    y: f32,
}

#[derive(Deserialize)]
struct RawRoute {
    from: String,
    to: String,
    length: u8,
    color: String,
    #[serde(default)]
    path: Vec<[f32; 2]>,
}

#[derive(Deserialize)]
struct RawTicket {
    from: String,
    to: String,
    points: u8,
}

impl TryFrom<RawMap> for Map {
    type Error = MapError;

    fn try_from(raw: RawMap) -> Result<Map, MapError> {
        let mut index: HashMap<&str, CityId> = HashMap::new();
        for (i, c) in raw.cities.iter().enumerate() {
            if index.insert(&c.id, i as CityId).is_some() {
                return Err(MapError::DuplicateCity(c.id.clone()));
            }
        }
        let lookup = |key: &str| -> Result<CityId, MapError> {
            index
                .get(key)
                .copied()
                .ok_or_else(|| MapError::UnknownCity(key.to_string()))
        };

        let cities = raw
            .cities
            .iter()
            .map(|c| City {
                key: c.id.clone(),
                name: c.name.clone(),
                x: c.x,
                y: c.y,
            })
            .collect();

        let mut routes = Vec::with_capacity(raw.routes.len());
        for r in &raw.routes {
            let from = lookup(&r.from)?;
            let to = lookup(&r.to)?;
            if from == to {
                return Err(MapError::SelfLoop(r.from.clone()));
            }
            if !(1..=6).contains(&r.length) {
                return Err(MapError::BadRouteLength {
                    from: r.from.clone(),
                    to: r.to.clone(),
                    length: r.length,
                });
            }
            let color = match r.color.as_str() {
                "gray" => None,
                other => Some(
                    serde_json::from_value(serde_json::Value::String(other.to_string()))
                        .map_err(|_| MapError::BadColor(other.to_string()))?,
                ),
            };
            routes.push(Route {
                from,
                to,
                length: r.length,
                color,
                path: r.path.clone(),
                double_with: None,
            });
        }

        // Pair double routes by (unordered) endpoint pair.
        let mut by_pair: HashMap<(CityId, CityId), Vec<RouteId>> = HashMap::new();
        for (i, r) in routes.iter().enumerate() {
            let pair = (r.from.min(r.to), r.from.max(r.to));
            by_pair.entry(pair).or_default().push(i as RouteId);
        }
        for ((a, b), ids) in &by_pair {
            match ids.as_slice() {
                [_] => {}
                [x, y] => {
                    routes[*x as usize].double_with = Some(*y);
                    routes[*y as usize].double_with = Some(*x);
                }
                _ => {
                    return Err(MapError::TripleRoute(
                        raw.cities[*a as usize].id.clone(),
                        raw.cities[*b as usize].id.clone(),
                    ));
                }
            }
        }

        let mut tickets = Vec::with_capacity(raw.tickets.len());
        for t in &raw.tickets {
            let from = lookup(&t.from)?;
            let to = lookup(&t.to)?;
            if from == to {
                return Err(MapError::DegenerateTicket(t.from.clone()));
            }
            tickets.push(Ticket {
                from,
                to,
                points: t.points,
            });
        }

        Ok(Map {
            name: raw.name,
            cities,
            routes,
            tickets,
            double_route_min_players: raw.double_route_min_players,
            trains_per_player: raw.trains_per_player,
        })
    }
}

/// Deserialization is the raw source form followed by full validation, so
/// there is no door into `Map` that skips the structural checks.
impl<'de> Deserialize<'de> for Map {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Map, D::Error> {
        let raw = RawMap::deserialize(deserializer)?;
        Map::try_from(raw).map_err(D::Error::custom)
    }
}

/// Serialization projects back to the source form: string city ids, `"gray"`
/// for gray routes, derived fields (`double_with`) omitted.
impl Serialize for Map {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct OutCity<'a> {
            id: &'a str,
            name: &'a str,
            x: f32,
            y: f32,
        }
        #[derive(Serialize)]
        struct OutRoute<'a> {
            from: &'a str,
            to: &'a str,
            length: u8,
            color: &'static str,
            path: &'a [[f32; 2]],
        }
        #[derive(Serialize)]
        struct OutTicket<'a> {
            from: &'a str,
            to: &'a str,
            points: u8,
        }
        #[derive(Serialize)]
        struct Out<'a> {
            name: &'a str,
            cities: Vec<OutCity<'a>>,
            routes: Vec<OutRoute<'a>>,
            tickets: Vec<OutTicket<'a>>,
            double_route_min_players: u8,
            trains_per_player: u8,
        }

        let key = |id: CityId| self.cities[id as usize].key.as_str();
        Out {
            name: &self.name,
            cities: self
                .cities
                .iter()
                .map(|c| OutCity {
                    id: &c.key,
                    name: &c.name,
                    x: c.x,
                    y: c.y,
                })
                .collect(),
            routes: self
                .routes
                .iter()
                .map(|r| OutRoute {
                    from: key(r.from),
                    to: key(r.to),
                    length: r.length,
                    color: match r.color {
                        None => "gray",
                        Some(Color::Purple) => "purple",
                        Some(Color::Blue) => "blue",
                        Some(Color::Orange) => "orange",
                        Some(Color::White) => "white",
                        Some(Color::Green) => "green",
                        Some(Color::Yellow) => "yellow",
                        Some(Color::Black) => "black",
                        Some(Color::Red) => "red",
                    },
                    path: &r.path,
                })
                .collect(),
            tickets: self
                .tickets
                .iter()
                .map(|t| OutTicket {
                    from: key(t.from),
                    to: key(t.to),
                    points: t.points,
                })
                .collect(),
            double_route_min_players: self.double_route_min_players,
            trains_per_player: self.trains_per_player,
        }
        .serialize(serializer)
    }
}

impl Map {
    pub fn from_json(s: &str) -> Result<Map, MapError> {
        let raw: RawMap = serde_json::from_str(s).map_err(MapError::Json)?;
        Map::try_from(raw)
    }

    pub fn city_index(&self, key: &str) -> Option<CityId> {
        self.cities
            .iter()
            .position(|c| c.key == key)
            .map(|i| i as CityId)
    }
}
