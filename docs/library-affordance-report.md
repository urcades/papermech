# Papermech — Technical Implementation Report
## How bogkit and the paper\* family became game mechanics

**Date:** 2026-07-12 · **Codebase:** `papermech` (Rust server + TypeScript client)
**Libraries:** bogkit (`fold`, `ese`, `anny`) · paper\* (`paperdoll`, `paperfold`, `papermold`, `paperchain`)

The design thesis, adopted from papermold's own README, shaped everything:

> **the server counts → paperfold reifies → papermold judges**

High-frequency game state (HP, positions, ammo, energy) lives as plain numbers on the
server. Whenever a number crosses a threshold that *matters*, the server emits a **fact**;
every client maps that fact to the **same deterministic structural patch**; and every
game-meaningful condition is a **conformance judgment** over the resulting structure.
The wire never carries structure — only facts — yet every client's structural model
converges, because patches are pure functions of facts.

---

## Part I — bogkit

### fold: the fact log is the game's memory, and retraction is a game mechanic

Every combat event is one variant of a single `Fact` enum (`Damage`, `PartDestroyed`,
`Kill`, `Spawn`, `Despawn`, `Salvaged`, `TerrainDestroyed`, `NameBound`, `Ejected`,
`PartRestored`) flowing through one fold `Stream` owned by a single ingest thread
(`engine.rs`). The pipeline fans out to parallel materialized views, each incrementally
maintained — nothing is ever recomputed:

| Pipeline branch | Mechanic it powers |
|---|---|
| `Bag<Fact>` ("facts_log") | the durable match history; `/replay`; the chronicle UI; sensor re-seeding |
| `KeyBy(player) → Aggregate → Table` ×4 | live scoreboard: kills, deaths, damage dealt, parts severed |
| `Filter(Kill) → ScoreBy(event_id) → Ranked` | the kill feed as an incrementally-maintained top-8 (replaced an O(n) re-sort per broadcast) |
| `Filter(Kill) → Retain(30 s) → KeyBy → Aggregate` | **rampage windows**: "kills in the last 30 s" that *auto-retract* as time passes — DOUBLE KILL / RAMPAGE callouts with zero bookkeeping code. `Retain` runs on the sim clock; quiet ticks commit an empty transaction so streaks decay in real time |
| `Filter(Damage) → Histogram + Stats` | `/analytics`: p50/p90/p99 damage quantiles and variance, retraction-safe |
| `Multimap<killer, victim>` | nemesis tracking: "killed by X — 3rd time" obituaries, O(prefix) reads |
| `KeyedStream<name, CareerProfile>` | cross-restart career stats keyed by pilot *name* (slots are reused; `NameBound` facts partition slot history), verified against a read-time log-walk oracle |
| `Count` | monotonic event-id continuation across server restarts |

Three fold affordances turned out to be *mechanics* rather than infrastructure:

1. **Durability**: the DB is never wiped (`server/data/`, `MECH_FRESH=1` to reset).
   `/replay` serializes the bag — the fact log literally *is* the demo file. The
   `?replay=1` chronicle replays it through the client's patch relay to reconstruct
   every mech's structural history, scrubbing a whole match.

2. **Retraction** — the headline. **Repair depots** (`engine::depot_step`) heal by
   calling `tx.remove(&damage_fact)` on the durable log. The victim's hull returns *and
   every downstream view repairs itself incrementally*: the **attacker's damage-dealt
   score visibly shrinks**, the analytics histogram un-counts the hit, the career table
   corrects. This is deliberately surfaced as gameplay ("the log is corrected truth")
   and pinned by a test asserting a shooter's damage_dealt reaches zero after full
   retraction while the career oracle stays consistent. No conventional engine gets
   this for free; fold's whole design (every operator honors negative deltas) makes an
   *undo-history* mechanic a one-line write.

3. **Single-writer transactionality**: the ingest thread is the only fold writer;
   HTTP queries (`/career`, `/replay`, `/analytics`) are answered by the same thread
   via a query-reply channel, so reads always see one consistent snapshot.

### ese: embeddings as a compile-time asset

`ese` flattens a tokenizer + embedding table into the binary (512-dim). Every noteworthy
fact is rendered to a human line ("p2 severed p1's leg-r with weapons fire") and embedded
**inside the fold pipeline** (`Map(encode_single) → Hnsw` in `sensor.rs`) — so vectors
persist with the index and *nothing is re-embedded on restart*, proven by a
drop-and-reopen test. Embedding at fact-time (≤ a few lines/sec) makes the cost
invisible at 20 Hz.

### anny: semantic recall as an in-fiction instrument

