# Architecture

An AI tournament harness for Ticket To Ride: a pure Rust game engine, heuristic/search
bots, a parallel tournament runner, and a web UI (Rust/WASM) for observing bot play,
replaying games, and playing against bots. Built to compare strategies and to test
house rules.

## Goals and constraints

- **Compare strategies**: run large round-robin tournaments (melee as the main mode,
  1v1 duels to check whether they rank strategies the same way) with statistically
  useful output.
- **Observe and take notes**: replay any game move-by-move, with bot-provided
  annotations explaining each decision.
- **Play against bots**: a human is just another seat in a live game.
- **House rules**: the locomotive draw rule is configurable; the USA map is data, not
  code.
- **Dependency-light**: `serde`/`serde_json`, `rand`/`rand_chacha`, `tokio`/`axum`,
  `wasm-bindgen`/`web-sys`/`js-sys`. Nothing else without good reason.

## Workspace layout

```
Cargo.toml                # virtual workspace
crates/
  ttr-engine/             # pure rules; deps: serde, serde_json, rand, rand_chacha
  ttr-bots/               # Bot trait + strategies; deps: ttr-engine (RNG via engine's GameRng)
  ttr-runner/             # native tournament CLI; deps: engine, bots, serde, serde_json
  ttr-server/             # axum server; deps: engine, bots, tokio, axum
  ttr-web/                # WASM UI; deps: engine, wasm-bindgen, web-sys, js-sys
assets/maps/usa.json
replays/                  # gitignored output
```

The workspace's `default-members` are the four native crates, so root-level
`cargo build` / `cargo test` skip `ttr-web` (which compiles natively but pointlessly).
The web artifact is built with `wasm-pack build crates/ttr-web`.

### Why a pure engine crate

`ttr-engine` is a deterministic, IO-free, sync state machine. The same rules code
compiles into the runner, the server, and the WASM client, so simulated games, served
games, and rendered games can never disagree on the rules. The engine has no notion of
time or players-as-processes; it is driven entirely by `apply(action)` from outside.

## Engine (`ttr-engine`)

### Modules

| Module       | Contents                                                        |
|--------------|-----------------------------------------------------------------|
| `map.rs`     | `Map { cities, routes, tickets }`, deserialized from JSON       |
| `ruleset.rs` | `Ruleset { loco_draw: LocoDrawRule }`                           |
| `state.rs`   | `GameState`, `TurnPhase`                                        |
| `actions.rs` | `Action`, legal-move enumeration                                |
| `apply.rs`   | `GameState::apply(&Ruleset, Action) -> Result<Vec<Event>, IllegalAction>` |
| `view.rs`    | `PlayerView`, `determinize`                                     |
| `score.rs`   | final scoring, longest-route DFS                                |
| `rng.rs`     | seeded ChaCha wrapper, owned by `GameState`                     |

### Representation decisions

- **Cards as counts, not vecs.** `Hand = [u8; 9]` (8 colors + locomotive).
  `GameState` is cheap to clone, which is what makes simulation (MCTS-style) bots
  viable.
- **Canonical payments.** `ClaimRoute { route: RouteId, color: Option<Color>, locos: u8 }`
  rather than a list of cards. `color` is the non-loco color paid, `None` iff the
  payment is all locomotives — so each real payment appears exactly once in the legal
  list; no duplicate-permutation blowup.
- **Determinism.** The RNG is seeded and lives inside `GameState`. A game is fully
  described by `(ruleset, map, seed, action log)`; that tuple is the replay format.
- **Map passed by reference.** `GameState` holds no map pointer;
  `apply`/`legal_actions`/`determinize` take `&Map` (keeps states plain data and
  cheap to clone).

### Turn structure

Turns are fine-grained actions driven by a phase machine, not mega-actions. The engine
always knows when a turn is over (after `ClaimRoute`, after the second card draw — or
the first, when the loco rule ends the draw — after `KeepTickets`), so there is no
explicit end-turn action.

