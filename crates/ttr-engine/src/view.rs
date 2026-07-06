//! What a player (bot or human) is allowed to see, and determinization for
//! simulation bots.

use serde::{Deserialize, Serialize};

use crate::map::{Map, RouteId, TicketId};
use crate::rng::GameRng;
use crate::state::{Card, GameState, Hand, PlayerState, TurnPhase, full_deck_counts};

/// Public, per-seat information.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicPlayer {
    pub trains: u8,
    pub hand_size: u8,
    pub ticket_count: u8,
    pub route_points: i32,
}

/// `TurnPhase` with hidden information removed: drawn tickets are only
/// visible to the seat choosing them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ViewPhase {
    Main,
    DrawingSecond { first_was_faceup_loco: bool },
    ChoosingTickets {
        drawn: Option<Vec<TicketId>>,
        drawn_count: u8,
        min_keep: u8,
    },
    GameOver,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayerView {
    pub seat: u8,
    pub num_players: u8,
    pub hand: Hand,
    pub tickets: Vec<TicketId>,
    pub faceup: Vec<Card>,
    pub deck_count: u8,
    /// Full composition: the discard is public information.
    pub discard: Hand,
    pub ticket_deck_count: u8,
    pub players: Vec<PublicPlayer>,
    pub route_owner: Vec<Option<u8>>,
    pub current: u8,
    pub phase: ViewPhase,
    pub in_setup: bool,
    pub turns_remaining: Option<u8>,
    pub consecutive_passes: u8,
}

impl GameState {
    pub fn view(&self, seat: u8) -> PlayerView {
        let phase = match &self.phase {
            TurnPhase::Main => ViewPhase::Main,
            TurnPhase::DrawingSecond {
                first_was_faceup_loco,
            } => ViewPhase::DrawingSecond {
                first_was_faceup_loco: *first_was_faceup_loco,
            },
            TurnPhase::ChoosingTickets { drawn, min_keep } => ViewPhase::ChoosingTickets {
                drawn: (self.current == seat).then(|| drawn.clone()),
                drawn_count: drawn.len() as u8,
                min_keep: *min_keep,
            },
            TurnPhase::GameOver => ViewPhase::GameOver,
        };
        PlayerView {
            seat,
            num_players: self.num_players(),
            hand: self.players[seat as usize].hand,
            tickets: self.players[seat as usize].tickets.clone(),
            faceup: self.faceup.clone(),
            deck_count: self.deck.len() as u8,
            discard: self.discard,
            ticket_deck_count: self.ticket_deck.len() as u8,
            players: self
                .players
                .iter()
                .map(|p| PublicPlayer {
                    trains: p.trains,
                    hand_size: p.hand.iter().copied().sum(),
                    ticket_count: p.tickets.len() as u8,
                    route_points: p.route_points,
                })
                .collect(),
            route_owner: self.route_owner.clone(),
            current: self.current,
            phase,
            in_setup: self.in_setup,
            turns_remaining: self.turns_remaining,
            consecutive_passes: self.consecutive_passes,
        }
    }
}

impl PlayerView {
    /// Whether `route` is open for this seat to claim, ignoring cards and
    /// trains: unclaimed, and not closed by the double-route rules. Mirrors
    /// the engine-side `GameState::route_available`; bots use it to plan
    /// toward routes they cannot afford yet.
    pub fn route_claimable(&self, map: &Map, route: RouteId) -> bool {
        if self.route_owner[route as usize].is_some() {
            return false;
        }
        if let Some(twin) = map.routes[route as usize].double_with {
            match self.route_owner[twin as usize] {
                Some(owner) if owner == self.seat => return false,
                Some(_) if self.num_players < map.double_route_min_players => return false,
                _ => {}
            }
        }
        true
    }

