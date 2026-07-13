# Papermech — Design Spec

**Date:** 2026-07-12
**Status:** Approved design, pre-implementation

## What it is

A browser-based 4-player mech arena shooter — Quake-like speed and agility applied to multi-part mechs with Armored Core-style part-level customization, rendered in PS1-or-simpler low-poly 3D. One always-live arena, endless deathmatch: players join at any time, build a mech in the garage, fight, die, rebuild, respawn.

It is a demonstration piece for two library families:

- **paper\*** (TypeScript, from npm): `paperdoll` (bodies as containment graphs), `paperfold` (patches — change as a value), `papermold` (structural conformance profiles), `paperchain` (relations; not used in v1).
- **bogkit** (Rust, path dependency on the sibling checkout): `fold` (incremental materialized views) powers the server's scoreboard/kill-feed/stats. `anny`/`ese` are deferred to v2.

The design thesis is papermold's own relay, applied to an FPS: **the server counts → paperfold reifies → papermold judges.** Hit points are plain server-side numbers; when a threshold crosses, a structural fact is emitted; every client applies the same deterministic paperfold patch; game-significant states (legless, disarmed, dead) are papermold conformance flips, not scripted flags.

## Repo layout

Location: `/Users/edouard/Developer/papermech` (sibling of `untitled folder`).

```
papermech/
├── server/                  # Rust crate, own cargo project (NOT in bogkit's workspace)
│   ├── Cargo.toml           # fold = { path = "../../untitled folder/bogkit/fold" }
│   └── src/
│       ├── main.rs          # axum ws wiring, tick loop — no rules
│       ├── model.rs         # facts, wire types, constants — no logic
│       ├── parts.rs         # part catalog: costs, HP, stats derivation from body JSON
│       ├── sim.rs           # 20 Hz simulation: kinematics, hit resolution, part HP
│       └── engine.rs        # fold pipeline over combat facts; game orchestration
├── client/                  # Vite + TypeScript + three.js
│   ├── index.html
│   └── src/
│       ├── protocol.ts      # wire types, mirrors model.rs
│       ├── mech.ts          # paperdoll body construction (garage logic)
│       ├── damage.ts        # damage-event → deterministic paperfold patch
│       ├── profiles.ts      # papermold judgments: deployable/mobile/armed/alive
│       ├── mesh.ts          # body document → three.js flat-shaded geometry
│       ├── garage.ts        # garage UI (chassis/weapons/armor within budget)
│       ├── game.ts          # render loop, input capture, snapshot interpolation
│       └── net.ts           # websocket glue
└── docs/superpowers/specs/  # this document
```

**Division of authority:** the server is authoritative over movement, physics, hit resolution, part HP, and all numeric rules; it stores each mech body as opaque JSON and derives stats/hitboxes by walking it. The client owns all paper\* structure: garage builds are paperdoll documents, damage events become paperfold patches, statuses are papermold judgments. Bodies stay consistent across clients because patches are deterministic functions of broadcast events. paper\* laws are enforced client-side only; the server enforces a numeric mirror (acceptable for a friendly demo).

## The mech

A mech is a paperdoll body. Root vessel `core` (cockpit); core destruction is death. Chassis choice determines locomotion vessels ported below the core; two weapon hardpoint ports sit above; armor plate elements may be added inside chassis vessels, adding HP to their containing vessel.

### Chassis

| Chassis | Locomotion vessels | Top speed | Traits | Degradation |
|---|---|---|---|---|
| Biped | `leg-l`, `leg-r` | 10 u/s | full strafe, boost-dash | 1 leg: half speed, no dash. 0 legs: crawl 1 u/s, turret-only |
| Quad | `leg-fl`,`leg-fr`,`leg-bl`,`leg-br` | 7 u/s | no aim bob (stable) | speed scales with legs remaining; mobile until 0 legs |
| Tracked | `treads` | 5 u/s | heaviest armor budget, no dash | full speed until treads destroyed, then immobile |

### Weapons (one per hardpoint, max 2)

| Weapon | Type | Profile |
|---|---|---|
| `cannon` | hitscan | high damage, slow refire |
| `mg` | hitscan | rapid, low damage, armor-stripper |
| `rocket` | slow projectile | splash damages multiple vessels at reduced damage — the anti-quad/anti-tank tool |

### Garage budget

Flat budget of **1000 points** per build, spent on chassis, weapons, and armor plates. Exact part prices and HP values are tuned during implementation; they live in one table (`parts.rs`, mirrored in `mech.ts`). Legality is judged two ways: papermold profile `deployable` (has core, ≥1 locomotion vessel, ≤2 weapons — structure only) on the client, and numeric checks (budget, part counts) on the server, which is final.

## Damage relay