```rust
enum TurnPhase {
    Main,                        // claim / first draw / draw tickets
    DrawingSecond { first_was_faceup_loco: bool },  // loco rule lives here
    ChoosingTickets { drawn: Vec<Ticket>, min_keep: u8 },
    GameOver,
}

enum Action {
    ClaimRoute { route: RouteId, color: Option<Color>, locos: u8 },
    DrawFaceUp(u8),
    DrawBlind,
    DrawTickets,
    KeepTickets(u8),   // bitmask over the drawn tickets
    Pass,              // legal only when nothing else is (prevents deadlock)
}
```

`Pass` exists solely for the degenerate case where a player has no legal action
(decks exhausted, nothing affordable); the engine only ever includes it in the legal
list when it is the only option. A `Pass` can also end a half-finished draw turn
(one card drawn, no second draw available). If every player passes their whole turn
consecutively, the game is deadlocked and the engine ends it with normal scoring —
this guarantees termination for fuzzing and degenerate maps.

**Game open**: initial tickets (3 dealt, keep ≥ 2) are chosen through the same
`ChoosingTickets` phase, sequentially in seat order before turn 1. The tabletop
version is simultaneous, but choices are hidden, so nothing leaks.

**Edge rules** (official where a ruling exists, documented here where not):
returned tickets go to the bottom of the ticket deck; `DrawTickets` is legal only
while the ticket deck is non-empty and deals up to 3; the three-loco row flush is
skipped when deck + discard hold fewer than 3 non-loco cards (else it could loop
forever); a claim payment can restock an exhausted supply, which refills the
face-up row.

### Legal actions

The engine enumerates the full legal action list for the pending player every step.
Bots pick from this list; they never construct actions from scratch, which removes an
entire class of bot bugs. Double routes are two adjacent route entries; the
player-count restriction (and the one-route-per-pair rule) is enforced in
`legal_actions`.

### Hidden information

Bots and the UI only ever receive a `PlayerView`: own hand, own tickets, face-up row,
deck count, the full discard composition, and per-seat public info (train counts,
hand sizes, ticket counts, route points) plus claimed routes. The discard is public
because cards only reach it via route payments and row flushes, both visible — a
perfect-memory human could reconstruct it, so bots get it directly. The engine holds
the full `GameState`; cheating is structurally impossible, and bots see exactly what
an attentive human sees. Drawn-but-unchosen tickets are visible only to the seat
choosing them.

`PlayerView::determinize(&Map, seed) -> GameState` samples a full state consistent
with the view (pool unseen cards, shuffle, deal opponents' hands of known sizes;
likewise for tickets). Together with cheap cloning this is the whole affordance
simulation bots need. Accepted fidelity loss: tickets a player returned sit at the
bottom of the real ticket deck but are sampled uniformly.

### Events

