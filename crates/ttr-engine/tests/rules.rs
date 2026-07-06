//! Unit tests for the phase machine, legality rules, loco-rule variants,
//! double routes, tickets, the final round, and scoring.

mod common;

use common::*;
use ttr_engine::*;

fn official() -> Ruleset {
    Ruleset::default()
}

// ---------------------------------------------------------------- map loading

#[test]
fn map_loads_and_links_doubles() {
    let map = test_map();
    assert_eq!(map.cities.len(), 10);
    assert_eq!(map.routes.len(), 17);
    assert_eq!(map.tickets.len(), 16);
    assert_eq!(map.double_route_min_players, 3);
    assert_eq!(map.trains_per_player, 15);

    let yellow = route_id(&map, "carson", "delta", Some(Color::Yellow));
    let black = route_id(&map, "carson", "delta", Some(Color::Black));
    assert_eq!(map.routes[yellow as usize].double_with, Some(black));
    assert_eq!(map.routes[black as usize].double_with, Some(yellow));
    assert!(
        map.routes
            .iter()
            .enumerate()
            .all(|(i, r)| r.double_with.is_some() == (i as u16 == yellow || i as u16 == black))
    );

    let gray = route_id(&map, "alpha", "bravo", None);
    assert_eq!(map.routes[gray as usize].color, None);
}

