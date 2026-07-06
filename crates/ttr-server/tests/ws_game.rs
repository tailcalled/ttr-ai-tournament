//! Milestone 3 verification: a scripted websocket client plays a full game
//! as a human seat against two bots; a spectator watches a bots-only game
//! omnisciently; the recorded live replay loads and scrubs.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};
use ttr_engine::ViewPhase;
use ttr_protocol::{ClientMsg, GameConfig, SeatConfig, ServerMsg};
use ttr_server::AppState;

fn maps_dir() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/maps"))
}

async fn start_server(replays_dir: PathBuf) -> String {
    let state = Arc::new(AppState::new(maps_dir(), replays_dir));
    let app = ttr_server::app(state, None);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind ephemeral port");
    let addr = listener.local_addr().expect("local addr");
    tokio::spawn(async move {
        axum::serve(listener, app).await.expect("server run");
    });
    format!("ws://{addr}/ws")
}

struct TestClient {
    ws: WebSocketStream<MaybeTlsStream<TcpStream>>,
}

impl TestClient {
    async fn connect(url: &str) -> TestClient {
        let (ws, _) = connect_async(url).await.expect("ws connect");
        TestClient { ws }
    }

    async fn send(&mut self, msg: &ClientMsg) {
        let text = serde_json::to_string(msg).expect("serialize");
        self.ws.send(Message::Text(text.into())).await.expect("ws send");
    }

    async fn recv(&mut self) -> ServerMsg {
        loop {
            let frame = tokio::time::timeout(Duration::from_secs(30), self.ws.next())
                .await
                .expect("server response within 30s")
                .expect("connection open")
                .expect("frame ok");
            if let Message::Text(text) = frame {
                return serde_json::from_str(&text).expect("valid ServerMsg");
            }
        }
    }

    /// Receive until a message of interest, failing on `Error`.
    async fn recv_skipping_events(&mut self) -> ServerMsg {
        loop {
            match self.recv().await {
                ServerMsg::Events { .. } => continue,
                ServerMsg::Error { message } => panic!("server error: {message}"),
                other => return other,
            }
        }
    }
}

fn test_config(seats: Vec<SeatConfig>, seed: u64) -> GameConfig {
    GameConfig {
        map: "testmap".into(),
        ruleset: Default::default(),
        seats,
        seed: Some(seed),
        fallback_bot: "random".into(),
        pace_ms: 0,
    }
}

#[tokio::test]
async fn human_seat_plays_a_full_game_against_two_bots() {
    let tmp = std::env::temp_dir().join(format!("ttr-server-test-{}", std::process::id()));
    let url = start_server(tmp.join("replays-a")).await;
    let mut client = TestClient::connect(&url).await;

    let ServerMsg::Lobby { maps, bots, .. } = client.recv().await else {
        panic!("expected lobby on connect");
    };
    assert!(maps.contains(&"testmap".to_string()) && maps.contains(&"usa".to_string()));
    assert_eq!(bots.len(), 3);

    client
        .send(&ClientMsg::CreateGame {
            config: test_config(
                vec![
                    SeatConfig::Human,
                    SeatConfig::Bot("greedy".into()),
                    SeatConfig::Bot("ticket".into()),
                ],
                7,
            ),
        })
        .await;
    let ServerMsg::GameStarted { seat, seats, map, .. } = client.recv_skipping_events().await
    else {
        panic!("expected GameStarted");
    };
    assert_eq!(seat, Some(0), "creator auto-seated at the human seat");
    assert_eq!(seats, ["human", "greedy", "ticket"]);
    assert_eq!(map.name, "Testland", "map arrives validated through its serde");

    // Play to completion: whenever the state push says it is our turn
    // (non-empty legal list), answer with the first legal action.
    let mut acted = 0u32;
    let scores = loop {
        match client.recv().await {
            ServerMsg::State { view, legal, last } => {
                assert_eq!(view.seat, 0, "a seated client only sees its own view");
                // Bot notes discuss hidden information; seated clients get
                // the producing action with the note stripped.
                assert!(last.is_none_or(|a| a.note.is_none()), "note leak to a seat");
                if !legal.is_empty() {
                    client.send(&ClientMsg::Act { action: legal[0] }).await;
                    acted += 1;
                    assert!(acted < 2000, "runaway game");
                }
            }
            ServerMsg::SeatsUpdate { open } => {
                assert!(open.is_empty(), "creator filled the only human seat");
            }
            ServerMsg::Events { events } => {
                // Redaction: another seat's blind draw must hide the card.
                for e in &events {
                    if let ttr_engine::Event::CardDrawn {
                        player,
                        card,
                        faceup: false,
                    } = e
                    {
                        assert_eq!(card.is_none(), *player != 0, "blind-draw redaction");
                    }
                }
            }
            ServerMsg::GameOver { scores } => break scores,
            ServerMsg::Error { message } => panic!("server error: {message}"),
            other => panic!("unexpected message: {other:?}"),
        }
    };
    assert_eq!(scores.len(), 3);
    assert!(acted > 1, "the human seat actually took turns");

    // The live game was recorded; load and scrub the replay.
    client.send(&ClientMsg::ListLobby).await;
    let ServerMsg::Lobby { replays, games, .. } = client.recv_skipping_events().await else {
        panic!("expected lobby");
    };
    assert_eq!(replays.len(), 1, "live replay written");
    assert!(games[0].over);

    client
        .send(&ClientMsg::LoadReplay {
            name: replays[0].clone(),
        })
        .await;
    let ServerMsg::ReplayLoaded {
        num_actions, seats, ..
    } = client.recv_skipping_events().await
    else {
        panic!("expected ReplayLoaded");
    };
    assert_eq!(seats, ["human", "greedy", "ticket"]);
    assert!(num_actions > 0);
    let ServerMsg::ReplayState { index, views, last } = client.recv_skipping_events().await
    else {
        panic!("expected initial ReplayState");
    };
    assert_eq!((index, views.len()), (0, 3));
    assert!(last.is_none());
    assert!(views[0].in_setup, "position 0 is the initial ticket choice");

    client.send(&ClientMsg::Seek { index: num_actions }).await;
    let ServerMsg::ReplayState { index, views, last } = client.recv_skipping_events().await
    else {
        panic!("expected ReplayState");
    };
    assert_eq!(index, num_actions);
    assert_eq!(views[0].phase, ViewPhase::GameOver);
    assert!(last.is_some());

    client
        .send(&ClientMsg::Seek {
            index: num_actions + 1,
        })
        .await;
    let ServerMsg::Error { .. } = client.recv().await else {
        panic!("seek past the end must error");
    };

    std::fs::remove_dir_all(&tmp).ok();
}

