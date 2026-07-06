//! Full game state and the turn phase machine. The engine holds the truth;
//! bots and clients only ever see a [`crate::view::PlayerView`].

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

use crate::map::{Color, Map, TicketId};
use crate::rng::GameRng;
use crate::score::FinalScore;

pub const NUM_COLORS: usize = 8;
/// Index of the locomotive in a [`Hand`].
pub const LOCO: usize = 8;
pub const CARDS_PER_COLOR: u8 = 12;
pub const NUM_LOCOS: u8 = 14;
pub const FACEUP_SIZE: usize = 5;
/// Points for claiming a route, indexed by length.
pub const ROUTE_POINTS: [i32; 7] = [0, 1, 2, 4, 7, 10, 15];
pub const LONGEST_ROUTE_BONUS: i32 = 10;

/// Card counts: 8 colors + locomotive.
pub type Hand = [u8; 9];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Card {
    Color(Color),
    Loco,
}

impl Card {
    pub fn index(self) -> usize {
        match self {
            Card::Color(c) => c.index(),
            Card::Loco => LOCO,
        }
    }

    pub fn from_index(i: usize) -> Card {
        if i == LOCO {
            Card::Loco
        } else {
            Card::Color(Color::ALL[i])
        }
    }

    pub fn is_loco(self) -> bool {
        self == Card::Loco
    }
}

