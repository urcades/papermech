# papermech

A 4-player browser mech arena shooter — Quake speed applied to multi-part mechs
with Armored Core-style part customization, in PS1-grade low-poly 3D.

It is a demonstration of two library families doing exactly what they were
designed for:

- **paper\*** (TypeScript): mechs are [paperdoll](https://github.com/urcades/paperdoll)
  containment graphs; damage is **paperfold** patches; "alive / legless /
  disarmed" are **papermold** conformance judgments, not scripted flags;
  salvage claims are **paperchain** relations with declared laws.
- **bogkit** (Rust): the server's scoreboard, damage tables, and kill feed are
  **fold** incrementally-materialized views over a stream of combat facts —
  repaired, never recomputed.

The design thesis is papermold's own relay, applied to an FPS:
**the server counts → paperfold reifies → papermold judges.**
Vessel HP is a plain number server-side; when it crosses zero the server emits
a `PartDestroyed` fact; every client derives the same deterministic paperfold
patch (the severed arm takes its weapon with it, structurally); papermold
profiles flip and the HUD warns "MOBILITY LOST". The mesh is compiled from the
body document, so the arm is *visibly gone* — no animation work required.

## Run it

The bogkit crates (`fold`, `ese`, `anny`) are pinned git dependencies on
[flowercomputers/bogkit](https://github.com/flowercomputers/bogkit) — no local
checkout needed.

```sh
# terminal 1 — authoritative server (Rust, 20 Hz sim + fold views)
cd server && cargo run                # MECH_PORT=3210 cargo run for another port

# terminal 2 — client (Vite + three.js)
npm install
npm run dev                           # open http://localhost:5173
```

If the server is not on port 3000, open `http://localhost:5173/?server=<port>`.

### Persistence

The fold DB is durable by default at `server/data/papermech.db` — facts and
views survive restarts, and event ids continue where the last run stopped.

- `MECH_DB=<path>` — put the DB somewhere else
- `MECH_FRESH=1` — wipe on boot for a clean arena

Because the fact log is durable, it doubles as the match's demo file:

- `GET /career` — all-time stats per pilot **name** (not slot), served from a
  durable fold `KeyedStream<name, CareerProfile>` updated incrementally as
  facts apply (the engine resolves slot→name with the live `NameBound`
  binding, so a slot reused by another pilot never leaks kills). Each row
  also carries a `nemesis`: the name that has killed this pilot the most.
  The old read-time log walk survives as the test oracle proving the
  incremental store equals it, slot reuse included. JSON, sorted by kills.
- `GET /replay?limit=N` — the full ordered fact log as JSON. **Note:** the
  log is *corrected truth* — repair depots RETRACT Damage facts (see
  “Repair depots”), so `/replay` and the chronicle lose those events. That
  is the design, not a bug: repaired damage never happened.
- `GET /analytics` — the damage-per-shot distribution, maintained
  incrementally by fold sinks (a `Histogram` over `Damage.amount` plus
  running `Stats` moments): shot count, mean, stddev, p50/p90/p99. JSON,
  CORS-open like `/career`.
- `http://localhost:5173/?replay=1` (`&server=<port>` as usual) — the **match
  chronicle**: instead of joining, the client fetches `/replay` and renders a
  scrubbable timeline — the event feed around the cursor plus each mech's
  structural state at that point, replayed through the same
  MechMirror/paperfold relay onto a default biped stand-in per spawn. A
  chronicle of structural history, not a 3D replay.

The garage overlay also shows a top-5 all-time CAREER table from `/career`.

**Name hygiene & residual risk:** join names are sanitized server-side
(trimmed, whitespace collapsed, control characters stripped, capped at 24
chars; empty becomes "pilot"), and a name already in use by another live
connection this session gets a "-2"/"-3" suffix. This only prevents
*accidental* same-session collisions — there is no authentication, so
anyone can still claim a name used in a *previous* session and inherit
(or poison) that pilot's all-time career. Full identity is out of scope.

Up to 4 pilots; open more browser windows to join. A scripted bot pilot for
playtesting:

```sh
node tools/bot.mjs razor cannon      # MECH_PORT=3210 node tools/bot.mjs ...
node tools/bot.mjs bruiser mg
```

## Controls

WASD move · mouse aim (or Q/E to turn) · click to fire · 1/2 to switch weapons · shift boost-dash
(intact bipeds dash hard, intact quads dash softer) · **double-tap W/A/S/D
hyper-burst** (any chassis; 25 energy, 0.9s cooldown) · Tab equipment/salvage
menu · **hold X for 0.5s to EJECT** · click canvas to lock pointer.

## The game

- **Budget:** 1000 pts per build. Chassis (biped 300 / quad 350 / tracked 350),
  weapons (see table below, max 2), armor plates (50 pts,
  +50 HP on the vessel that carries them, max 4 per vessel).
- **Chassis matter structurally:** bipeds are fast and can dash (impulse 30)
  until they lose a leg; quads degrade gracefully leg by leg and keep a softer
  dash (impulse 22) while all four legs stand; tracked mechs run at full speed
  until the treads pop, then crawl at 1.0 u/s (slower than a legless biped's
  1.5 — but never a total brick).
- **Damage is at part level.** Shoot the legs off a biped and it crawls.
  Shoot an arm off and the weapon goes with it. Core destruction is death —
  back to the garage, rebuild, redeploy. Endless deathmatch; join any time.

## Pilot ejection

Every mech's core has always *contained* the pilot as structure (a crew
element embedding its own paperdoll body — see "crewed" in profiles.ts).
Ejection makes that pilot playable, as a last-ditch survival option:

- **Hold X for 0.5s** (an "EJECTING…" HUD hint tracks the hold) to punch
  out. The server emits an `Ejected` fact; every client derives the same
  paperfold `removeElement` patch — the crew element leaves the core, the
  papermold "crewed" profile flips false, and the HUD reads **UNCREWED**.
- **The mech becomes a HUSK:** it accepts no input and fires nothing, but
  keeps its hitboxes and remaining vessel HP. Demolishing a husk's core
  sheds all its salvage and logs `PartDestroyed(core)` — but it is
  demolition, **not a kill**: the pilot already left, so no Kill fact and
  no death on the scoreboard.
- **The pilot is on foot:** 9 u/s, can jump (impulse 8), no jets, no dash,
  no fire, one tiny 0.5×1.2×0.5 hitbox — and **any** damage (hitscan,
  splash, blade, stomp proximity) kills instantly, a real Kill for the
  shooter and a real death for you. A live mech walking within 1.5u
  simply crushes you. On-foot pilots render as tiny humanoids — the
  scale gag against 4u mechs is the point.
- **Garage pads:** the four spawn corners are glowing re-mech pads. Reach
  within 4u of any pad and the server sends `PilotDocked`; the garage
  opens ("PILOT RECOVERED — rebuild") and your next deploy lands a fresh
  mech — fresh pilot included — at *that* pad's corner.

**Persistence note:** `Ejected` is appended at the very END of the frozen
`Fact` enum, so fact logs written by this build decode older facts fine —
but a DB containing `Ejected` facts is unreadable by older builds. When
downgrading (or if a stored DB fails to decode), wipe with `MECH_FRESH=1`.

## Movement & energy

Space jumps (bipeds and quads); double-tap-and-hold space fires the
thrusters — and any single tap while already airborne lights them too
(drop off a ledge, tap space to soften the landing). Burning the battery
to zero cuts the jets: you fall, and they will not relight until the
battery recovers AND you release the trigger (the EN bar shows red while
locked out). Hard landings (fast falls) stomp any mech underneath for
impact-scaled damage. Everything — jets, blade swings, laser charging, the aegis
bubble — drains **one shared battery** that regenerates constantly
(AC6-stamina style; boosting while charging a laser drains it doubly fast).
Garage **power modules** add +50 max energy each but cost 100 pts and
0.5 u/s of top speed. Salvaged **battery packs** carry the same -0.5 u/s
weight penalty when installed — they're the same heavy hardware, so free
mid-match batteries no longer strictly dominate the garage module.
Airborne mechs clear low cover and can land on obstacle tops.

### Hyper-burst

Double-tap any movement key (two keydowns of the same W/A/S/D within
250 ms; key auto-repeat doesn't count) for a violent horizontal burst:
a 4.2x-top-speed impulse in your current movement direction (facing if
you're standing still), decaying over ~0.3-0.4 s. Any chassis, works
airborne (horizontal only), costs 25 energy from the shared battery,
0.9 s cooldown. The double-tap edge is latched server-side (like jump)
so a single 60 Hz input packet can't lose it between 20 Hz sim ticks,
and the burst uses the normal movement integration — walls stop it.

## Dismemberment targets

Every frame carries two soft precision targets beyond arms and legs, both
severable paperdoll vessels with real consequences. The server **requires**
both vessels at deploy time (`derive_spec` rejects bodies missing a head or
pack), so a hand-rolled client can't dodge blinding or grounding by simply
omitting them:

- **head** (80 HP): shoot it off and the victim's fire develops a
  deterministic aim sway — "SENSORS OFFLINE" on their HUD.
- **pack** (100 HP): the thrusters. Destroy it and the mech cannot fly at
  all (jumping still works — legs are legs). The wreckage drops a battery.

## Body-depth subsystems

Two optional pack-mounted vessels (garage toggles, max 1 each) plus a pilot
in every core:

- **shield generator** (250 pt, vessel `shield-gen`, 80 HP, ported off
  `pack.left`): grants a Halo-style **overshield** — a 100-point pool that
  absorbs ALL incoming damage before hull (partial absorbs pass the leftover
  through). It regenerates at 20/s, but only after 4 s without taking any
  damage. Destroy the generator vessel and the pool vanishes instantly (the
  wreckage drops a battery). Aegis still trumps: while the bubble is up,
  nothing lands and the overshield doesn't tick. HUD shows a blue-white OS
  bar above EN; remote mechs shimmer faintly while their pool is above 30%.
- **fuel tank** (150 pt, vessel `fuel-tank`, 120 HP, ported off `pack.top` —
  paperdoll's derived layout collides `pack.bottom` with `arm-l`, so the
  tank rides topside): while alive it feeds the jets, cutting jet drain to
  ×0.6. Below half HP it **leaks**: the battery bleeds 4/s and the client
  drips dark-green fuel. Any further damage to a leaking tank **detonates**
  it — the tank is destroyed (normal `PartDestroyed` flow) and deterministic
  bonus damage hits your own core (60) and pack (30), credited to the
  shooter. The tank drops nothing; it exploded.
- **pilot** (free, mandatory): every core contains a crew element **with an
  embedded paperdoll body** (`ContainedElement.body`) — a `pilot` vessel
  ported to a `life-support` vessel, a complete parseDocument-valid body
  nested inside the mech's. The papermold `crewed` profile uses
  **`ConformsToDemand` (recursive conformance)**: the core must contain a
  crew element whose embedded body conforms, in its own right, to the
  `viable-pilot` profile. The server rejects uncrewed bodies. On death, the
  report notes the pilot's fate: a final blow of 80+ in one hit reads
  "pilot lost"; anything softer, "pilot ejected".

Both subsystems are soft targets: like head and pack they cannot carry
armor plates.

## Weapons

| | cost | class | behavior |
|---|---|---|---|
| mg | 150 | ballistic | hitscan, steady |
| smg | 150 | ballistic | hitscan, very fast, tiny damage |
| burst | 200 | ballistic | 3 physical slugs per pull, 14 dmg each, wide spread — shotgun brawler (90 rounds) |
| cannon | 250 | ballistic | hitscan, heavy, slow |
| rocket | 300 | ballistic | slow projectile, splash |
| blade | 250 | energy | melee arc in front, big damage (25 energy per swing) |
| laser | 350 | energy | hold to charge (drains battery), release to fire; damage scales |
| aegis | 300 | energy | 2.5 s personal bubble that nullifies all damage |

Ballistic weapons carry finite magazines (dry guns click). Energy weapons
never run dry but compete with your jets for battery.

Balance notes (v1.1): blade was a 100-DPS outlier at 200 pts, so it now
costs 250 pts and 25 energy per swing (damage untouched — it's melee);
burst was strictly dominated by the mg, so its slugs hit for 14
(42/volley, 84 DPS burst potential up close) with a wider 0.05-rad spread
and a smaller 90-round magazine; quad dropped to 350 and gained its dash.

## Salvage

Destroyed vessels shed their parts: a severed arm drops its weapon (with
whatever ammo was left in it — looting a dry gun is a real risk) plus an
ammo crate or battery pack matching its class; an armored vessel scatters
its plates; a killed mech's wreck sheds everything left. Ammo crates are
instant-use (refill 40% of both magazines); battery packs mount as
structural core modules (+50 max energy, refill, and -0.5 u/s top speed —
the same weight penalty as a garage power module). Parts lie in the arena for two minutes. Stand in the 3×3
zone around one (a toast appears) and press **Tab** — the equipment menu
shows your mech as a live 2D paperdoll diagram (paperdoll's own
`deriveLayout`) beside the salvage in range. Equipping a weapon onto an
empty or severed hardpoint *re-grows the arm* around the scavenged gun via
a paperfold growth patch; plates bolt onto any vessel under the 4-plate
cap. Salvage deliberately ignores the garage budget — winning fights lets
your mech outgrow what money can buy. The in-range/claim rules are a
paperchain scene: `salvageable-by` relations with a `fromMax: 1` law.

## Repair depots

Three glowing green-cross pads on the mid-lane plazas (`DEPOTS` in
`model.rs`, radius 5, mirrored in the client). Stand on one, take no
damage for **2 s**, and damage **un-happens** — in two escalating stages:

1. **Hull repair = fact retraction (the fold showcase).** Once per second
   the server finds your most recent `Damage` fact *from this life* whose
   vessel still exists and **retracts it**: `tx.remove` on the main fold
   stream, plus the HP given back in the sim (capped at the garage-spec
   base). Every downstream view repairs itself incrementally — the
   *shooter's* `damage_dealt` table drops, the analytics Histogram/Stats
   shrink, the career row is un-counted, the scoreboard follows. Clients
   get a serialize-only `repaired` message for the green sparkle and soft
   chime; the snapshot already carries the climbing HP.
2. **Limb regrowth = patch inversion (the paperfold showcase).** With no
   retractable damage left, one severed vessel regrows every 3 s in
   tactical order (head, pack, arms, legs, then the rest — the fuel tank
   regrows whole, detonation history notwithstanding), emitting a new
   `PartRestored` fact. The client applies paperfold **`invertPatch`** of
   the *recorded destruction patch* — the arm returns carrying the exact
   weapon it structurally left with (plus a quarter magazine server-side),
   and papermold re-judges: SENSORS OFFLINE un-flips as the head regrows.
   Observers who never saw the sever fall back to reconstructing the
   vessel, like the salvage-regrow path.

Taking any damage resets the quiet window and the regrowth cadence.
Depots do nothing for dead mechs and never touch previous lives (each
life's `Spawn` event id fences retraction). They restore neither energy
nor ammo — crates and batteries keep their role.

> **The log is corrected truth.** A retracted `Damage` fact is *gone*:
> `/replay`, the chronicle, and the analytics all forget the event, by
> design. The durable log is not an append-only diary — cheap, exact
> retraction is the whole point of running the state on fold.

Compatibility: `PartRestored` is appended at the very END of the `Fact`
enum (after `NameBound`) so previously stored postcard data still decodes
by variant index; `MECH_FRESH=1` remains the clean-slate escape hatch.

## Destructible terrain

The low **and mid-tier** buildings (half-height ≤ 14, i.e. up to 28u tall)
and all three catwalks are destructible; the tallest towers are permanent
gameplay anchors. Destructible structures voxelize on a ~2u grid (60 HP
per voxel; the largest grid is 5×14×5 = 350 voxels, comfortably under the
~900-voxel budget, so no coarser per-structure cell sizing is needed).
Hitscan, lasers and rockets (direct + splash) chew through them; a voxel
at 0 HP stops blocking movement, ground support and rays — shoot a hole
in a wall and walk through it, blow out a catwalk under an enemy and they
fall.

**Structural collapse.** After any voxel loss in a ground-standing
building, the server flood-fills support from the bottom layer (6-face
adjacency): every remaining voxel not connected to the ground **falls** —
shoot out a building's base and the column above comes down, each fallen
voxel emitting its own `TerrainDestroyed` fact attributed to the shooter
whose hit triggered the check. A single cascade is capped at 40 voxels
(highest-first) — a demo cap to bound fact bursts; overhang beyond the
cap stays until a later hit re-triggers the check. Elevated one-layer
catwalk decks are exempt (they already drop you through holes when shot).

**Falling debris crushes.** Each falling voxel deals 25 crush damage to
any mech directly underneath it (within 1.4u on x/z, below the voxel's
bottom), capped at 100 per mech per cascade, landing on the topmost
vessel (the stomp rule) and attributed to the triggering shooter via
ordinary `Damage` facts. Deterministic — no RNG anywhere in the sim.

**Rubble sheds salvage.** Every 6th voxel destroyed in a structure
(lifetime count, collapse included) drops salvage at that voxel's ground
position on a fixed cycle: plate → ammo crate → plate → battery → repeat.
Same `DroppedPart` machinery as mech wreckage (120s TTL, walk up and
claim it).

Terrain rides the same relay as mech damage: the server counts voxel HP
and emits `TerrainDestroyed` facts through the fold stream; each client
mirrors every structure as a flat paperdoll body (one vessel per voxel)
and derives the same deterministic paperfold `deleteVessel` patch
(`terrain.ts`); papermold judges a per-structure `standing` profile —
"intact / breached / destroyed" are conformance flips. Joining clients
get a one-shot `terrain` message (structure ids + dims + missing voxels)
right after `welcome`, then stay in sync on facts alone. Client-side, a
burst of `TerrainDestroyed` facts for one structure inside a single event
message is recognized as a cascade (`groupTerrainFacts` in `terrain.ts`):
those voxels animate as falling debris (a brief gravity tween, then
ground smoke) instead of exploding in place, and 8+ voxels post
"part of bldg-N collapsed" to the feed.

## Sensor terminal

The Tab overlay carries a **SENSOR** section: type a natural-language query
("who lost a leg", "kill confirmed") and the server returns the most
relevant battle events. Every noteworthy fact (kills, severed parts,
salvage, spawns — Damage is skipped as too high-frequency) is rendered into
a human line and upserted into a **durable fold `KeyedStream`** that fans
out to three incrementally-maintained views: a **BM25** full-text index,
fold's retractable **HNSW** terminal over **ese** embeddings (Embedded
Static Embeddings — the whole model compiles into the binary; the embedding
runs inside the pipeline via `Map`, so vectors persist and nothing is
re-embedded on restart), and an id→line table. Queries run both searches
and fuse them by **reciprocal rank** (RRF, k=60): exact tokens hit BM25,
paraphrases hit the semantic index. Results are targeted to the asking
connection only. The index lives in its own keyspace dir (`<db>.sensor`).
See `server/src/sensor.rs`.

**Blinded sensors:** if your mech was built with a head vessel and it has
been shot off, the sensor terminal degrades — at most 2 results behind a
leading `[SENSORS DEGRADED — head unit destroyed]` line.

## Fold pipeline showcase

Beyond the scoreboard tables, the fact stream fans out to:

- **kill feed** — `Filter(Kill) → ScoreBy(event_id) → Ranked`: gamestate
  reads `top(8)` off a maintained ordered index instead of rescanning and
  resorting the bag every broadcast.
- **rampage window** — `Filter(Kill) → Retain(30 s) → per-killer count`:
  fold's `Retain` retracts each kill as it ages past the horizon, so the
  table always reads "kills in the last 30 s". Surfaced in gamestate as
  `rampage`; the client flashes DOUBLE KILL / TRIPLE KILL / RAMPAGE.
  (Retain's clock only advances on writes, so quiet ticks commit an empty
  transaction about once a second to let windows decay.)
- **match analytics** — `Filter(Damage) → (Histogram, Stats)` behind
  `GET /analytics`.
- **nemesis** — a `Multimap<killer, victim>` relation branch, plus
  `killed_by` counts in the career profile store: `/career` rows carry a
  `nemesis`, and on death the server sends the victim a targeted
  `obituary` message ("killed by X — Nth time"), shown on the garage
  death note.

- **repair depots** — the same stream run in reverse: parking on a pad
  RETRACTS your attackers' recent Damage facts one by one (`tx.remove`),
  and every view above repairs itself incrementally — no recomputation,
  no compensating events. See "Repair depots".

**Reopening older DBs:** new pipeline branches (and the sensor/career side
stores) backfill only from facts applied after they exist — a pre-showcase
DB keeps its log and scoreboard intact, but kill feed/rampage/analytics/
career rows start counting from the upgrade onward.
**Death report + killcam scrubber (paperfold as a value):** every patch a
life produces is retained; on death the whole list is folded into ONE net
patch with paperfold `composePatches` and summarized on the garage screen
("lost: arm-l (cannon)", "grafted: mg onto arm-l (salvage)", "status:
DESTROYED"). A scrubber replays the life with `applyPatch` — drag it to
watch your paperdoll diagram lose and regrow parts step by step, each step
captioned from its patch. Change itself, shown to the player as data.

## Sound & combat tells

All audio is **procedural** — no assets, one lazily-created WebAudio context
(`client/src/audio.ts`), everything synthesized from oscillators and noise
buffers with short envelopes, lowpassed for the PS1 muffle. Distinct voices
for mg/smg ticks, the cannon thump, rocket whoosh + boom, the laser charge
whine (pitch keyed to charge) and zap, blade sweep, aegis chord, jet rumble,
jump/landing thuds (impact-scaled), death crunch, salvage blip, and quiet UI
ticks. Spatialization is cheap and period-correct: gain by 1/distance from
the camera plus a simple stereo pan by horizontal angle. A small **SND**
slider (bottom-right) persists volume in localStorage.

The wire data the HUD already carried now shows on enemy mechs as **combat
tells**: a growing, reddening glow on a charging laser arm (plus the whine,
distance-scaled) — the crucial duel tell; a red flicker and smoke trickle on
a burnt-out thruster pack (`jet_locked` — an enemy that can't fly is an
opportunity); and dim floating nameplates that fade out beyond 60 u.

## Tests

```sh
cd server && cargo test    # 76 tests: parts, sim, engine + fold views, terrain, collapse
npm test                   # 56 tests: garage builds, profiles, patches, mesh, terrain
cd server && cargo test    # 80 tests: parts, sim, engine + fold views, terrain, subsystems
npm test                   # 62 tests: garage builds, profiles, patches, mesh, terrain, crew
cd server && cargo test    # 58 tests: parts, sim, engine + fold views, persistence, career
npm test                   # 41 tests: garage builds, profiles, patches, mesh, chronicle
cd server && cargo test    # 60 tests: parts, sim, engine + fold views, sensor
npm test                   # 34 tests: garage builds, profiles, patches, mesh
cd server && cargo test    # 81 tests: parts, sim (incl. hyper-burst), engine + fold views, terrain, sensor
npm test                   # 55 tests: garage builds, profiles, patches, mesh, terrain, chronicle
cd server && cargo test    # 79 tests: parts, sim, engine + fold views, sensor, career
npm test                   # 55 tests: garage builds, profiles, patches, mesh, chronicle
cd server && cargo test    # 115 tests: + pilot ejection (husks, on-foot pilots, pads)
npm test                   # 78 tests: + eject relay (removeElement patch, UNCREWED)

cd server && cargo test    # 111 tests: + depot retraction, regrowth order, interruption
npm test                   # 79 tests: + part_restored inversion, fallback, papermold un-flips
```

## Layout

- `server/src/model.rs` — shapes and constants only
- `server/src/parts.rs` — body JSON → stats/HP/budget (pure)
- `server/src/sim.rs` — 20 Hz world: movement, hitboxes, weapons (pure)
- `server/src/engine.rs` — fold pipeline + orchestration (no I/O)
- `server/src/sensor.rs` — semantic battle-log search (ese + anny)
- `server/src/main.rs` — axum websocket wiring only
- `client/src/{mech,profiles,damage,terrain,mesh}.ts` — the paper\* core (all tested)
- `client/src/{garage,game,net}.ts` — DOM/three.js glue

Design docs: `docs/superpowers/specs/`, implementation plan: `docs/superpowers/plans/`.

## v2 sketches (deliberately out of scope)

Killcam by `invertPatch` over the recorded patch history (data already
captured), ese+anny semantic battle-log recall, paperchain tether weapons,
scavenging severed parts off the arena floor.