#[tokio::test]
async fn spectator_watches_a_bots_only_game_omnisciently() {
    let tmp = std::env::temp_dir().join(format!("ttr-server-spec-{}", std::process::id()));
    let url = start_server(tmp.join("replays-b")).await;
    let mut client = TestClient::connect(&url).await;
    let ServerMsg::Lobby { .. } = client.recv().await else {
        panic!("expected lobby on connect");
    };

    client
        .send(&ClientMsg::CreateGame {
            config: test_config(
                vec![SeatConfig::Bot("greedy".into()), SeatConfig::Bot("random".into())],
                11,
            ),
        })
        .await;
    let ServerMsg::GameStarted { seat, .. } = client.recv_skipping_events().await else {
        panic!("expected GameStarted");
    };
    assert_eq!(seat, None, "no human seat: creator spectates");

    let mut state_pushes = 0u32;
    let mut noted_actions = 0u32;
    loop {
        match client.recv().await {
            ServerMsg::SpectatorState { views, last } => {
                state_pushes += 1;
                assert_eq!(views.len(), 2);
                // Omniscience: every seat's own hand is visible, and the
                // views agree on all public state.
                assert_eq!(views[0].faceup, views[1].faceup);
                assert_eq!(views[0].route_owner, views[1].route_owner);
                if last.is_some_and(|a| a.note.is_some()) {
                    noted_actions += 1;
                }
            }
            ServerMsg::Events { events } => {
                for e in &events {
                    if let ttr_engine::Event::CardDrawn { card, .. } = e {
                        assert!(card.is_some(), "spectators see blind draws unredacted");
                    }
                }
            }
            ServerMsg::GameOver { scores } => {
                assert_eq!(scores.len(), 2);
                break;
            }
            ServerMsg::Error { message } => panic!("server error: {message}"),
            other => panic!("unexpected message: {other:?}"),
        }
    }
    assert!(state_pushes > 10);
    assert!(noted_actions > 0, "spectators see bot notes live");

    std::fs::remove_dir_all(&tmp).ok();
}

#[tokio::test]
async fn waiting_game_pushes_seat_updates_until_it_starts() {
    let tmp = std::env::temp_dir().join(format!("ttr-server-seats-{}", std::process::id()));
    let url = start_server(tmp.join("replays-c")).await;

    let mut alice = TestClient::connect(&url).await;
    let ServerMsg::Lobby { .. } = alice.recv().await else {
        panic!("expected lobby on connect");
    };
    alice
        .send(&ClientMsg::CreateGame {
            config: test_config(
                vec![
                    SeatConfig::Human,
                    SeatConfig::Human,
                    SeatConfig::Bot("random".into()),
                ],
                13,
            ),
        })
        .await;
    let ServerMsg::GameStarted { game, seat, .. } = alice.recv_skipping_events().await else {
        panic!("expected GameStarted");
    };
    assert_eq!(seat, Some(0), "creator auto-seated at the first human seat");
    let ServerMsg::SeatsUpdate { open } = alice.recv_skipping_events().await else {
        panic!("expected SeatsUpdate after creator seated");
    };
    assert_eq!(open, [1], "one human seat still open; the game is waiting");

    let mut bob = TestClient::connect(&url).await;
    let ServerMsg::Lobby { .. } = bob.recv().await else {
        panic!("expected lobby on connect");
    };
    bob.send(&ClientMsg::Join {
        game,
        seat: Some(1),
    })
    .await;
    let ServerMsg::GameStarted { seat, .. } = bob.recv_skipping_events().await else {
        panic!("expected GameStarted for the joiner");
    };
    assert_eq!(seat, Some(1));

    // Both clients see the last seat fill, then the game starts.
    for client in [&mut alice, &mut bob] {
        let ServerMsg::SeatsUpdate { open } = client.recv_skipping_events().await else {
            panic!("expected SeatsUpdate when the last seat fills");
        };
        assert!(open.is_empty());
        let ServerMsg::State { .. } = client.recv_skipping_events().await else {
            panic!("expected the first State push after start");
        };
    }

    std::fs::remove_dir_all(&tmp).ok();
}