/// The full card multiset of the game (official deck).
pub fn full_deck_counts() -> Hand {
    let mut h = [CARDS_PER_COLOR; 9];
    h[LOCO] = NUM_LOCOS;
    h
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TurnPhase {
    /// Claim a route, draw a first card, or draw tickets.
    Main,
    /// One card drawn; drawing the second. The loco rule lives here.
    DrawingSecond { first_was_faceup_loco: bool },
    /// Choosing which of the drawn tickets to keep.
    ChoosingTickets { drawn: Vec<TicketId>, min_keep: u8 },
    GameOver,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlayerState {
    pub hand: Hand,
    pub tickets: Vec<TicketId>,
    pub trains: u8,
    /// Points from claimed routes, accumulated during play (public info).
    pub route_points: i32,
}

#[derive(Clone, Debug)]
pub struct GameState {
    pub players: Vec<PlayerState>,
    /// Hidden draw pile; `pop()` is the top.
    pub deck: Vec<Card>,
    /// Discard composition is public information (cards only reach it via
    /// route payments and row flushes, both visible), so counts suffice.
    pub discard: Hand,
    pub faceup: Vec<Card>,
    /// Front is the top; returned tickets go to the back.
    pub ticket_deck: VecDeque<TicketId>,
    pub route_owner: Vec<Option<u8>>,
    pub current: u8,
    pub phase: TurnPhase,
    /// True during the initial keep-2-of-3 ticket round, before turn 1.
    pub in_setup: bool,
    /// `Some(n)` once the final round has triggered: n turns remain.
    pub turns_remaining: Option<u8>,
    /// Full-round-of-passes detector; the engine ends otherwise-deadlocked
    /// games (all decks exhausted, nothing affordable) after every player
    /// passes consecutively.
    pub consecutive_passes: u8,
    pub final_scores: Option<Vec<FinalScore>>,
    pub rng: GameRng,
}

impl PartialEq for GameState {
    /// Everything except the RNG (whose internal state has no independent
    /// meaning; the deck order it produced is compared).
    fn eq(&self, other: &Self) -> bool {
        self.players == other.players
            && self.deck == other.deck
            && self.discard == other.discard
            && self.faceup == other.faceup
            && self.ticket_deck == other.ticket_deck
            && self.route_owner == other.route_owner
            && self.current == other.current
            && self.phase == other.phase
            && self.in_setup == other.in_setup
            && self.turns_remaining == other.turns_remaining
            && self.consecutive_passes == other.consecutive_passes
            && self.final_scores == other.final_scores
    }
}

impl GameState {
    pub fn new(map: &Map, num_players: u8, seed: u64) -> GameState {
        assert!(
            (2..=5).contains(&num_players),
            "player count must be 2..=5, got {num_players}"
        );
        assert!(
            map.tickets.len() >= 3 * num_players as usize,
            "map has too few tickets for {num_players} players"
        );

        let mut rng = GameRng::seed_from_u64(seed);

        let mut deck = Vec::with_capacity(110);
        for (i, &n) in full_deck_counts().iter().enumerate() {
            for _ in 0..n {
                deck.push(Card::from_index(i));
            }
        }
        rng.shuffle(&mut deck);

        let mut players = Vec::with_capacity(num_players as usize);
        for _ in 0..num_players {
            let mut hand = [0u8; 9];
            for _ in 0..4 {
                hand[deck.pop().expect("deck cannot run out here").index()] += 1;
            }
            players.push(PlayerState {
                hand,
                tickets: Vec::new(),
                trains: map.trains_per_player,
                route_points: 0,
            });
        }

        let mut tickets: Vec<TicketId> = (0..map.tickets.len() as TicketId).collect();
        rng.shuffle(&mut tickets);
        let mut ticket_deck: VecDeque<TicketId> = tickets.into();
        let drawn: Vec<TicketId> = (0..3).filter_map(|_| ticket_deck.pop_front()).collect();

        let mut state = GameState {
            players,
            deck,
            discard: [0; 9],
            faceup: Vec::with_capacity(FACEUP_SIZE),
            ticket_deck,
            route_owner: vec![None; map.routes.len()],
            current: 0,
            phase: TurnPhase::ChoosingTickets {
                drawn,
                min_keep: 2,
            },
            in_setup: true,
            turns_remaining: None,
            consecutive_passes: 0,
            final_scores: None,
            rng,
        };
        state.refill_faceup(&mut Vec::new());
        state
    }

    pub fn num_players(&self) -> u8 {
        self.players.len() as u8
    }

    pub fn is_over(&self) -> bool {
        self.phase == TurnPhase::GameOver
    }

    pub fn discard_total(&self) -> u32 {
        self.discard.iter().map(|&n| n as u32).sum()
    }

    /// Can the current player draw a blind card (deck, or discard to reshuffle)?
    pub fn can_draw_blind(&self) -> bool {
        !self.deck.is_empty() || self.discard_total() > 0
    }

    /// Consistency check for tests and fuzzing: card and ticket conservation,
    /// train accounting, face-up row shape.
    pub fn check_invariants(&self, map: &Map) -> Result<(), String> {
        let full = full_deck_counts();
        let mut seen = [0u32; 9];
        for c in &self.deck {
            seen[c.index()] += 1;
        }
        for c in &self.faceup {
            seen[c.index()] += 1;
        }
        for (i, &n) in self.discard.iter().enumerate() {
            seen[i] += n as u32;
        }
        for p in &self.players {
            for (i, &n) in p.hand.iter().enumerate() {
                seen[i] += n as u32;
            }
        }
        for i in 0..9 {
            if seen[i] != full[i] as u32 {
                return Err(format!(
                    "card conservation violated at index {i}: {} != {}",
                    seen[i], full[i]
                ));
            }
        }

        let mut ticket_seen = vec![0u8; map.tickets.len()];
        for &t in &self.ticket_deck {
            ticket_seen[t as usize] += 1;
        }
        for p in &self.players {
            for &t in &p.tickets {
                ticket_seen[t as usize] += 1;
            }
        }
        if let TurnPhase::ChoosingTickets { drawn, .. } = &self.phase {
            for &t in drawn {
                ticket_seen[t as usize] += 1;
            }
        }
        if ticket_seen.iter().any(|&n| n != 1) {
            return Err("ticket conservation violated".to_string());
        }

        for (seat, p) in self.players.iter().enumerate() {
            let placed: u32 = self
                .route_owner
                .iter()
                .zip(&map.routes)
                .filter(|(o, _)| **o == Some(seat as u8))
                .map(|(_, r)| r.length as u32)
                .sum();
            if placed + p.trains as u32 != map.trains_per_player as u32 {
                return Err(format!("train accounting violated for seat {seat}"));
            }
        }

        if self.faceup.len() > FACEUP_SIZE {
            return Err("face-up row overfull".to_string());
        }
        if self.faceup.len() < FACEUP_SIZE && (!self.deck.is_empty() || self.discard_total() > 0) {
            return Err("face-up row underfull while cards remain".to_string());
        }

        if self.current >= self.num_players() {
            return Err("current player out of range".to_string());
        }
        Ok(())
    }
}
