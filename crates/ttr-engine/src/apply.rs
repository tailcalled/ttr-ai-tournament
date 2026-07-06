//! `GameState::apply`: validate an action, mutate state, return events.

use serde::{Deserialize, Serialize};
use std::fmt;

use crate::actions::{Action, second_faceup_allowed};
use crate::map::{Color, Map, RouteId};
use crate::ruleset::{LocoDrawRule, Ruleset};
use crate::score;
use crate::state::{Card, FACEUP_SIZE, GameState, LOCO, ROUTE_POINTS, TurnPhase};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Event {
    /// `faceup: false` means a blind draw; `redact_for` hides the card from
    /// other seats in that case. The engine itself always fills in the card.
    CardDrawn {
        player: u8,
        card: Option<Card>,
        faceup: bool,
    },
    FaceUpReplaced {
        index: u8,
        card: Card,
    },
    /// Three locos showing: the whole row was discarded.
    FaceUpFlushed,
    DeckReshuffled,
    RouteClaimed {
        player: u8,
        route: RouteId,
        color: Option<Color>,
        locos: u8,
    },
    TicketsDrawn {
        player: u8,
        count: u8,
    },
    TicketsKept {
        player: u8,
        kept: u8,
        returned: u8,
    },
    Passed {
        player: u8,
    },
    FinalRoundTriggered {
        player: u8,
    },
    GameEnded {
        scores: Vec<i32>,
    },
}