#[test]
fn map_rejects_bad_data() {
    let json = |routes: &str| {
        format!(
            r#"{{"name":"x","cities":[{{"id":"a","name":"A","x":0,"y":0}},{{"id":"b","name":"B","x":1,"y":1}}],"routes":[{}],"tickets":[]}}"#,
            routes
        )
    };
    assert!(Map::from_json(&json(r#"{"from":"a","to":"zz","length":1,"color":"gray"}"#)).is_err());
    assert!(Map::from_json(&json(r#"{"from":"a","to":"b","length":7,"color":"gray"}"#)).is_err());
    assert!(Map::from_json(&json(r#"{"from":"a","to":"b","length":1,"color":"puce"}"#)).is_err());
    assert!(Map::from_json(&json(r#"{"from":"a","to":"a","length":1,"color":"gray"}"#)).is_err());
    let triple = r#"{"from":"a","to":"b","length":1,"color":"gray"},
                    {"from":"a","to":"b","length":1,"color":"red"},
                    {"from":"b","to":"a","length":1,"color":"blue"}"#;
    assert!(matches!(
        Map::from_json(&json(triple)),
        Err(MapError::TripleRoute(..))
    ));
}

// ---------------------------------------------------------------------- setup

#[test]
fn setup_deals_tickets_sequentially() {
    let map = test_map();
    let ruleset = official();
    let mut state = GameState::new(&map, 3, 7);

    for seat in 0..3u8 {
        assert!(state.in_setup);
        assert_eq!(state.current, seat);
        let TurnPhase::ChoosingTickets { drawn, min_keep } = &state.phase else {
            panic!("expected ticket choice for seat {seat}");
        };
        assert_eq!(drawn.len(), 3);
        assert_eq!(*min_keep, 2);

        // keep >= 2 of 3: exactly the 4 masks with popcount >= 2
        let legal = state.legal_actions(&map, &ruleset);
        assert_eq!(legal.len(), 4);
        assert!(legal.iter().all(|a| matches!(a, Action::KeepTickets(m) if m.count_ones() >= 2)));

        assert_eq!(
            state.apply(&map, &ruleset, Action::KeepTickets(0b001)),
            Err(IllegalAction::BadTicketMask)
        );
        state.apply(&map, &ruleset, Action::KeepTickets(0b011)).unwrap();
        assert_eq!(state.players[seat as usize].tickets.len(), 2);
    }
    assert!(!state.in_setup);
    assert_eq!(state.current, 0);
    assert_eq!(state.phase, TurnPhase::Main);
    // returned tickets went to the bottom of the deck
    assert_eq!(state.ticket_deck.len(), 16 - 6);
    state.check_invariants(&map).unwrap();

    // each player was dealt 4 cards, 5 face up
    for p in &state.players {
        assert_eq!(p.hand.iter().map(|&n| n as u32).sum::<u32>(), 4);
    }
    assert_eq!(state.faceup.len(), 5);
}

// ------------------------------------------------------------------- payments

fn claims_for(state: &GameState, map: &Map, route: RouteId) -> Vec<Action> {
    state
        .legal_actions(map, &official())
        .into_iter()
        .filter(|a| matches!(a, Action::ClaimRoute { route: r, .. } if *r == route))
        .collect()
}

#[test]
fn payment_enumeration_is_canonical() {
    let map = test_map();
    let mut state = started_game(&map, 2, 1);
    let hand = &mut state.players[0].hand;
    *hand = [0; 9];
    hand[Color::Red.index()] = 2;
    hand[Color::Blue.index()] = 1;
    hand[LOCO_INDEX] = 1;

    // gray, length 2: red-only, red+loco, blue+loco (not blue-only: 1 < 2)
    let gray2 = route_id(&map, "alpha", "hotel", None);
    let claims = claims_for(&state, &map, gray2);
    let want = |color, locos| Action::ClaimRoute {
        route: gray2,
        color,
        locos,
    };
    assert!(claims.contains(&want(Some(Color::Red), 0)));
    assert!(claims.contains(&want(Some(Color::Red), 1)));
    assert!(claims.contains(&want(Some(Color::Blue), 1)));
    assert!(!claims.contains(&want(Some(Color::Blue), 0)));
    assert_eq!(claims.len(), 3);

    // colored, length 2 (red): red-only and red+loco; never blue
    let red2 = route_id(&map, "alpha", "carson", Some(Color::Red));
    let claims = claims_for(&state, &map, red2);
    assert_eq!(claims.len(), 2);
    assert!(claims.iter().all(
        |a| matches!(a, Action::ClaimRoute { color: Some(Color::Red), locos, .. } if *locos <= 1)
    ));

    // gray, length 1, payable all-loco: exactly one canonical color=None entry
    let gray1 = route_id(&map, "alpha", "bravo", None);
    let claims = claims_for(&state, &map, gray1);
    let all_loco: Vec<_> = claims
        .iter()
        .filter(|a| matches!(a, Action::ClaimRoute { locos: 1, .. }))
        .collect();
    assert_eq!(all_loco.len(), 1);
    assert!(matches!(
        all_loco[0],
        Action::ClaimRoute { color: None, .. }
    ));

    // applying a non-canonical all-loco payment (color given) is rejected
    assert_eq!(
        state.apply(
            &map,
            &official(),
            Action::ClaimRoute {
                route: gray1,
                color: Some(Color::Red),
                locos: 1
            }
        ),
        Err(IllegalAction::BadPayment)
    );
}

const LOCO_INDEX: usize = 8;

#[test]
fn claiming_pays_scores_and_places_trains() {
    let map = test_map();
    let mut state = started_game(&map, 2, 2);
    state.players[0].hand = [0; 9];
    state.players[0].hand[Color::Purple.index()] = 3;
    state.players[0].hand[LOCO_INDEX] = 1;

    // carson-foxtrot, purple, length 4 -> 7 points
    let route = route_id(&map, "carson", "foxtrot", Some(Color::Purple));
    let discard_before = state.discard;
    let events = state
        .apply(
            &map,
            &official(),
            Action::ClaimRoute {
                route,
                color: Some(Color::Purple),
                locos: 1,
            },
        )
        .unwrap();

    assert_eq!(state.route_owner[route as usize], Some(0));
    assert_eq!(state.players[0].trains, 15 - 4);
    assert_eq!(state.players[0].route_points, 7);
    assert_eq!(state.players[0].hand, [0; 9]);
    assert_eq!(
        state.discard[Color::Purple.index()],
        discard_before[Color::Purple.index()] + 3
    );
    assert_eq!(state.discard[LOCO_INDEX], discard_before[LOCO_INDEX] + 1);
    assert_eq!(state.current, 1, "claiming ends the turn");
    assert!(events.iter().any(|e| matches!(e, Event::RouteClaimed { player: 0, .. })));

    // seat 1 cannot claim the same route
    state.players[1].hand[Color::Purple.index()] = 4;
    assert_eq!(
        state.apply(
            &map,
            &official(),
            Action::ClaimRoute {
                route,
                color: Some(Color::Purple),
                locos: 0
            }
        ),
        Err(IllegalAction::RouteUnavailable)
    );
}

// -------------------------------------------------------------- double routes

#[test]
fn double_routes_respect_player_count() {
    let map = test_map(); // double_route_min_players = 3
    let yellow = route_id(&map, "carson", "delta", Some(Color::Yellow));
    let black = route_id(&map, "carson", "delta", Some(Color::Black));

    let claim_yellow = |state: &mut GameState| {
        state.players[state.current as usize].hand[Color::Yellow.index()] = 3;
        state
            .apply(
                &map,
                &official(),
                Action::ClaimRoute {
                    route: yellow,
                    color: Some(Color::Yellow),
                    locos: 0,
                },
            )
            .unwrap();
    };

    // 2 players: claiming one half closes the pair for everyone
    let mut state = started_game(&map, 2, 3);
    claim_yellow(&mut state);
    state.players[1].hand[Color::Black.index()] = 3;
    assert_eq!(
        state.apply(
            &map,
            &official(),
            Action::ClaimRoute {
                route: black,
                color: Some(Color::Black),
                locos: 0
            }
        ),
        Err(IllegalAction::RouteUnavailable)
    );

    // 3 players: the twin stays open to others, but never to the owner
    let mut state = started_game(&map, 3, 4);
    claim_yellow(&mut state);
    assert_eq!(state.current, 1);
    state.players[1].hand[Color::Black.index()] = 3;
    state
        .apply(
            &map,
            &official(),
            Action::ClaimRoute {
                route: black,
                color: Some(Color::Black),
                locos: 0,
            },
        )
        .unwrap();
    assert_eq!(state.route_owner[black as usize], Some(1));

    let mut state = started_game(&map, 3, 5);
    claim_yellow(&mut state);
    // fast-forward back to seat 0
    while state.current != 0 {
        state.apply(&map, &official(), Action::DrawBlind).unwrap();
        state.apply(&map, &official(), Action::DrawBlind).unwrap();
    }
    state.players[0].hand[Color::Black.index()] = 3;
    assert_eq!(
        state.apply(
            &map,
            &official(),
            Action::ClaimRoute {
                route: black,
                color: Some(Color::Black),
                locos: 0
            }
        ),
        Err(IllegalAction::RouteUnavailable),
        "one player may not hold both halves"
    );
}

// ------------------------------------------------------------------ loco rules

fn with_row(map: &Map, seed: u64, row: Vec<Card>) -> GameState {
    let mut state = started_game(map, 2, seed);
    // return the current row to the deck and install the fixture
    let old = std::mem::replace(&mut state.faceup, row.clone());
    for c in old {
        state.deck.push(c);
    }
    for c in row {
        let pos = state.deck.iter().position(|&d| d == c).expect("card in deck");
        state.deck.remove(pos);
    }
    state
}

fn faceup_indices(legal: &[Action]) -> Vec<u8> {
    legal
        .iter()
        .filter_map(|a| match a {
            Action::DrawFaceUp(i) => Some(*i),
            _ => None,
        })
        .collect()
}

#[test]
fn official_faceup_loco_is_entire_draw() {
    let map = test_map();
    let ruleset = Ruleset {
        loco_draw: LocoDrawRule::Official,
    };
    let row = vec![
        Card::Loco,
        Card::Color(Color::Red),
        Card::Color(Color::Blue),
        Card::Color(Color::Green),
        Card::Color(Color::White),
    ];

    // any face-up card, including the loco, is legal as the first draw
    let mut state = with_row(&map, 10, row.clone());
    assert_eq!(faceup_indices(&state.legal_actions(&map, &ruleset)), vec![0, 1, 2, 3, 4]);

    // taking the loco ends the turn
    let locos_before = state.players[0].hand[LOCO_INDEX];
    state.apply(&map, &ruleset, Action::DrawFaceUp(0)).unwrap();
    assert_eq!(state.current, 1);
    assert_eq!(state.phase, TurnPhase::Main);
    assert_eq!(state.players[0].hand[LOCO_INDEX], locos_before + 1);

    // taking a color first: face-up locos are excluded from the second draw
    let mut state = with_row(&map, 11, row.clone());
    state.apply(&map, &ruleset, Action::DrawFaceUp(1)).unwrap();
    assert_eq!(
        state.phase,
        TurnPhase::DrawingSecond {
            first_was_faceup_loco: false
        }
    );
    let legal = state.legal_actions(&map, &ruleset);
    let locos_in_row: Vec<u8> = state
        .faceup
        .iter()
        .enumerate()
        .filter(|(_, c)| c.is_loco())
        .map(|(i, _)| i as u8)
        .collect();
    assert!(!locos_in_row.is_empty(), "fixture keeps a loco in the row");
    for i in locos_in_row {
        assert!(!faceup_indices(&legal).contains(&i));
        assert_eq!(
            state.apply(&map, &ruleset, Action::DrawFaceUp(i)),
            Err(IllegalAction::FaceUpLocoNotAllowed)
        );
    }

    // a second non-loco draw ends the turn
    let idx = faceup_indices(&legal)[0];
    state.apply(&map, &ruleset, Action::DrawFaceUp(idx)).unwrap();
    assert_eq!(state.current, 1);
}

#[test]
fn unrestricted_allows_two_faceup_locos() {
    let map = test_map();
    let ruleset = Ruleset {
        loco_draw: LocoDrawRule::Unrestricted,
    };
    let row = vec![
        Card::Loco,
        Card::Loco,
        Card::Color(Color::Red),
        Card::Color(Color::Blue),
        Card::Color(Color::Green),
    ];
    let mut state = with_row(&map, 12, row);
    let locos_before = state.players[0].hand[LOCO_INDEX];
    state.apply(&map, &ruleset, Action::DrawFaceUp(0)).unwrap();
    assert!(matches!(state.phase, TurnPhase::DrawingSecond { .. }));
    // the second loco is still in the row (possibly shifted); take it
    let loco_idx = state
        .faceup
        .iter()
        .position(|c| c.is_loco())
        .expect("second loco still showing") as u8;
    state.apply(&map, &ruleset, Action::DrawFaceUp(loco_idx)).unwrap();
    assert_eq!(state.players[0].hand[LOCO_INDEX], locos_before + 2);
    assert_eq!(state.current, 1);
}

#[test]
fn second_must_be_blind_rule() {
    let map = test_map();
    let ruleset = Ruleset {
        loco_draw: LocoDrawRule::SecondMustBeBlind,
    };
    let row = vec![
        Card::Loco,
        Card::Loco,
        Card::Color(Color::Red),
        Card::Color(Color::Blue),
        Card::Color(Color::Green),
    ];

    // face-up loco first: second draw must be blind
    let mut state = with_row(&map, 13, row.clone());
    state.apply(&map, &ruleset, Action::DrawFaceUp(0)).unwrap();
    assert_eq!(
        state.phase,
        TurnPhase::DrawingSecond {
            first_was_faceup_loco: true
        }
    );
    let legal = state.legal_actions(&map, &ruleset);
    assert_eq!(legal, vec![Action::DrawBlind]);
    assert_eq!(
        state.apply(&map, &ruleset, Action::DrawFaceUp(2)),
        Err(IllegalAction::FaceUpLocoNotAllowed)
    );
    state.apply(&map, &ruleset, Action::DrawBlind).unwrap();
    assert_eq!(state.current, 1);

    // ordinary card first: a face-up loco is legal as the second card
    let mut state = with_row(&map, 14, row);
    let locos_before = state.players[0].hand[LOCO_INDEX];
    state.apply(&map, &ruleset, Action::DrawFaceUp(2)).unwrap();
    let loco_idx = state
        .faceup
        .iter()
        .position(|c| c.is_loco())
        .expect("loco still showing") as u8;
    assert!(faceup_indices(&state.legal_actions(&map, &ruleset)).contains(&loco_idx));
    state.apply(&map, &ruleset, Action::DrawFaceUp(loco_idx)).unwrap();
    assert_eq!(state.players[0].hand[LOCO_INDEX], locos_before + 1);
    assert_eq!(state.current, 1);
}

#[test]
fn blind_locos_are_never_restricted() {
    let map = test_map();
    let ruleset = official();
    let mut state = started_game(&map, 2, 15);
    // force the top two deck cards to be locos
    state.deck.retain(|c| !c.is_loco());
    state.deck.push(Card::Loco);
    state.deck.push(Card::Loco);
    let before = state.players[0].hand[LOCO_INDEX];
    state.apply(&map, &ruleset, Action::DrawBlind).unwrap();
    state.apply(&map, &ruleset, Action::DrawBlind).unwrap();
    assert_eq!(state.players[0].hand[LOCO_INDEX], before + 2);
    assert_eq!(state.current, 1);
}

// ------------------------------------------------------------------ row flush

#[test]
fn three_locos_flush_the_row() {
    let map = test_map();
    let ruleset = official();
    let mut state = with_row(
        &map,
        16,
        vec![
            Card::Loco,
            Card::Loco,
            Card::Loco,
            Card::Color(Color::Red),
            Card::Color(Color::Blue),
        ],
    );
    // NB: such a row can exist transiently in tests; in real play the refill
    // would already have flushed it. Make the deck all red so the post-draw
    // refill is deterministic.
    state.discard = [0; 9];
    state.deck = vec![Card::Color(Color::Red); 20];

    let events = state.apply(&map, &ruleset, Action::DrawFaceUp(3)).unwrap();
    assert!(events.contains(&Event::FaceUpFlushed));
    assert!(state.faceup.iter().all(|c| *c == Card::Color(Color::Red)));
    assert_eq!(state.discard[LOCO_INDEX], 3);
}

#[test]
fn flush_skipped_when_replacement_impossible() {
    let map = test_map();
    let ruleset = official();
    let mut state = with_row(
        &map,
        17,
        vec![
            Card::Loco,
            Card::Loco,
            Card::Loco,
            Card::Color(Color::Red),
            Card::Color(Color::Blue),
        ],
    );
    // deck: a single non-loco card; discard: empty -> after drawing, the row
    // holds 3 locos but fewer than 3 non-locos exist to rebuild it: no flush.
    state.discard = [0; 9];
    state.deck = vec![Card::Color(Color::Green)];

    let events = state.apply(&map, &ruleset, Action::DrawFaceUp(3)).unwrap();
    assert!(!events.contains(&Event::FaceUpFlushed));
    assert_eq!(
        state.faceup.iter().filter(|c| c.is_loco()).count(),
        3,
        "locos stay when a flush could never complete"
    );
}

// -------------------------------------------------------------------- tickets

#[test]
fn ticket_draw_keep_and_return_to_bottom() {
    let map = test_map();
    let ruleset = official();
    let mut state = started_game(&map, 2, 20);

    let deck_before: Vec<_> = state.ticket_deck.iter().copied().collect();
    state.apply(&map, &ruleset, Action::DrawTickets).unwrap();
    let TurnPhase::ChoosingTickets { drawn, min_keep } = state.phase.clone() else {
        panic!("expected ticket choice");
    };
    assert_eq!(drawn.len(), 3);
    assert_eq!(min_keep, 1);
    assert_eq!(drawn, deck_before[..3].to_vec());

    assert_eq!(
        state.apply(&map, &ruleset, Action::KeepTickets(0)),
        Err(IllegalAction::BadTicketMask)
    );
    assert_eq!(
        state.apply(&map, &ruleset, Action::KeepTickets(0b1000)),
        Err(IllegalAction::BadTicketMask)
    );
    let tickets_before = state.players[0].tickets.len();
    state.apply(&map, &ruleset, Action::KeepTickets(0b010)).unwrap();
    assert_eq!(state.players[0].tickets.len(), tickets_before + 1);
    assert_eq!(*state.players[0].tickets.last().unwrap(), drawn[1]);
    // the two returned tickets sit at the bottom, in order
    let deck: Vec<_> = state.ticket_deck.iter().copied().collect();
    assert_eq!(deck[deck.len() - 2..], [drawn[0], drawn[2]]);
    assert_eq!(state.current, 1, "ticket turn is over");
}

#[test]
fn ticket_deck_depletion() {
    let map = test_map();
    let ruleset = official();
    let mut state = started_game(&map, 2, 21);

    // leave only two tickets
    let keep: Vec<_> = state.ticket_deck.iter().copied().take(2).collect();
    state.ticket_deck = keep.into();
    state.apply(&map, &ruleset, Action::DrawTickets).unwrap();
    let TurnPhase::ChoosingTickets { drawn, .. } = &state.phase else {
        panic!();
    };
    assert_eq!(drawn.len(), 2);
    state.apply(&map, &ruleset, Action::KeepTickets(0b11)).unwrap();

    // now empty: drawing tickets is neither listed nor accepted
    assert!(state.ticket_deck.is_empty());
    assert!(
        !state
            .legal_actions(&map, &ruleset)
            .contains(&Action::DrawTickets)
    );
    assert_eq!(
        state.apply(&map, &ruleset, Action::DrawTickets),
        Err(IllegalAction::NoTicketsLeft)
    );
}

// ---------------------------------------------------------------- final round

#[test]
fn final_round_gives_everyone_one_more_turn() {
    let map = test_map();
    let ruleset = official();
    let mut state = started_game(&map, 3, 30);

    // seat 0 claims a length-1 route, dropping to 2 trains: trigger
    state.players[0].trains = 3;
    let gray1 = route_id(&map, "alpha", "bravo", None);
    state.players[0].hand[Color::Red.index()] = 1;
    let events = state
        .apply(
            &map,
            &ruleset,
            Action::ClaimRoute {
                route: gray1,
                color: Some(Color::Red),
                locos: 0,
            },
        )
        .unwrap();
    assert!(events.contains(&Event::FinalRoundTriggered { player: 0 }));
    assert_eq!(state.turns_remaining, Some(3));

    // exactly three more turns (seats 1, 2, 0), then the game ends
    for expected_seat in [1, 2, 0] {
        assert!(!state.is_over());
        assert_eq!(state.current, expected_seat);
        state.apply(&map, &ruleset, Action::DrawBlind).unwrap();
        state.apply(&map, &ruleset, Action::DrawBlind).unwrap();
    }
    assert!(state.is_over());
    assert!(state.final_scores.is_some());
    assert_eq!(
        state.apply(&map, &ruleset, Action::DrawBlind),
        Err(IllegalAction::GameIsOver)
    );
}

// ------------------------------------------------------------- pass / deadlock

#[test]
fn deadlocked_game_ends_after_a_round_of_passes() {
    let map = test_map();
    let ruleset = official();
    let mut state = started_game(&map, 3, 40);

    // strip the state: no cards anywhere, no tickets, empty hands
    for p in &mut state.players {
        p.hand = [0; 9];
    }
    state.deck.clear();
    state.discard = [0; 9];
    state.faceup.clear();
    state.ticket_deck.clear();

    assert_eq!(state.legal_actions(&map, &ruleset), vec![Action::Pass]);
    state.apply(&map, &ruleset, Action::Pass).unwrap();
    state.apply(&map, &ruleset, Action::Pass).unwrap();
    assert!(!state.is_over());
    state.apply(&map, &ruleset, Action::Pass).unwrap();
    assert!(state.is_over(), "a full round of passes ends the game");
}

#[test]
fn pass_is_rejected_when_anything_else_is_legal() {
    let map = test_map();
    let ruleset = official();
    let mut state = started_game(&map, 2, 41);
    assert_eq!(
        state.apply(&map, &ruleset, Action::Pass),
        Err(IllegalAction::PassNotAllowed)
    );
}

// -------------------------------------------------------------------- scoring

#[test]
fn longest_trail_shapes() {
    let map = test_map();
    let r = |a: &str, b: &str, c: Option<Color>| route_id(&map, a, b, c);

    // single edge
    assert_eq!(longest_trail(&map, &[r("alpha", "bravo", None)]), 1);

    // triangle: all three edges form one trail (1 + 2 + 2)
    let triangle = [
        r("alpha", "bravo", None),
        r("alpha", "carson", Some(Color::Red)),
        r("bravo", "carson", Some(Color::Blue)),
    ];
    assert_eq!(longest_trail(&map, &triangle), 5);

    // Y shape at india: best is hotel-india-george (3 + 5), julie arm loses
    let y = [
        r("hotel", "india", Some(Color::White)),
        r("india", "julie", Some(Color::Black)),
        r("india", "george", None),
    ];
    assert_eq!(longest_trail(&map, &y), 8);

    // disconnected components: the larger one wins
    let split = [
        r("alpha", "bravo", None),
        r("foxtrot", "george", Some(Color::White)),
    ];
    assert_eq!(longest_trail(&map, &split), 6);

    assert_eq!(longest_trail(&map, &[]), 0);
}

#[test]
fn final_scoring_tickets_and_bonus() {
    let map = test_map();
    let mut state = started_game(&map, 2, 50);

    // wipe the dealt tickets and craft a known situation
    state.players[0].tickets = vec![
        ticket_id(&map, "alpha", "echo"),  // completed: +7
        ticket_id(&map, "alpha", "julie"), // failed: -8
    ];
    state.players[1].tickets = vec![ticket_id(&map, "carson", "echo")]; // failed: -6
    // (remaining tickets conveniently live in the deck; scoring ignores it)

    // seat 0 claims alpha-delta (1) and delta-echo (4): connected alpha-echo,
    // longest trail 5. seat 1 claims alpha-bravo (1).
    let owned0 = [
        route_id(&map, "alpha", "delta", None),
        route_id(&map, "delta", "echo", None),
    ];
    let owned1 = [route_id(&map, "alpha", "bravo", None)];
    for id in owned0 {
        state.route_owner[id as usize] = Some(0);
        state.players[0].route_points += ROUTE_POINTS[map.routes[id as usize].length as usize];
    }
    for id in owned1 {
        state.route_owner[id as usize] = Some(1);
        state.players[1].route_points += ROUTE_POINTS[map.routes[id as usize].length as usize];
    }

    let scores = final_scores(&map, &state);
    // seat 0: routes 1 + 7 = 8, tickets +7 - 8 = -1, longest 5 -> bonus 10
    assert_eq!(scores[0].route_points, 8);
    assert_eq!(scores[0].ticket_points, -1);
    assert_eq!(scores[0].tickets_completed, 1);
    assert_eq!(scores[0].tickets_failed, 1);
    assert_eq!(scores[0].longest_route, 5);
    assert_eq!(scores[0].longest_route_bonus, 10);
    assert_eq!(scores[0].total, 8 - 1 + 10);
    // seat 1: routes 1, tickets -6, longest 1, no bonus
    assert_eq!(scores[1].total, 1 - 6);
    assert_eq!(scores[1].longest_route_bonus, 0);
}

const ROUTE_POINTS: [i32; 7] = [0, 1, 2, 4, 7, 10, 15];

#[test]
fn tied_longest_route_shares_bonus() {
    let map = test_map();
    let mut state = started_game(&map, 2, 51);
    state.players[0].tickets.clear();
    state.players[1].tickets.clear();
    state.route_owner[route_id(&map, "alpha", "bravo", None) as usize] = Some(0);
    state.route_owner[route_id(&map, "alpha", "delta", None) as usize] = Some(1);
    let scores = final_scores(&map, &state);
    assert_eq!(scores[0].longest_route_bonus, 10);
    assert_eq!(scores[1].longest_route_bonus, 10);
}

// ------------------------------------------------------------ views & redaction

#[test]
fn views_hide_hidden_information() {
    let map = test_map();
    let ruleset = official();
    let mut state = started_game(&map, 2, 60);

    state.apply(&map, &ruleset, Action::DrawTickets).unwrap();
    let mine = state.view(0);
    let theirs = state.view(1);
    match (&mine.phase, &theirs.phase) {
        (
            ViewPhase::ChoosingTickets {
                drawn: Some(drawn), ..
            },
            ViewPhase::ChoosingTickets {
                drawn: None,
                drawn_count,
                ..
            },
        ) => {
            assert_eq!(drawn.len(), 3);
            assert_eq!(*drawn_count, 3);
        }
        other => panic!("unexpected phases: {other:?}"),
    }
    assert_eq!(theirs.players[0].ticket_count, 3);
    state.apply(&map, &ruleset, Action::KeepTickets(0b001)).unwrap();

    // blind draw: the card is redacted for the other seat
    let events = state.apply(&map, &ruleset, Action::DrawBlind).unwrap();
    let drawn_event = events
        .iter()
        .find(|e| matches!(e, Event::CardDrawn { faceup: false, .. }))
        .unwrap();
    match drawn_event.redact_for(1) {
        Event::CardDrawn { card: Some(_), .. } => {}
        other => panic!("drawer should see the card: {other:?}"),
    }
    match drawn_event.redact_for(0) {
        Event::CardDrawn { card: None, .. } => {}
        other => panic!("opponent should not see a blind draw: {other:?}"),
    }
}

#[test]
fn determinize_matches_view_accounting() {
    let map = test_map();
    let ruleset = official();
    let mut rng = GameRng::seed_from_u64(999);

    for seed in 0..20 {
        let mut state = started_game(&map, 3, 100 + seed);
        // play some random prefix
        for _ in 0..40 {
            if state.is_over() {
                break;
            }
            let legal = state.legal_actions(&map, &ruleset);
            let action = pick(&mut rng, &legal);
            state.apply(&map, &ruleset, action).unwrap();
        }
        if state.is_over() {
            continue;
        }
        let seat = state.current;
        let view = state.view(seat);
        let sampled = view.determinize(&map, rng.next_u64());

        sampled.check_invariants(&map).unwrap();
        assert_eq!(sampled.players[seat as usize].hand, view.hand);
        assert_eq!(sampled.players[seat as usize].tickets, view.tickets);
        assert_eq!(sampled.deck.len(), view.deck_count as usize);
        for (i, p) in view.players.iter().enumerate() {
            assert_eq!(
                sampled.players[i].hand.iter().copied().sum::<u8>(),
                p.hand_size
            );
            assert_eq!(sampled.players[i].tickets.len(), p.ticket_count as usize);
            assert_eq!(sampled.players[i].trains, p.trains);
        }
        // the sampled world offers the viewing seat exactly the same choices
        assert_eq!(
            sampled.legal_actions(&map, &ruleset),
            state.legal_actions(&map, &ruleset)
        );
    }
}

#[test]
fn ticket_path_prefers_cheap_and_respects_ownership() {
    let map = test_map();
    let alpha = map.city_index("alpha").unwrap();
    let george = map.city_index("george").unwrap();
    let mut owner: Vec<Option<u8>> = vec![None; map.routes.len()];

    // Unclaimed board: alpha–hotel(2) + hotel–india(3) + india–george(5) = 10
    // beats every alternative (the cheapest rival is 12 via carson).
    let path = ticket_path(&map, &owner, Some(0), alpha, george).unwrap();
    let expect = |from, to, color| route_id(&map, from, to, color);
    assert_eq!(
        path,
        vec![
            expect("alpha", "hotel", None),
            expect("hotel", "india", Some(Color::White)),
            expect("india", "george", None),
        ]
    );

    // An opponent blocking that corridor forces the carson detour.
    owner[expect("hotel", "india", Some(Color::White)) as usize] = Some(1);
    let path = ticket_path(&map, &owner, Some(0), alpha, george).unwrap();
    assert_eq!(
        path,
        vec![
            expect("alpha", "carson", Some(Color::Red)),
            expect("carson", "foxtrot", Some(Color::Purple)),
            expect("foxtrot", "george", Some(Color::White)),
        ]
    );

    // Owning a route makes it free: with foxtrot–george already claimed by
    // seat 0, that detour costs 2 + 4 + 0 = 6 and stays optimal even after
    // small rivals; the returned path still includes the owned route.
    owner[expect("foxtrot", "george", Some(Color::White)) as usize] = Some(0);
    let path = ticket_path(&map, &owner, Some(0), alpha, george).unwrap();
    assert!(path.contains(&expect("foxtrot", "george", Some(Color::White))));

    // Cut every remaining door into george: no path.
    owner[expect("foxtrot", "george", Some(Color::White)) as usize] = Some(1);
    owner[expect("india", "george", None) as usize] = Some(1);
    owner[expect("julie", "george", Some(Color::Red)) as usize] = Some(1);
    assert_eq!(ticket_path(&map, &owner, Some(0), alpha, george), None);
}