1. **Server counts.** Shots resolve server-side against per-vessel AABB hitboxes derived from body structure. Vessel HP decrements. High-frequency plain numbers; no structural churn.
2. **Paperfold reifies.** At vessel HP = 0 the server emits a `PartDestroyed` fact. Every client maps the fact to the same deterministic patch: delete the vessel (a severed arm takes its mounted weapon with it, structurally); for core destruction, insert `{kind:"status", type:"dead"}`. Clients record patch history per mech — killcam-by-`invertPatch` is a v1 stretch goal (data captured, UI later).
3. **Papermold judges.** After each patch, clients re-judge `mobile`, `armed`, `alive`, and chassis-specific `crippled` profiles. HUD states ("LEG DESTROYED — MOBILITY IMPAIRED") are conformance flips. The server mirrors the same judgments numerically (legs remaining → speed multiplier), so gameplay never depends on TypeScript running.

## Server

Wiring follows bogkit's chat example: websocket clients → `std::sync::mpsc` → one ingest thread that owns the fold `Stream` → `tokio::sync::watch` broadcast. Two loops:

- **Sim tick, 20 Hz** (ephemeral state, not in fold): integrate simple kinematics (position, yaw, aim pitch, velocity) on a flat arena with static obstacle AABBs; resolve hitscan rays and rocket projectiles against per-vessel AABBs; decrement HP. Broadcast a compact `Snapshot` (poses + vessel-HP summaries) every tick; clients interpolate ~100 ms behind.
- **Fold pipeline** (durable facts): `Damage{shooter, victim, vessel, amount}`, `PartDestroyed{victim, vessel, by}`, `Kill{killer, victim}`, `Spawn`/`Despawn`. Materialized views: scoreboard (kills/deaths), damage-dealt table, part-loss leaderboard, kill feed (recent bag). Views ship as a `GameState` message on change — the scoreboard is never recomputed, only repaired incrementally.

### Wire protocol

Client → server (JSON per ws text message):

- `join{name, body}` — full paperdoll body JSON. Server validates numerically (budget, counts), derives stats + hitboxes.
- `input{seq, throttle, strafe, turn, aim, dash, fire: [bool, bool]}` — sent at client frame rate; server consumes latest per tick.
- `respawn{body}` — after death; garage again.

Server → client:

- `snapshot` at 20 Hz (poses, vessel HP summaries).
- `event` — facts, for patch application and effects.
- `gamestate` — fold views, on change.

Player cap 4; a 5th connection receives spectator snapshots only. Disconnect emits `Despawn` and frees the slot. Malformed messages are dropped.

## Rendering

No modeled assets. `mesh.ts` compiles the paperdoll document into per-vessel low-poly assemblies (jointed legs, pauldrons, sensor heads, per-kind weapon builds), each contained inside its vessel hitbox, positioned by walking ports (`deriveLayout` seeds topology; a small per-chassis placement table maps it to 3D offsets). When a patch deletes a vessel the mesh rebuild is automatic and visibly correct — the arm is simply gone; a quad missing legs lists cosmetically to one side.

Aesthetic: `MeshLambertMaterial` with `flatShading`, low vertex counts, low-resolution render target upscaled for PS1 pixel crunch, distance fog, one directional light, no textures, no shadows. Arena: flat ~120×120 u ground plane, a handful of box obstacles and ramps, colored boundary walls. First-person camera at core height, the two weapon boxes visible at the screen edges.

## Error handling

- Server rejects overbudget/malformed bodies at `join`/`respawn` with a reason string; the client pre-validates with papermold so rejection is rare.
- The ingest thread is the single writer to the fold stream.
- Network hiccups: clients render from the last interpolation buffer; the ws reconnects and re-joins through the garage.

## Testing

- **Rust:** stat derivation from body JSON per chassis; hit resolution against vessel AABBs; HP threshold → `PartDestroyed`; fold view correctness (scoreboard math, kill feed ordering); budget validation.
- **Vitest:** garage bodies conform to `deployable`; every damage-event kind maps to a lawful patch (apply → kernel-valid body; apply-then-invert → identity); profile flips (biped at 0 legs fails `mobile`; quad at 0 legs fails `mobile`); mesh compiler handles every legal body and every post-damage body without error.
- **Playtest:** two browser windows plus a scripted ws bot for a third player.

## Out of scope for v1

- ese/anny semantic sensor panel (v2).
- Killcam/replay UI (patch history is captured in v1; UI later).
- Field scavenging / mid-match grafting.
- paperchain relations (candidate v2: tether/grapple weapons).
- Sound, mobile controls, matchmaking, auth, persistence across server restarts.

## Addendum (2026-07-12): Salvage system + Tab equipment menu

