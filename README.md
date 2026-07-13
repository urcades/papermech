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

Requires the bogkit checkout as a sibling: `../untitled folder/bogkit`
(the server depends on `fold` by path).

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

- `GET /career` — all-time stats per pilot **name** (not slot), computed by a
  read-time walk of the log: `NameBound` facts partition slot history into
  name ranges, so a slot reused by another pilot never leaks kills. JSON,
  sorted by kills. Nothing cached — the log is the queryable truth.
- `GET /replay?limit=N` — the full ordered fact log as JSON.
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
menu · click canvas to lock pointer.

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

## Destructible terrain

The lower/mid buildings and all three catwalks are destructible; the
tallest towers are permanent gameplay anchors. Destructible structures
voxelize on a ~2u grid (60 HP per voxel). Hitscan, lasers and rockets
(direct + splash) chew through them; a voxel at 0 HP stops blocking
movement, ground support and rays — shoot a hole in a wall and walk
through it, blow out a catwalk under an enemy and they fall.

Terrain rides the same relay as mech damage: the server counts voxel HP
and emits `TerrainDestroyed` facts through the fold stream; each client
mirrors every structure as a flat paperdoll body (one vessel per voxel)
and derives the same deterministic paperfold `deleteVessel` patch
(`terrain.ts`); papermold judges a per-structure `standing` profile —
"intact / breached / destroyed" are conformance flips. Joining clients
get a one-shot `terrain` message (structure ids + dims + missing voxels)
right after `welcome`, then stay in sync on facts alone.
## Sensor terminal

The Tab overlay carries a **SENSOR** section: type a natural-language query
("who lost a leg", "kill confirmed") and the server returns the most
semantically relevant battle events. Every noteworthy fact (kills, severed
parts, salvage, spawns — Damage is skipped as too high-frequency) is
rendered into a human line, embedded with bogkit's **ese** (Embedded Static
Embeddings — the whole model compiles into the binary, no runtime downloads)
and inserted into an **anny** HNSW index under cosine distance. Queries
embed the same way and return the top 8 nearest lines with timestamps and
scores, targeted to the asking connection only. The index is in-memory for
the server's lifetime, re-seeded from the durable fold fact log on restart.
See `server/src/sensor.rs`.
**Death report + killcam scrubber (paperfold as a value):** every patch a
life produces is retained; on death the whole list is folded into ONE net
patch with paperfold `composePatches` and summarized on the garage screen
("lost: arm-l (cannon)", "grafted: mg onto arm-l (salvage)", "status:
DESTROYED"). A scrubber replays the life with `applyPatch` — drag it to
watch your paperdoll diagram lose and regrow parts step by step, each step
captioned from its patch. Change itself, shown to the player as data.

## Tests

```sh
cd server && cargo test    # 81 tests: parts, sim (incl. hyper-burst), engine + fold views, terrain, sensor
npm test                   # 55 tests: garage builds, profiles, patches, mesh, terrain, chronicle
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
