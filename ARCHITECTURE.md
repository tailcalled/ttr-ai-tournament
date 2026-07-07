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
- **Dependency-light**: `serde`/`serde_json`, `rand`/`rand_chacha`, `tokio`/`axum`/
  `tower-http`, `wasm-bindgen`/`web-sys`/`js-sys` (plus `tokio-tungstenite` as a
  dev-dependency for the server's scripted-client tests). Nothing else without good
  reason.

## Workspace layout

```
Cargo.toml                # virtual workspace
crates/
  ttr-engine/             # pure rules; deps: serde, serde_json, rand, rand_chacha
  ttr-bots/               # Bot trait + strategies; deps: ttr-engine (RNG via engine's GameRng)
  ttr-protocol/           # replay format + websocket wire types; deps: engine, serde, serde_json
  ttr-runner/             # native tournament CLI; deps: engine, bots, protocol
  ttr-server/             # axum server; deps: engine, bots, protocol, tokio, axum, tower-http
  ttr-web/                # WASM UI; deps: engine, protocol, wasm-bindgen, web-sys, js-sys
assets/maps/usa.json
replays/                  # gitignored output
```

`ttr-protocol` exists because `ttr-web` cannot depend on `ttr-server` (that would
drag tokio/axum into WASM): it holds the JSONL replay format (shared by runner and
server), the websocket message types, and the `summary.json` shape (written by the
runner, rendered by the web explorer) — pure serde data, no IO, no async.

The workspace's `default-members` are the native crates, so root-level
`cargo build` / `cargo test` skip `ttr-web` (which compiles natively but pointlessly).
The web artifact is built with
`wasm-pack build crates/ttr-web --target web --out-dir www/pkg`.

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
| `score.rs`   | final scoring, longest-route DFS, `ticket_path` (UI hover hint) |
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

`Map` round-trips through this *source form*: `Deserialize` parses the raw shape and
then runs the full validation (so every door into the type checks structure — there
is no separate unvalidated path), and `Serialize` projects back to it (string city
ids, `"gray"`, derived fields like the double-route pairing omitted). That is what
lets replay headers and the `GameStarted` wire message embed a typed `Map` directly.
One consequence: re-serializing emits the canonical source form, not the original
file bytes — unknown extra fields in a map file do not survive into replays.

`assets/maps/testmap.json` is a hand-made 10-city map used by the engine tests
(small enough that random games exercise train exhaustion, ticket-deck depletion,
and deck reshuffles); the real USA map is milestone 2.5 — a data-entry task with its
own validation tests, after which tournament results start to matter.

## Bots (`ttr-bots`)

```rust
trait Bot: Send {   // Send: the server moves bots into spawn_blocking
    fn name(&self) -> &str;
    fn act(&mut self, map: &Map, view: &PlayerView, legal: &[Action],
           budget: Option<Duration>) -> Action;
    fn note(&self) -> Option<String> { None }   // annotation for the replay log
}

fn create_bot(name: &str, map: &Map, seed: u64) -> Option<Box<dyn Bot>>;
fn bot_seed(game_seed: u64, seat: usize) -> u64;  // shared by runner and server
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
`TicketFocusBot` (shortest-path toward incomplete tickets, drafts needed colors),
`LongPathsBot` (ignores tickets — hoards cards until it can claim the longest
route still available, repeats; forced ticket picks keep the lowest-point ones).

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
- Output: one JSONL replay per game — header `(ruleset, embedded full map, seed,
  seats, mode)`, then the action log with per-action bot notes and elapsed µs, then
  final scores with per-player stats (tickets completed/failed, routes claimed,
  longest route). The format (`ReplayLine`) lives in `ttr-protocol`; the server
  writes the same format for live games and reads it for replay viewing. Replays
  embed the map in source form (via `Map`'s round-tripping serde) so they stay valid
  if the asset file changes, and deserializing the header re-validates the map.
  Plus `summary.json` with the aggregates.
- **`ttr-correlate`** (companion binary): rank-correlates any set of `summary.json`
  files — does 1v1 predict melee? do rankings transfer across maps or loco rules? —
  keeping the runner itself stateless across runs.

## Server (`ttr-server`)

`GET /` serves the built WASM bundle via `tower-http`'s `ServeDir` (when started
with `--static-dir`); `GET /ws` is the single websocket endpoint. The wire protocol
(`ttr-protocol::wire`) is `serde_json` text frames of tagged enums built from engine
types:

- `ClientMsg::{ListLobby, CreateGame { config }, Join { game, seat },
  Act { action }, SetPace { ms }, Leave, LoadReplay { name }, Seek { index },
  Annotate { index, text }, StartTournament { config }}`
- `ServerMsg::{Lobby, GameStarted, State { view, legal, last },
  SpectatorState { views, last }, SeatsUpdate { open }, Events { events },
  GameOver { scores }, ReplayLoaded, ReplayState, Error}`

State pushes carry `last: Option<ActionView>` — the `(seat, action, note)` that
produced this state — so every client can render a move ticker without consuming
events. `SeatsUpdate` is pushed to everyone attached to a not-yet-started game
whenever its open human seats change; the game starts (first state push) once
`open` is empty.

**Lobby and lifecycle.** The server hosts any number of concurrent games in a
registry. `Lobby` (pushed on connect, re-requested with `ListLobby`) lists the map
assets (file stems under `--maps`), the bot registry names, running games with their
open seats, and every `.jsonl` under `--replays`. `GameConfig` names the map, the
ruleset, a seat list (`Human | Bot(name)`), an optional seed (default: entropy;
either way it is recorded in the replay), the fallback bot, and the initial pace.
The creator is auto-seated at the first human seat (spectator if there is none);
others `Join` a specific seat or spectate; a game starts once every human seat is
filled. Spectators are unlimited.

**Game loop.** Each live game is one tokio task owning the `GameState` and its
seats; connections talk to it over a command channel. The loop: ask the pending
seat for an action, apply, broadcast, repeat. Bot calls run under `spawn_blocking`
(a future 500ms MCTS think must not stall the tokio worker); human slowness is just
an awaited command, with no timeout by default. An illegal human action gets an
`Error` plus a fresh `State` and the turn stays open. A disconnected (or `Leave`-ing)
human seat is taken over by the configured fallback bot mid-game, or reopens if the
game has not started. Live games are recorded in the same JSONL replay format the
runner writes, into the replays dir, so any played game can be reviewed.

**Information discipline.** Clients are trusted (localhost), but the protocol still
only sends each seat what its player may know: a seated client gets its own
`PlayerView`, events redacted through `Event::redact_for`, the legal-action list
only when it is that seat's turn — the legal list enumerates affordable `ClaimRoute`
payments, which would leak the current player's hand if broadcast — and `last` with
the bot note stripped (notes discuss the bot's hidden hand and tickets). Spectators are
omniscient by design (observing bot play is the point): they get **every seat's
view** (`SpectatorState { views }` — the union is full knowledge of hands and
tickets, while deck order stays hidden) and unredacted events. This reuses
`GameState::view` per seat instead of adding a second view type; the board renders
from any element (all views agree on public state), the HUD reads seat *i*'s panel
from `views[i]`, and the few-KB redundancy is irrelevant on localhost.

**Spectating pace**: bots answer instantly, so the loop sleeps a configurable delay
before bot moves (still serving commands); adjustable live via `SetPace`.

**Replays are scrubbed server-side**: `LoadReplay` parses a JSONL file and answers
`ReplayLoaded` (map, ruleset, seats, action count, plus a notes-stripped
`(seat, action)` list per position — the client builds jump-to-decision
navigation from it without a `Seek` per probe); each `Seek { index }` rebuilds
the state by re-applying the action prefix (correct by construction, thanks to
determinism) and answers `ReplayState` with all seats' views plus the action and
bot note at that position. Keeps the client dumb; latency is irrelevant on
localhost. Stepping/autoplay is client-driven (a stream of `Seek`s).

**Human annotations** (`Annotate { index, text }`) attach a reviewer note to a
replay position ("what should have been done here"). They persist in a sidecar
file next to the replay (`<name>.notes.json`, deleted when the last note is
cleared) and ship in `ReplayLoaded`. The replay itself is never touched: it
stays an immutable record, byte-identical to what the runner wrote, and the
notes format can evolve independently. One serde wart worth remembering: the
notes travel as `(u32, String)` pairs because `ServerMsg`'s internal tag makes
serde buffer the content, which loses JSON's string-key→integer-key coercion
for maps.

**Tournament launcher** (`StartTournament { config }`): the server spawns the
`ttr-runner` *binary* (expected next to the server executable) as a subprocess
— the runner stays the single implementation of lineups/pairing, and the OS
isolates its CPU load from the live-game loops (the server passes
`--threads cores-2`). Output goes to `<replays>/<map>-<mode>-<rule>-s<seed>/`
with the runner's stdout/stderr in `runner.log`. The server holds no channel
to the child: progress is derived at lobby-query time by counting replay files
in the output directory, and a `spawn_blocking` waiter records exit status.
The lobby lists jobs (`TournamentInfo`) and every parsed `summary.json` found
under the replays dir (`SummaryEntry`), which is what the explorer renders.

## Web UI (`ttr-web`)

No framework: `wasm-bindgen` + `web-sys`, building **SVG** DOM (not canvas — free
hit-testing for clickable routes, CSS hover/selection styling, resolution
independence).

| Module     | Contents                                                              |
|------------|-----------------------------------------------------------------------|
| `app`      | screen state machine (lobby / game / replay / explorer), dispatch     |
| `net`      | websocket client, message (de)serialization                           |
| `dom`      | element builder helpers, toasts                                       |
| `fmt`      | colors, names, human-readable action text                             |
| `lobby`    | live-game list, create-game form, replay folders, tournaments panel   |
| `board`    | SVG renderer: cities, route segments as click targets, claim coloring |
| `hud`      | seat panels (hands/tickets where visible), face-up row, ticker, scores|
| `input`    | legal-list indexing, payment chooser, ticket-keep chooser             |
| `replay`   | scrub/step/autoplay, perspective, jump navigation, annotations        |
| `explorer` | tournament summary tables, side-by-side comparison view               |

The board renders purely from `(map, PlayerView)`; the same renderer serves play,
spectate, and replay modes. Route cars are drawn by subdividing the route's `path`
polyline into `length` equal-arclength rectangles; a claimed car is a smaller
seat-colored *inset* on top of its route-colored slot, so the slot outline reads
as a second border and built trains never look like unclaimed routes. Rendering
is a full rebuild of the DOM per state push, and event handling is fully
delegated (document-level listeners dispatching on `data-send` — a serialized
`ClientMsg` sent verbatim — `data-ui` local commands, `data-hover` highlight
targets, and a `keydown` handler), so re-renders leak no closures. All actions a
human sends come verbatim from the legal list, mirroring the bot contract.

Research-loop affordances (milestone 5):

- **Ticket hover**: any ticket the viewer may see (`data-hover`) highlights its
  endpoint cities and a cheapest *remaining* path on the board — the engine's
  `ticket_path`, owned routes free, opponents' routes blocked — drawn as a
  dashed suggestion, absent when the ticket is dead. The keep-tickets chooser
  is a sidebar panel, not a modal: choosing tickets is exactly when the player
  needs to study the map.
- **Replay viewer**: ←/→/Space/Home/End step, pause and seek; a perspective
  select re-renders the panels (and bot notes) as a single seat saw them —
  judging a bot's move fairly requires its information set, not omniscience;
  jump navigation (seat × action-kind filters over `ReplayLoaded`'s action
  index); an annotation editor per position with quick links to every note.
- **Lobby**: tournament replay folders collapsed behind a count; the
  tournaments panel shows job progress (polled every 2s while one runs — the
  poll patches text in place rather than re-rendering, so it cannot clobber a
  half-filled form), tick-to-compare summaries, and the run-tournament form.
- **Explorer**: one run shows full per-bot stats; several runs show win rate
  and mean score side by side per bot, the run winners marked — the view that
  answers "does the loco rule reorder the bots?".

The static shell lives in `crates/ttr-web/www/` (`index.html`, `style.css`); the
bundle is built into it with
`wasm-pack build crates/ttr-web --target web --out-dir www/pkg`, and the server
serves the result with `--static-dir crates/ttr-web/www`.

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
   bots (checking event redaction); a spectator watches a bots-only game
   omnisciently; the recorded live replay loads and scrubs to both ends.
4. **WASM UI, spectate first.** Board renderer + HUD against `State` pushes —
   watching live bot games is read-only and derisks all rendering. Then play mode
   (input), then the replay viewer with scrubbing and annotations.
5. **Research-loop polish.** Train insets, ticket hover with path suggestion,
   sidebar ticket chooser, replay keyboard/perspective/jump/annotations,
   collapsed replay folders, tournament explorer with comparison view, and the
   in-UI tournament launcher (runner subprocess). Verify: engine `ticket_path`
   unit test; scripted-client tests for annotation persistence and a launched
   tournament running to a listed summary; a Playwright smoke drive of every
   new UI surface.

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

## Notes for polish

Milestone 5 absorbed the earlier list (ticket hover + path suggestion, train
insets, replay keyboard/perspective/annotations, collapsed replay folders,
tournament explorer + launcher). Still open:

 * "Bent" paths for the USA map — pure map-data work, the format already
   supports polylines. Low priority; it renders OK straight.