Approved scope: weapons + armor plates are salvageable; legs/chassis stay
garage-only. Pickup flow: an on-screen toast when salvage is in range; all
equipping happens in the Tab menu.

- **Drops (server):** a destroyed arm vessel drops its weapon; a destroyed
  vessel drops its armor plates; a kill drops everything remaining on the
  wreck. `DroppedPart{id, kind, pos}` entities live ~45 s and ship in
  snapshots. Weapon slots become positional (`[Option<WeaponKind>; 2]`,
  slot 0 = arm-l, slot 1 = arm-r) — this also fixes a latent bug where a
  right-arm-only mech's fire slot disagreed between client and server.
- **Pickup rule:** mech alive and within the 3×3 zone (Chebyshev distance
  ≤ 4.5 u in x/z). `salvage{part_id, target}` wire command; server validates
  and emits a `Salvaged{player, part_id, kind, vessel}` fact. Salvage
  ignores the garage budget by design.
- **Attach rules:** weapon → an arm slot whose vessel is not currently alive
  (never built, or severed — salvaging re-grows the arm with the new gun);
  plate → any living vessel under the 4-plate cap (+50 HP).
- **Client relay:** `Salvaged` maps to a deterministic paperfold patch
  (insertVessel + port + weapon element via diffBodies; or insertElement for
  plates). papermold re-judges — a re-armed mech's DISARMED flips off.
- **paperchain:** dropped parts and mechs form a scene; `salvageable-by`
  relations (law `fromMax: 1` — one claimant per part) drive the in-range
  list and are protocol-validated in tests.
- **Tab menu:** toggles an equipment overlay (game keeps running; pointer
  lock released). Left: the player's live paperdoll rendered as a 2D diagram
  from paperdoll's own `deriveLayout` — vessels at derived positions, port
  connections as lines, per-vessel HP and contained elements. Right:
  salvage-in-range list with legal equip targets.

## Addendum (2026-07-12): Destructible voxel terrain

Approved scope: a subset of the city is destructible, riding the same
server-counts → paperfold-reifies → papermold-judges relay as mech damage.

- **Which structures:** every CITY entry with half-height `hy <= 9` (14
  lower/mid buildings plus the three catwalks) voxelizes; the tall towers
  stay static AABBs (perf + gameplay anchors). The predicate is shared, so
  both sides derive the split from the one authored CITY table — structure
  ids are `bldg-{index into CITY}`.
- **Voxel grid (server `sim.rs`):** per-axis cell count `ceil(extent / 2u)`
  (min 1), cell size `extent / count`; each voxel carries 60 HP. Voxel ids
  are `vx-{i}-{j}-{k}` from grid coords. Hitscan, lasers and rocket direct
  hits deal full weapon damage to the struck voxel; rocket splash deals
  splash damage to every live voxel within the blast radius (structure
  bounds rejected first; rays likewise test a structure's voxels only after
  a cheap bounding-AABB reject). A voxel at 0 HP is removed from movement
  rejection, `ground_y` (destroyed catwalks drop you through), and ray
  occlusion, and emits `TerrainDestroyed{event_id, structure, voxel, by,
  at_ms}` — externally tagged like every fact, flowing through the same
  fold Bag and `event` broadcast. No new fold view: scoreboard semantics
  are unchanged.
- **Wire protocol addition:** a new server → client message, sent once per
  connection immediately after `welcome`:
  `{"type":"terrain","structures":[{id, dims: [nx,ny,nz], missing: ["vx-…"]}]}`
  — initial voxel state for late joiners; `terrain_destroyed` facts keep
  clients in sync afterwards.
- **Client relay (`terrain.ts`):** each destructible structure is ALSO a
  paperdoll body — root vessel `base` plus one portless vessel per voxel (a
  flat body is kernel-valid; tested via `parseDocument`). `TerrainMirror`
  is the terrain sibling of `MechMirror`: `terrain_destroyed` maps to a
  deterministic paperfold `deleteVessel` patch via `diffBodies` (apply +
  invert round-trip tested). papermold judges a per-structure `standing`
  profile (`atLeast n:1` over the voxel vessels); the exported
  `state()` helper reports `intact | breached | destroyed`.
- **Rendering:** one `THREE.InstancedMesh` per destructible structure (one
  instance per voxel); a destroyed voxel's instance is scaled to zero and a
  small debris explosion + smoke puff fires at the voxel center. Static
  towers keep the original single-box rendering.
## Addendum — fold persistence + match chronicle (2026-07-12)

The fold DB moves from a wiped temp path to a durable default
(`server/data/papermech.db`; `MECH_DB` overrides, `MECH_FRESH=1` wipes).
The fact log becomes persistent match memory — "the fact log IS the demo
file" — and event ids continue across restarts via the existing Count offset.

