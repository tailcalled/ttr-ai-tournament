//! Actions and legal-move enumeration. Bots pick from `legal_actions`; they
//! never construct actions from scratch.

use serde::{Deserialize, Serialize};

use crate::map::{Color, Map, RouteId};
use crate::ruleset::{LocoDrawRule, Ruleset};
use crate::state::{Card, GameState, LOCO, TurnPhase};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    /// Canonical payment: `color` is the non-loco color paid; `None` iff the
    /// payment is all locomotives (`locos == length`).
    ClaimRoute {
        route: RouteId,
        color: Option<Color>,
        locos: u8,
    },
    DrawFaceUp(u8),
    DrawBlind,
    DrawTickets,
    /// Bitmask over the drawn tickets.
    KeepTickets(u8),
    /// Legal only when nothing else is; prevents deadlock.
    Pass,
}

impl GameState {
    pub fn legal_actions(&self, map: &Map, ruleset: &Ruleset) -> Vec<Action> {
        let mut out = Vec::new();
        match &self.phase {
            TurnPhase::GameOver => {}
            TurnPhase::ChoosingTickets { drawn, min_keep } => {
                for mask in 1u8..(1 << drawn.len()) {
                    if mask.count_ones() >= *min_keep as u32 {
                        out.push(Action::KeepTickets(mask));
                    }
                }
            }
            TurnPhase::Main => {
                self.enumerate_claims(map, &mut out);
                for i in 0..self.faceup.len() {
                    out.push(Action::DrawFaceUp(i as u8));
                }
                if self.can_draw_blind() {
                    out.push(Action::DrawBlind);
                }
                if !self.ticket_deck.is_empty() {
                    out.push(Action::DrawTickets);
                }
                if out.is_empty() {
                    out.push(Action::Pass);
                }
            }
            TurnPhase::DrawingSecond {
                first_was_faceup_loco,
            } => {
                for (i, card) in self.faceup.iter().enumerate() {
                    if second_faceup_allowed(ruleset, *first_was_faceup_loco, *card) {
                        out.push(Action::DrawFaceUp(i as u8));
                    }
                }
                if self.can_draw_blind() {
                    out.push(Action::DrawBlind);
                }
                if out.is_empty() {
                    out.push(Action::Pass);
                }
            }
        }
        out
    }

    pub(crate) fn enumerate_claims(&self, map: &Map, out: &mut Vec<Action>) {
        let seat = self.current;
        let hand = &self.players[seat as usize].hand;
        let trains = self.players[seat as usize].trains;
        for (i, route) in map.routes.iter().enumerate() {
            let id = i as RouteId;
            if !self.route_available(map, id, seat) || trains < route.length {
                continue;
            }
            let max_locos = hand[LOCO].min(route.length);
            for locos in 0..=max_locos {
                let need = route.length - locos;
                if need == 0 {
                    out.push(Action::ClaimRoute {
                        route: id,
                        color: None,
                        locos,
                    });
                } else {
                    match route.color {
                        Some(c) => {
                            if hand[c.index()] >= need {
                                out.push(Action::ClaimRoute {
                                    route: id,
                                    color: Some(c),
                                    locos,
                                });
                            }
                        }
                        None => {
                            for c in Color::ALL {
                                if hand[c.index()] >= need {
                                    out.push(Action::ClaimRoute {
                                        route: id,
                                        color: Some(c),
                                        locos,
                                    });
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    /// Unclaimed, and not closed by the double-route rules for this seat.
    pub(crate) fn route_available(&self, map: &Map, route: RouteId, seat: u8) -> bool {
        if self.route_owner[route as usize].is_some() {
            return false;
        }
        if let Some(twin) = map.routes[route as usize].double_with {
            match self.route_owner[twin as usize] {
                // One player may never hold both halves of a double route.
                Some(owner) if owner == seat => return false,
                // Below the threshold player count, a claimed half closes the pair.
                Some(_) if self.num_players() < map.double_route_min_players => return false,
                _ => {}
            }
        }
        true
    }
}

pub(crate) fn second_faceup_allowed(
    ruleset: &Ruleset,
    first_was_faceup_loco: bool,
    card: Card,
) -> bool {
    match ruleset.loco_draw {
        LocoDrawRule::Official => !card.is_loco(),
        LocoDrawRule::Unrestricted => true,
        LocoDrawRule::SecondMustBeBlind => !first_was_faceup_loco,
    }
}