`apply` returns events for animation and spectating: `CardDrawn { player, card:
Option<Card> }` (`None` for opponents' blind draws), `RouteClaimed`, `FaceUpReplaced`,
`DeckReshuffled`, `FinalRoundTriggered`, `GameEnded { scores }`. Clients do not
reconstruct state from events — the server pushes a fresh `PlayerView` after every
action; events are supplementary.

### Ruleset

The only configurable rule is the locomotive draw rule (the house rule under study).
Everything else is hard-coded at official values; fields get added the day a new house
rule exists, not before.

```rust
struct Ruleset {
    loco_draw: LocoDrawRule,
}

enum LocoDrawRule {
    Official,          // a face-up loco is your entire draw; never legal as second card
    Unrestricted,      // locos are ordinary cards; two face-up locos allowed
    SecondMustBeBlind, // after a face-up loco, the second draw must be face-down
}
```

Blind-drawn locos are never restricted. Under `SecondMustBeBlind`, a face-up loco is
legal as the *second* card — the rule only punishes taking one first, by removing
the choice for the second draw. The three-face-up-locos-flush-the-row rule applies
under all variants (note it interacts with `Unrestricted`: the row flushes before
three locos could ever be showing).

## Map data (`assets/maps/usa.json`)

Maps are JSON loaded at runtime (never `include_str!`'d). Logical data and render
geometry live together, and the server ships the whole object to the client at game
start — custom maps require zero client changes.

```json
{
  "name": "USA",
  "cities": [ { "id": "seattle", "name": "Seattle", "x": 62, "y": 41 } ],
  "routes": [ { "from": "seattle", "to": "helena", "length": 6,
                "color": "yellow", "path": [[62,41],[95,60],[130,72]] } ],
  "tickets": [ { "from": "seattle", "to": "new_york", "points": 22 } ],
  "double_route_min_players": 4,
  "trains_per_player": 45
}
```

`double_route_min_players` (default 4) and `trains_per_player` (default 45) are map
data because they scale with map size — the small test map uses 3 and 15. Double
routes are identified implicitly: two route entries sharing an endpoint pair (three
or more is a load error). `color: "gray"` marks a gray route. The deck composition
(12 per color + 14 locos) and all other rules stay hard-coded.

`assets/maps/testmap.json` is a hand-made 10-city map used by the engine tests
(small enough that random games exercise train exhaustion, ticket-deck depletion,
and deck reshuffles); the real USA map is milestone 2.5 — a data-entry task with its
own validation tests, after which tournament results start to matter.

## Bots (`ttr-bots`)

```rust
trait Bot {
    fn name(&self) -> &str;
    fn act(&mut self, map: &Map, view: &PlayerView, legal: &[Action],
           budget: Option<Duration>) -> Action;
    fn note(&self) -> Option<String> { None }   // annotation for the replay log
}

fn create_bot(name: &str, map: &Map, seed: u64) -> Option<Box<dyn Bot>>;
```

- Bots are constructed fresh per game through the `create_bot` factory: `map` at
  construction allows precomputation (e.g. route adjacency), and `act` also takes
  `&Map` so simple bots can stay plain data. The `seed` makes stochastic bots
  deterministic per (game, seat) — a whole tournament is a pure function of its
  configuration, independent of thread scheduling.
- Synchronous by design; the async boundary is the server's problem.
- `budget` is an advisory deadline: search bots use it to stop thinking. It is not
  enforced (you cannot preempt sync Rust); instead the runner records per-move elapsed
  time and overruns are flagged at analysis time.
- `note()` lets a bot explain its last decision (candidate moves, scores, ticket
  progress); notes are stored per-action in replays and displayed in the replay
  viewer. This is the backbone of the observe-and-improve loop.

Initial stable: `RandomBot` (uniform over legal; doubles as the engine fuzzer),
`GreedyRouteBot` (claim the longest affordable route, else draw toward one),
`TicketFocusBot` (shortest-path toward incomplete tickets, drafts needed colors).

## Tournament runner (`ttr-runner`)

Native CLI, no async:

```
ttr-runner --map assets/maps/usa.json --locomotive-rule official \
           --bots random,greedy,ticket --mode melee --players 4 \
           --games 500 --seed 42 --out replays/
```

- `--locomotive-rule`: `official` | `unrestricted` | `second-blind`.
- `--mode`: `melee` (main) | `duel` (1v1 round-robin, forces 2 players).
- **Lineups**: melee plays every multiset of `--players` seats over the bot pool,
  excluding pure mirrors (all seats the same bot — no ranking signal); duel plays
  every unordered pair. Results are attributed per seat and aggregated by bot name.
- **Paired seeds**: each game seed is played once per distinct seat-rotation of every
  lineup, to cancel draw luck (rotations that coincide for lineups with repeated bots
  would replay bit-identical games and are dropped). TTR variance is dominated by
  ticket draws; this roughly halves the games needed for significance. `--games` is a
  total budget, rounded up to whole paired blocks.
- **Wins**: official tiebreakers — highest score, then most completed tickets, then
  holding the longest-route bonus; a residual tie splits the win fractionally.
  `summary.json` reports win rates and mean scores (mean score has far lower variance
  and is the better statistic for house-rule comparisons).
- Parallelism: one worker thread per core over a work queue (`std::thread`, no rayon).
- Output: one JSONL replay per game — header `(ruleset, embedded full map JSON, seed,
  seats, mode)`, then the action log with per-action bot notes and elapsed µs, then
  final scores with per-player stats (tickets completed/failed, routes claimed,
  longest route). Replays embed the map in source form so they stay valid if the
  asset file changes; readers re-validate through `Map::from_json` (the only door
  into the `Map` type — it interns city ids and checks structure, which is why `Map`
  itself is `Serialize`-only). Plus `summary.json` with the aggregates.
- **`ttr-correlate`** (companion binary): rank-correlates any set of `summary.json`
  files — does 1v1 predict melee? do rankings transfer across maps or loco rules? —
  keeping the runner itself stateless across runs.

## Server (`ttr-server`)

- `GET /` serves the built WASM bundle and static files; `GET /ws` is the single
  websocket endpoint. Wire protocol is `serde_json` of types shared with the engine
  crate:
  - `ServerMsg::{Lobby, GameStarted { map, ruleset, seat }, State { view, legal },
    Event(Event), GameOver { scores }}`
  - `ClientMsg::{CreateGame { config }, Join, Act(Action), SetPace(ms),
    LoadReplay(..) }`
- Each live game is one tokio task holding the `GameState` and a set of seats:

  ```rust
  enum Seat {
      Local(Box<dyn Bot>),                                   // via spawn_blocking
      Remote { to_client: Sender<..>, from_client: Receiver<Action> },  // humans
  }
  ```

  The loop: ask the pending seat for an action, apply, broadcast, repeat. Human
  slowness is just an awaited channel; there is no timeout by default (add a
  configurable one only if it ever matters). A closed channel (disconnect) offers the
  seat to a fallback bot or aborts. `spawn_blocking` around bot calls keeps a future
  500ms MCTS think from stalling the tokio worker.
- **Spectating pace**: bots answer instantly, so the loop sleeps a configurable delay
  between moves when no human seat is pending; adjustable live from the UI.
- **Replays are scrubbed server-side**: the server loads a JSONL replay and re-applies
  action prefixes on scrub commands (correct by construction, thanks to determinism).
  Keeps the client dumb; latency is irrelevant on localhost.

## Web UI (`ttr-web`)

No framework: `wasm-bindgen` + `web-sys`, building **SVG** DOM (not canvas — free
hit-testing for clickable routes, CSS hover/selection styling, resolution
independence).

| Module   | Contents                                                              |
|----------|-----------------------------------------------------------------------|
| `net`    | websocket client, message (de)serialization                           |
| `board`  | SVG renderer: cities, route segments as click targets, claim coloring |
| `hud`    | own hand and tickets, opponents' counters, face-up row, scores        |
| `input`  | click route → payment chooser popup when multiple options             |
| `replay` | scrub bar, step buttons, bot-note panel                               |

The board renders purely from `(map, PlayerView)`; the same renderer serves play,
spectate, and replay modes.

## Build order

Each milestone ends runnable and verified.

1. **Engine.** Map loading, phase machine, `legal_actions`, `apply`, scoring.
   Verify: unit tests for scoring / longest route / each loco rule; fuzz test (10k
   seeded random-bot games terminate with card-conservation invariants held at every
   step); determinism test (same seed + action log replayed → identical final state).
2. **Bots + runner.** The three bots, CLI, parallel execution, JSONL + summary.
   Verify: 500-game melee and duel round-robins (on the test map); GreedyRouteBot
   must beat RandomBot decisively. Also: bots always pick legal actions across all
   loco rules, and summaries are identical across thread counts.
2.5. **USA map.** `assets/maps/usa.json` with validation tests (city/route/ticket
   counts, per-color totals, double-route pairs, spot checks). *First strategy
   results that matter land here.*
3. **Server + wire protocol.** Lobby, game loop, spectate pacing, replay loading.
   Verify: a scripted websocket client plays a full game as a human seat against two
   bots.
4. **WASM UI, spectate first.** Board renderer + HUD against `State` pushes —
   watching live bot games is read-only and derisks all rendering. Then play mode
   (input), then the replay viewer with scrubbing and annotations.
5. **Research-loop polish.** Whatever friction shows up in actual use; likely
   jump-to-decision navigation in replays ("every turn where bot X drew tickets") and
   richer summary stats.

Rationale: the action/phase design is validated by fuzzing before anything depends on
it; tournament results (the actual goal) arrive at milestone 2; the riskiest UI work
(SVG board) is built against spectating, where no input handling exists yet.

## Revisitable decisions

Deliberate simplicities, cheap to change later because all types are shared:

- Replay scrubbing is server-side (client could re-apply actions itself; it has the
  engine compiled in).
- The UI receives full `PlayerView` snapshots after every action rather than applying
  event diffs (TTR state is a few KB; simplicity wins).
- No per-move timeout for humans; advisory-only budgets for bots.