impl Event {
    /// The event as seat `seat` is allowed to see it.
    pub fn redact_for(&self, seat: u8) -> Event {
        match self {
            Event::CardDrawn {
                player,
                faceup: false,
                ..
            } if *player != seat => Event::CardDrawn {
                player: *player,
                card: None,
                faceup: false,
            },
            other => other.clone(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IllegalAction {
    GameIsOver,
    WrongPhase,
    RouteUnavailable,
    NotEnoughTrains,
    BadPayment,
    BadFaceUpIndex,
    FaceUpLocoNotAllowed,
    NothingToDraw,
    NoTicketsLeft,
    BadTicketMask,
    PassNotAllowed,
}

impl fmt::Display for IllegalAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let msg = match self {
            IllegalAction::GameIsOver => "the game is over",
            IllegalAction::WrongPhase => "action does not fit the current phase",
            IllegalAction::RouteUnavailable => "route is claimed or closed",
            IllegalAction::NotEnoughTrains => "not enough trains",
            IllegalAction::BadPayment => "hand cannot make that payment",
            IllegalAction::BadFaceUpIndex => "no face-up card at that index",
            IllegalAction::FaceUpLocoNotAllowed => "face-up locomotive not allowed here",
            IllegalAction::NothingToDraw => "no cards left to draw",
            IllegalAction::NoTicketsLeft => "ticket deck is empty",
            IllegalAction::BadTicketMask => "invalid ticket selection",
            IllegalAction::PassNotAllowed => "passing is only legal when nothing else is",
        };
        f.write_str(msg)
    }
}

impl std::error::Error for IllegalAction {}

impl GameState {
    pub fn apply(
        &mut self,
        map: &Map,
        ruleset: &Ruleset,
        action: Action,
    ) -> Result<Vec<Event>, IllegalAction> {
        if self.phase == TurnPhase::GameOver {
            return Err(IllegalAction::GameIsOver);
        }
        let mut events = Vec::new();
        match action {
            Action::KeepTickets(mask) => self.keep_tickets(map, mask, &mut events)?,
            Action::DrawTickets => self.draw_tickets(&mut events)?,
            Action::DrawFaceUp(i) => self.draw_faceup(map, ruleset, i, &mut events)?,
            Action::DrawBlind => self.draw_blind(map, &mut events)?,
            Action::ClaimRoute {
                route,
                color,
                locos,
            } => self.claim_route(map, route, color, locos, &mut events)?,
            Action::Pass => self.pass(map, ruleset, &mut events)?,
        }
        Ok(events)
    }

    fn keep_tickets(
        &mut self,
        map: &Map,
        mask: u8,
        events: &mut Vec<Event>,
    ) -> Result<(), IllegalAction> {
        let TurnPhase::ChoosingTickets { drawn, min_keep } = &self.phase else {
            return Err(IllegalAction::WrongPhase);
        };
        let n = drawn.len() as u32;
        if u32::from(mask) >= (1 << n) || mask.count_ones() < *min_keep as u32 {
            return Err(IllegalAction::BadTicketMask);
        }
        let drawn = drawn.clone();
        self.consecutive_passes = 0;
        let mut kept = 0u8;
        for (i, &t) in drawn.iter().enumerate() {
            if mask & (1 << i) != 0 {
                self.players[self.current as usize].tickets.push(t);
                kept += 1;
            } else {
                self.ticket_deck.push_back(t);
            }
        }
        events.push(Event::TicketsKept {
            player: self.current,
            kept,
            returned: drawn.len() as u8 - kept,
        });
        if self.in_setup {
            self.advance_setup();
        } else {
            self.end_turn(map, events);
        }
        Ok(())
    }

    fn draw_tickets(&mut self, events: &mut Vec<Event>) -> Result<(), IllegalAction> {
        if self.phase != TurnPhase::Main {
            return Err(IllegalAction::WrongPhase);
        }
        if self.ticket_deck.is_empty() {
            return Err(IllegalAction::NoTicketsLeft);
        }
        self.consecutive_passes = 0;
        let drawn: Vec<_> = (0..3).filter_map(|_| self.ticket_deck.pop_front()).collect();
        events.push(Event::TicketsDrawn {
            player: self.current,
            count: drawn.len() as u8,
        });
        self.phase = TurnPhase::ChoosingTickets { drawn, min_keep: 1 };
        Ok(())
    }

    fn draw_faceup(
        &mut self,
        map: &Map,
        ruleset: &Ruleset,
        index: u8,
        events: &mut Vec<Event>,
    ) -> Result<(), IllegalAction> {
        let card = *self
            .faceup
            .get(index as usize)
            .ok_or(IllegalAction::BadFaceUpIndex)?;
        match self.phase {
            TurnPhase::Main => {}
            TurnPhase::DrawingSecond {
                first_was_faceup_loco,
            } => {
                if !second_faceup_allowed(ruleset, first_was_faceup_loco, card) {
                    return Err(IllegalAction::FaceUpLocoNotAllowed);
                }
            }
            _ => return Err(IllegalAction::WrongPhase),
        }
        self.consecutive_passes = 0;
        self.faceup.remove(index as usize);
        self.players[self.current as usize].hand[card.index()] += 1;
        events.push(Event::CardDrawn {
            player: self.current,
            card: Some(card),
            faceup: true,
        });
        self.refill_faceup(events);
        match self.phase {
            TurnPhase::Main => {
                if card.is_loco() && ruleset.loco_draw == LocoDrawRule::Official {
                    // A face-up loco is the entire draw.
                    self.end_turn(map, events);
                } else {
                    self.phase = TurnPhase::DrawingSecond {
                        first_was_faceup_loco: card.is_loco(),
                    };
                }
            }
            TurnPhase::DrawingSecond { .. } => self.end_turn(map, events),
            _ => unreachable!(),
        }
        Ok(())
    }

    fn draw_blind(&mut self, map: &Map, events: &mut Vec<Event>) -> Result<(), IllegalAction> {
        if !matches!(
            self.phase,
            TurnPhase::Main | TurnPhase::DrawingSecond { .. }
        ) {
            return Err(IllegalAction::WrongPhase);
        }
        if !self.can_draw_blind() {
            return Err(IllegalAction::NothingToDraw);
        }
        self.consecutive_passes = 0;
        let card = self.draw_from_deck(events).expect("checked non-empty");
        self.players[self.current as usize].hand[card.index()] += 1;
        events.push(Event::CardDrawn {
            player: self.current,
            card: Some(card),
            faceup: false,
        });
        match self.phase {
            TurnPhase::Main => {
                // Blind-drawn locos are never restricted.
                self.phase = TurnPhase::DrawingSecond {
                    first_was_faceup_loco: false,
                };
            }
            TurnPhase::DrawingSecond { .. } => self.end_turn(map, events),
            _ => unreachable!(),
        }
        Ok(())
    }

    fn claim_route(
        &mut self,
        map: &Map,
        route: RouteId,
        color: Option<Color>,
        locos: u8,
        events: &mut Vec<Event>,
    ) -> Result<(), IllegalAction> {
        if self.phase != TurnPhase::Main {
            return Err(IllegalAction::WrongPhase);
        }
        let Some(r) = map.routes.get(route as usize) else {
            return Err(IllegalAction::RouteUnavailable);
        };
        if !self.route_available(map, route, self.current) {
            return Err(IllegalAction::RouteUnavailable);
        }
        let seat = self.current as usize;
        if self.players[seat].trains < r.length {
            return Err(IllegalAction::NotEnoughTrains);
        }
        // Canonical payment: locos plus (length - locos) cards of one color,
        // which must match the route color unless the route is gray, and must
        // be None iff no colored cards are paid.
        if locos > r.length || self.players[seat].hand[LOCO] < locos {
            return Err(IllegalAction::BadPayment);
        }
        let need = r.length - locos;
        match (need, color) {
            (0, None) => {}
            (0, Some(_)) | (_, None) => return Err(IllegalAction::BadPayment),
            (_, Some(c)) => {
                if r.color.is_some_and(|rc| rc != c) || self.players[seat].hand[c.index()] < need
                {
                    return Err(IllegalAction::BadPayment);
                }
            }
        }
        self.consecutive_passes = 0;
        self.players[seat].hand[LOCO] -= locos;
        self.discard[LOCO] += locos;
        if let Some(c) = color {
            self.players[seat].hand[c.index()] -= need;
            self.discard[c.index()] += need;
        }
        self.players[seat].trains -= r.length;
        self.players[seat].route_points += ROUTE_POINTS[r.length as usize];
        self.route_owner[route as usize] = Some(self.current);
        events.push(Event::RouteClaimed {
            player: self.current,
            route,
            color,
            locos,
        });
        // The payment may have restocked an exhausted supply: refill the row.
        self.refill_faceup(events);
        self.end_turn(map, events);
        Ok(())
    }

    fn pass(
        &mut self,
        map: &Map,
        ruleset: &Ruleset,
        events: &mut Vec<Event>,
    ) -> Result<(), IllegalAction> {
        let legal = self.legal_actions(map, ruleset);
        if legal != [Action::Pass] {
            return Err(IllegalAction::PassNotAllowed);
        }
        events.push(Event::Passed {
            player: self.current,
        });
        // Only a whole passed turn counts toward deadlock detection; a Pass
        // from DrawingSecond follows a real draw.
        if self.phase == TurnPhase::Main {
            self.consecutive_passes += 1;
            if self.consecutive_passes >= self.num_players() {
                self.finish(map, events);
                return Ok(());
            }
        }
        self.end_turn(map, events);
        Ok(())
    }

    /// Deal the next player's initial tickets, or start turn 1.
    fn advance_setup(&mut self) {
        if self.current + 1 < self.num_players() {
            self.current += 1;
            let drawn: Vec<_> = (0..3).filter_map(|_| self.ticket_deck.pop_front()).collect();
            self.phase = TurnPhase::ChoosingTickets {
                drawn,
                min_keep: 2,
            };
        } else {
            self.in_setup = false;
            self.current = 0;
            self.phase = TurnPhase::Main;
        }
    }

    fn end_turn(&mut self, map: &Map, events: &mut Vec<Event>) {
        if let Some(remaining) = &mut self.turns_remaining {
            *remaining -= 1;
            if *remaining == 0 {
                self.finish(map, events);
                return;
            }
        } else if self.players[self.current as usize].trains <= 2 {
            // Everyone, including this player, gets one more turn.
            self.turns_remaining = Some(self.num_players());
            events.push(Event::FinalRoundTriggered {
                player: self.current,
            });
        }
        self.current = (self.current + 1) % self.num_players();
        self.phase = TurnPhase::Main;
    }

    fn finish(&mut self, map: &Map, events: &mut Vec<Event>) {
        let scores = score::final_scores(map, self);
        events.push(Event::GameEnded {
            scores: scores.iter().map(|s| s.total).collect(),
        });
        self.final_scores = Some(scores);
        self.phase = TurnPhase::GameOver;
    }

    /// Top of the deck, reshuffling the discard in when the deck is empty.
    pub(crate) fn draw_from_deck(&mut self, events: &mut Vec<Event>) -> Option<Card> {
        if self.deck.is_empty() && self.discard_total() > 0 {
            for (i, n) in std::mem::take(&mut self.discard).into_iter().enumerate() {
                for _ in 0..n {
                    self.deck.push(Card::from_index(i));
                }
            }
            self.rng.shuffle(&mut self.deck);
            events.push(Event::DeckReshuffled);
        }
        self.deck.pop()
    }

    /// Refill the face-up row to 5 and apply the three-loco flush rule. The
    /// flush is skipped when deck + discard hold fewer than 3 non-loco cards
    /// (the standard resolution of the endless-reflush corner), and bounded
    /// as a safety valve against pathological reshuffle streaks.
    pub(crate) fn refill_faceup(&mut self, events: &mut Vec<Event>) {
        for _ in 0..100 {
            while self.faceup.len() < FACEUP_SIZE {
                match self.draw_from_deck(events) {
                    Some(card) => {
                        events.push(Event::FaceUpReplaced {
                            index: self.faceup.len() as u8,
                            card,
                        });
                        self.faceup.push(card);
                    }
                    None => break,
                }
            }
            let locos = self.faceup.iter().filter(|c| c.is_loco()).count();
            let nonloco_pool = self.deck.iter().filter(|c| !c.is_loco()).count()
                + self
                    .discard
                    .iter()
                    .take(LOCO)
                    .map(|&n| n as usize)
                    .sum::<usize>();
            if locos >= 3 && nonloco_pool >= 3 {
                for card in self.faceup.drain(..) {
                    self.discard[card.index()] += 1;
                }
                events.push(Event::FaceUpFlushed);
            } else {
                return;
            }
        }
    }
}