New pieces, all additive (no existing fact variant or pipeline branch touched):

- **`Fact::NameBound { event_id, player, name, at_ms }`** — appended as the
  LAST enum variant (postcard variant-index compat) and emitted on every
  join/respawn. It binds a pilot name to a slot from that point in the log.
- **`GET /career`** — all-time stats per pilot NAME. Computed by a read-time
  walk of the bag (one walk per request, uncached): NameBound facts partition
  each slot's history into name ranges; Kill/Damage/PartDestroyed facts are
  attributed to whichever name held the slot then. Slot reuse cannot leak
  stats between pilots. This deliberately showcases "the log is queryable
  truth" rather than adding invasive per-name pipeline branches.
- **`GET /replay?limit=N`** — the ordered fact log as JSON. Both HTTP routes
  answer through the ingest thread (a `Cmd::Query` with a reply channel keeps
  the fold stream single-owner) and carry `Access-Control-Allow-Origin: *`
  for the vite origin.
- **Match chronicle** (`?replay=1` client mode) — fetches `/replay` and
  renders a scrubbable timeline: kill-feed style events around the cursor +
  per-mech structural state, replayed through the existing
  MechMirror/factToPatch relay onto a default biped stand-in per Spawn
  (original garage builds are not in the facts). The paperdoll SVG diagram is
  extracted from inventory.ts into `client/src/diagram.ts` and shared.
- **Garage CAREER panel** — top-5 rows from `/career`, fetched once per
  garage show, silent on failure.
## Addendum: sensor terminal (2026-07-12)

The Tab overlay gains a SENSOR section — a semantic search over the battle
log, demonstrating bogkit's remaining two crates:

- **ese** embeds each battle-event line ("p2 severed p1's leg-r with
  weapons fire") into a 512-dim static-embedding vector at fact-apply time;
  the model is compiled into the server binary.
- **anny** holds those vectors in an HNSW graph (cosine distance, K=8);
  a `{"type":"sensor","query":...}` wire command embeds the query and
  returns `ServerMsg::Sensor { results: [{line, at_ms, score}] }`, targeted
  to the asking connection.

Damage facts are not indexed (20 Hz spam); Kill/PartDestroyed/Salvaged/
Spawn/Despawn are. The index is server-lifetime-only and re-seeded from the
fold `facts_log` bag on startup, so durability stays fold's job. Empty
index or blank query degrade to an empty result set.

---

## Addendum: deeper environmental destruction (feat/deep-destruction)

Extends the destructible-terrain design with structural consequences. All
server-side, deterministic (no RNG), wire-compatible (no new fact variants —
collapse reuses `TerrainDestroyed`, crush reuses `Damage`, salvage drops are
snapshot state).

1. **Support collapse** — after any voxel destruction in a ground-standing
   structure (`bounds.min.y == 0`), flood-fill support from the bottom layer
   (j == 0) over 6-face adjacency among live voxels
   (`VoxelStructure::unsupported`). Unsupported voxels are zeroed and each
   emits `TerrainDestroyed` with `by` = the shooter whose hit triggered the
   check. Cascade cap: 40 voxels per cascade, highest (largest j) first — a
   demo cap to bound fact bursts; the remainder falls on the next trigger.
   Elevated one-layer catwalk decks (`min.y > 0`) are exempt from collapse.

2. **Falling-debris crush** — each fallen voxel deals 25 to every alive mech
   with |dx| ≤ 1.4 and |dz| ≤ 1.4 of its center and pos.y below the voxel's
   bottom; per-mech total capped at 100 per cascade; applied to the mech's
   topmost vessel (stomp targeting) via the normal `apply_damage` path,
   attributed to the triggering shooter.

3. **Terrain salvage cadence** — each structure counts lifetime destroyed
   voxels (`destroyed` field, server-only); every 6th loss drops a part at
   the voxel's ground position through `drop_part`, cycling
   plate → ammo crate → plate → battery. No RNG.

4. **Broader destructibility** — `DESTRUCTIBLE_MAX_HY` 9.0 → 14.0; largest
   resulting grid is 5×14×5 = 350 voxels (< ~900 budget), so 2u cells remain
   uniform and no per-structure cell sizing was needed.

5. **Client** — `groupTerrainFacts` batches one event message's terrain facts
   per structure; a ≥2-voxel burst renders as falling debris
   (`Fx.debrisFall`: ~0.7s gravity tween, smoke on ground impact), ≥8 voxels
   (`CASCADE_FEED_MIN`) adds the "part of bldg-N collapsed" feed line. The
   TerrainMirror/papermold relay is unchanged: every removal is still an
   ordinary `TerrainDestroyed` fact.