    /// Sample a full `GameState` consistent with this view: pool the unseen
    /// cards and tickets, shuffle, and deal opponents hands and tickets of
    /// the known sizes. Intended for the viewing seat's own decision point.
    ///
    /// Known fidelity loss (accepted): tickets a player previously returned
    /// sit at the bottom of the real ticket deck, but are sampled uniformly
    /// here.
    pub fn determinize(&self, map: &Map, seed: u64) -> GameState {
        let mut rng = GameRng::seed_from_u64(seed);

        // Unseen cards: everything minus my hand, the face-up row, and the
        // (public) discard. What remains is exactly the deck plus opponents'
        // hands.
        let mut unseen_counts = full_deck_counts();
        for (i, n) in unseen_counts.iter_mut().enumerate() {
            *n -= self.hand[i] + self.discard[i];
        }
        for c in &self.faceup {
            unseen_counts[c.index()] -= 1;
        }
        let mut pool = Vec::new();
        for (i, &n) in unseen_counts.iter().enumerate() {
            for _ in 0..n {
                pool.push(Card::from_index(i));
            }
        }
        rng.shuffle(&mut pool);

        let mut players = Vec::with_capacity(self.num_players as usize);
        for (seat, pp) in self.players.iter().enumerate() {
            let hand = if seat as u8 == self.seat {
                self.hand
            } else {
                let mut h: Hand = [0; 9];
                for _ in 0..pp.hand_size {
                    h[pool.pop().expect("view accounting is consistent").index()] += 1;
                }
                h
            };
            players.push(PlayerState {
                hand,
                tickets: Vec::new(), // filled below
                trains: pp.trains,
                route_points: pp.route_points,
            });
        }
        assert_eq!(
            pool.len(),
            self.deck_count as usize,
            "card accounting mismatch in determinize"
        );
        let deck = pool;

        // Unseen tickets: everything except mine and (if I am choosing) the
        // ones in front of me. Opponents' kept tickets and the deck are dealt
        // from this pool; if an opponent is mid-choice, their drawn tickets
        // are sampled too.
        let mut ticket_pool: Vec<TicketId> = (0..map.tickets.len() as TicketId)
            .filter(|t| !self.tickets.contains(t))
            .collect();
        let my_drawn = match &self.phase {
            ViewPhase::ChoosingTickets {
                drawn: Some(drawn), ..
            } => {
                ticket_pool.retain(|t| !drawn.contains(t));
                Some(drawn.clone())
            }
            _ => None,
        };
        rng.shuffle(&mut ticket_pool);
        for (seat, pp) in self.players.iter().enumerate() {
            if seat as u8 == self.seat {
                players[seat].tickets = self.tickets.clone();
            } else {
                players[seat].tickets = (0..pp.ticket_count)
                    .map(|_| ticket_pool.pop().expect("view accounting is consistent"))
                    .collect();
            }
        }
        let phase = match &self.phase {
            ViewPhase::Main => TurnPhase::Main,
            ViewPhase::DrawingSecond {
                first_was_faceup_loco,
            } => TurnPhase::DrawingSecond {
                first_was_faceup_loco: *first_was_faceup_loco,
            },
            ViewPhase::ChoosingTickets {
                drawn_count,
                min_keep,
                ..
            } => TurnPhase::ChoosingTickets {
                drawn: match my_drawn {
                    Some(d) => d,
                    None => (0..*drawn_count)
                        .map(|_| ticket_pool.pop().expect("view accounting is consistent"))
                        .collect(),
                },
                min_keep: *min_keep,
            },
            ViewPhase::GameOver => TurnPhase::GameOver,
        };
        assert_eq!(
            ticket_pool.len(),
            self.ticket_deck_count as usize,
            "ticket accounting mismatch in determinize"
        );

        GameState {
            players,
            deck,
            discard: self.discard,
            faceup: self.faceup.clone(),
            ticket_deck: ticket_pool.into(),
            route_owner: self.route_owner.clone(),
            current: self.current,
            phase,
            in_setup: self.in_setup,
            turns_remaining: self.turns_remaining,
            consecutive_passes: self.consecutive_passes,
            final_scores: None,
            rng: GameRng::seed_from_u64(rng.next_u64()),
        }
    }
}