The **sensor terminal** (Tab menu) answers natural-language questions about the match:
"who lost a leg", "who blew up a building". Implementation mirrors bogkit's own `search`
example: `KeyedStream<event_id, line>` fanning to **BM25** (fold's `search::Bm25`) and
**anny HNSW** (via fold's durable, *retractable* `search::Hnsw` terminal), fused with
reciprocal-rank fusion (k = 60) so keyword hits and paraphrase hits both surface.

The crucial move was tying it to **dismemberment**: the sensor is diegetic equipment.
Shoot a mech's head off and its pilot's sensor queries degrade to two results behind a
`[SENSORS DEGRADED]` banner — an information-warfare consequence for a precision shot,
implemented as a three-line gate over the same index.

---

## Part II — the paper\* family

### paperdoll: the mech is a document

A mech is a `Body`: vessels (`core`, `head`, `pack`, arms, legs, `shield-gen`,
`fuel-tank`) joined by ports, containing elements (weapons, armor plates, power/battery
modules, a crew element). Consequences that fell out of the representation:

- **The 4-port law shaped the mech.** paperdoll allows one port per side (top/right/
  bottom/left). A torso can't host two arms + legs + head directly, which forced
  structural hub vessels (`hips`, `rear`) and the `head → pack` mounting chain — and
  those hubs then became visible pelvis assemblies in the renderer. A protocol
  constraint became silhouette design.
- **Geometry from structure**: `mesh.ts` compiles the document into per-vessel
  assemblies placed inside the (server-mirrored) hitbox envelopes; the Tab menu and
  chronicle render the *same document* as a 2-D diagram via paperdoll's own
  `deriveLayout`. When a vessel disappears from the body, it disappears from the world,
  the diagram, and the hitboxes simultaneously — dismemberment is never cosmetic.
- **Embedded bodies**: every core contains a crew element whose `ContainedElement.body`
  is a two-vessel body (`pilot` ⇄ `life-support`). That document becomes literal in the
  **ejection** mechanic: the pilot steps out as a 1-HP entity and sprints for a garage
  pad while its uncrewed husk stands where it was left.
- The server never runs paperdoll. It walks the body as opaque JSON (`parts.rs`),
  deriving HP pools, weapon slots, energy capacity, and hitboxes by vessel *name* —
  a numeric mirror that keeps gameplay authority in Rust while structure stays in TS.

### paperfold: change as a value

Every structural change in the game is a patch, and every patch source is a fact:

| Fact | Deterministic patch (client `damage.ts`) |
|---|---|
| `PartDestroyed` | `deleteVessel` via `diffBodies` (a severed arm takes its weapon; dangling ports cleaned) |
| `Kill` | `insertElement` of a `status/dead` element into the core |
| `Salvaged` (weapon) | growth patch: re-grow the arm vessel around the scavenged gun |
| `Salvaged` (battery) | `insertElement` of a structural battery module |
| `Ejected` | `removeElement` of the crew element — the husk is structurally uncrewed |
| `PartRestored` | **`invertPatch` of the recorded destruction patch** — the limb un-deletes |
| `TerrainDestroyed` | `deleteVessel` on the *building's* body (terrain uses the identical relay) |

The patch algebra is load-bearing gameplay:

- **`invertPatch`**: repair depots re-grow severed limbs by running each limb's own
  destruction record backwards (with a reconstruction fallback for late-joining
  observers). Inversion isn't a demo — it's how healing works.
- **`composePatches`**: the death screen folds a life's entire patch history into one
  net diff and narrates it ("lost: arm-l (cannon) · grafted: mg · pilot lost"), with a
  killcam scrubber stepping through every intermediate body (each verified
  kernel-valid in tests).
- **Determinism as netcode**: patches never cross the wire. Facts do, and every client
  derives identical structure — the mirror (`MechMirror`) plus per-vessel patch
  bookkeeping (`severedAt`) is the entire client-side state machine.

### papermold: game states are judgments, not flags

The client holds one profile document; every HUD condition is `conforms(body, …)`:
`deployable` (garage gate), `alive`, `mobile-{chassis}`, `armed`, `sensing` (head),
`flight-capable` (pack), `crewed`. "SENSORS OFFLINE", "DISARMED", "UNCREWED" are
conformance flips, re-judged after each patch — never set by event handlers.

- **`ConformsToDemand`** recursion judges the *embedded pilot body* inside the core:
  `crewed` requires the crew element's body to itself conform to `viable-pilot`.
- Destructible buildings get a `standing` profile (`atLeast n:1` voxel), driving
  "bldg-N leveled" feed lines.
- papermold's **data-opacity** (no clause can read `data`) is the discipline that
  enforced the whole architecture: HP can't be judged, so every judgeable state had to
  be *reified into structure first* — which is exactly why the fact→patch relay exists.

### paperchain: relations with laws

Salvage claims are a scene: dropped parts and mechs as bodies, `salvageable-by`
relations (declared `fromMax: 1`, `irreflexive`) added for parts inside a pilot's 3×3
zone. The in-range list in the Tab menu is read off the validated scene, and the
"one claimant per part" rule is a *protocol law* checked by `validateScene` — tested by
showing a doubly-claimed part is protocol-invalid. (The scene layer — paperfold v2
scene patches, papermold scene profiles — remains the largest untapped surface, mapped
for teams/objectives work.)

---

## Part III — what the pairing bought

The two families interlock at the fact boundary and cover each other's blind spots:

- **fold remembers; paper\* means.** The fact log gives permanence, incremental views,
  and reversibility; the paper\* relay gives those facts *structural consequences* that
  every client can re-derive, render, judge, summarize, and invert.
- **Retraction + inversion compose into one mechanic**: a repair depot simultaneously
  `tx.remove`s hull damage from history (fold) and `invertPatch`es severed limbs back
  into existence (paperfold) — two different libraries' undo primitives presented to
  the player as a single repair bay.
- **Search closes the loop**: ese+anny make the fact log *queryable in natural
  language from inside the game*, and dismemberment (paper\* structure) gates the
  quality of the answers.

Final scale, for reference: 10 fact variants; ~12 materialized views; 123 server +
86 client tests; three HTTP endpoints (`/career`, `/replay`, `/analytics`) served from
the fold snapshot; every mechanic in the game traceable to a library primitive.
