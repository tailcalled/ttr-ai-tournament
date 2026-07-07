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
    assert_eq!(bots, ttr_bots::BOT_NAMES.map(String::from));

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

#[tokio::test]
async fn replay_annotations_persist_and_actions_index_ships() {
    let tmp = std::env::temp_dir().join(format!("ttr-server-notes-{}", std::process::id()));
    let replays_dir = tmp.join("replays-d");
    let url = start_server(replays_dir.clone()).await;
    let mut client = TestClient::connect(&url).await;
    let ServerMsg::Lobby { .. } = client.recv().await else {
        panic!("expected lobby on connect");
    };

    // A quick bots-only game to produce a replay.
    client
        .send(&ClientMsg::CreateGame {
            config: test_config(
                vec![SeatConfig::Bot("greedy".into()), SeatConfig::Bot("random".into())],
                17,
            ),
        })
        .await;
    loop {
        if let ServerMsg::GameOver { .. } = client.recv_skipping_events().await {
            break;
        }
    }
    client.send(&ClientMsg::ListLobby).await;
    let ServerMsg::Lobby { replays, .. } = client.recv_skipping_events().await else {
        panic!("expected lobby");
    };
    let name = replays[0].clone();

    async fn load(
        client: &mut TestClient,
        name: String,
    ) -> (
        u32,
        Vec<(u8, ttr_engine::Action)>,
        std::collections::BTreeMap<u32, String>,
    ) {
        client.send(&ClientMsg::LoadReplay { name }).await;
        let ServerMsg::ReplayLoaded {
            num_actions,
            actions,
            notes,
            ..
        } = client.recv_skipping_events().await
        else {
            panic!("expected ReplayLoaded");
        };
        let ServerMsg::ReplayState { .. } = client.recv_skipping_events().await else {
            panic!("expected initial ReplayState");
        };
        (num_actions, actions, notes.into_iter().collect())
    }

    let (num_actions, actions, notes) = load(&mut client, name.clone()).await;
    assert_eq!(actions.len() as u32, num_actions, "full action index ships");
    assert!(notes.is_empty(), "fresh replay has no annotations");

    // Annotate two positions; whitespace-only text is a delete (no-op here).
    client
        .send(&ClientMsg::Annotate {
            index: 3,
            text: "should have claimed the gray route".into(),
        })
        .await;
    client
        .send(&ClientMsg::Annotate {
            index: num_actions,
            text: "endgame note".into(),
        })
        .await;
    client.send(&ClientMsg::Annotate { index: 5, text: "  ".into() }).await;

    // Reload: the sidecar file, not session memory, must hold the notes.
    let (_, _, notes) = load(&mut client, name.clone()).await;
    assert_eq!(notes.len(), 2);
    assert_eq!(notes[&3], "should have claimed the gray route");
    assert_eq!(notes[&num_actions], "endgame note");
    let sidecar = replays_dir.join(name.replace(".jsonl", ".notes.json"));
    assert!(sidecar.exists(), "sidecar written next to the replay");

    // Clearing every note removes the sidecar.
    client.send(&ClientMsg::Annotate { index: 3, text: String::new() }).await;
    client
        .send(&ClientMsg::Annotate {
            index: num_actions,
            text: String::new(),
        })
        .await;
    let (_, _, notes) = load(&mut client, name.clone()).await;
    assert!(notes.is_empty());
    assert!(!sidecar.exists(), "empty note set removes the sidecar");

    // Tournament launcher validation surfaces as protocol errors.
    client
        .send(&ClientMsg::StartTournament {
            config: ttr_protocol::TournamentConfig {
                map: "testmap".into(),
                bots: vec!["greedy".into(), "nosuchbot".into()],
                mode: "melee".into(),
                players: 3,
                ruleset: Default::default(),
                games: 10,
                seed: Some(1),
            },
        })
        .await;
    let ServerMsg::Error { message } = client.recv().await else {
        panic!("unknown bot must be rejected");
    };
    assert!(message.contains("nosuchbot"));

    std::fs::remove_dir_all(&tmp).ok();
}

#[tokio::test]
async fn launched_tournament_runs_to_a_summary() {
    let tmp = std::env::temp_dir().join(format!("ttr-server-tour-{}", std::process::id()));
    let replays_dir = tmp.join("replays-e");
    let url = start_server(replays_dir.clone()).await;
    let mut client = TestClient::connect(&url).await;
    let ServerMsg::Lobby { tournaments, .. } = client.recv().await else {
        panic!("expected lobby on connect");
    };
    assert!(tournaments.is_empty());

    client
        .send(&ClientMsg::StartTournament {
            config: ttr_protocol::TournamentConfig {
                map: "testmap".into(),
                bots: vec!["random".into(), "greedy".into()],
                mode: "duel".into(),
                players: 2,
                ruleset: Default::default(),
                games: 4,
                seed: Some(5),
            },
        })
        .await;
    // Success answers with a fresh lobby carrying the new job.
    let ServerMsg::Lobby { tournaments, .. } = client.recv_skipping_events().await else {
        panic!("expected lobby push after StartTournament");
    };
    assert_eq!(tournaments.len(), 1);
    let job = tournaments[0].name.clone();
    assert!(job.starts_with("testmap-duel-official-s5"));

    // Poll (as the web client does) until the runner subprocess finishes.
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    let (replays, summaries) = loop {
        assert!(std::time::Instant::now() < deadline, "tournament timed out");
        tokio::time::sleep(Duration::from_millis(200)).await;
        client.send(&ClientMsg::ListLobby).await;
        let ServerMsg::Lobby {
            replays,
            summaries,
            tournaments,
            ..
        } = client.recv_skipping_events().await
        else {
            panic!("expected lobby");
        };
        let t = &tournaments[0];
        if t.finished {
            assert!(!t.failed, "runner failed; see runner.log under {job}");
            assert!(t.done >= 4, "paired blocks round the budget up");
            break (replays, summaries);
        }
    };
    assert!(
        replays.iter().filter(|r| r.starts_with(&format!("{job}/"))).count() >= 4,
        "replays listed under the job folder"
    );
    let entry = summaries
        .iter()
        .find(|e| e.name == job)
        .expect("summary parsed and listed");
    assert_eq!(entry.summary.mode, "duel");
    assert_eq!(entry.summary.bots.len(), 2);

    std::fs::remove_dir_all(&tmp).ok();
}
