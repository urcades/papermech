# Papermech Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A playable 4-player browser mech arena shooter (endless deathmatch, join anytime) where mechs are paperdoll bodies, damage is paperfold patches, statuses are papermold judgments, and the server's scoreboard/kill-feed are fold materialized views.

**Architecture:** Authoritative Rust server (axum ws + fold, wired like bogkit's `examples/chat`): ws clients → `std::sync::mpsc<Cmd>` → one ingest thread owning the sim + fold `Stream` → `tokio::sync::watch` broadcasts. A 20 Hz timer feeds `Cmd::Tick` into the same mpsc. The TS client (Vite + three.js) owns all paper\* logic and renders procedural low-poly meshes compiled from body documents. Spec: `docs/superpowers/specs/2026-07-12-papermech-design.md` (single source of truth for rules).

**Tech Stack:** Rust 2024 (fold via path dep `../../untitled folder/bogkit/fold`, axum 0.8 `ws`, tokio, serde, serde_json), TypeScript + Vite + Vitest + three.js, npm `paperdoll@0.8 paperfold@0.2 papermold@0.2`.

---

## Constants and tuning table (single source of truth; mirrored in `parts.rs` and `client/src/protocol.ts`)

```
TICK_MS = 50 (20 Hz)            ARENA = 120×120 u, walls at ±60
BUDGET = 1000                   RESPAWN: via garage, no timer
CORE_HP = 300 (all chassis)     WEAPON_VESSEL_HP = 100
ARMOR_PLATE: cost 50, +50 HP to containing vessel, max 4/vessel

Chassis     cost  legs vessels                HP/leg  speed  strafe  dash
biped       300   leg-l, leg-r                 150     10     yes    yes (impulse 25 u/s, 2 s cooldown)
quad        400   leg-fl, leg-fr, leg-bl, leg-br 100    7      yes    no
tracked     350   treads                       400      5      yes    no

Biped degradation: 1 leg → speed ×0.5, no dash; 0 legs → speed 1, no dash.
Quad: speed × (legs_alive / 4), min 1 when 0 legs → immobile-ish crawl 1.
Tracked: full speed while treads alive; treads dead → speed 0.

Weapon    cost  kind        damage  refire   notes
mg        150   hitscan       8     100 ms
cannon    250   hitscan      60     1200 ms
rocket    300   projectile   50     1500 ms  speed 30 u/s, splash r=6 u, splash dmg 25 to each other vessel hit
```

Kill = core vessel HP reaches 0. Hit resolution: ray/projectile vs per-vessel AABBs (see Task 4 for layout). Sim state (poses, HP) is ephemeral; only combat **facts** enter fold.

## Wire protocol (client→server; server→client)

```json
{"type":"join","name":"ed","body":{...paperdoll Body JSON...}}
{"type":"input","seq":1,"throttle":1.0,"strafe":0.0,"turn":-0.02,"pitch":0.01,"dash":false,"fire":[true,false]}
{"type":"respawn","body":{...}}
```

Server→client (tagged `"type"`): `welcome{player_id}`, `snapshot{now_ms, mechs:[{id,name,pos,yaw,pitch,vel,parts:{vessel:hp,...},alive}], projectiles:[{pos,vel}]}` @20 Hz, `event{facts:[Fact,...]}` (only when facts occurred), `gamestate{scoreboard, damage_dealt, part_losses, kill_feed}` on change, `reject{reason}`.

Facts (fold): `Damage{event_id, shooter, victim, vessel, amount, at_ms}`, `PartDestroyed{event_id, victim, vessel, by, at_ms}`, `Kill{event_id, killer, victim, at_ms}`, `Spawn{event_id, player, at_ms}`, `Despawn{event_id, player, at_ms}`. One Rust enum `Fact`, serde-tagged, inserted into a single fold Bag with KeyBy/Aggregate views over it.

## Body document shape (client-authored; server walks it numerically)

```
root: "core"
core: { ports: { mount-l: →arm-l, mount-r: →arm-r, below: →chassis-root }, contains: [armor...] }
arm-l/arm-r: weapon vessels, contains [{kind:"weapon", type:"mg"|"cannon"|"rocket", id}]
chassis vessels per table above, each may contain [{kind:"armor", type:"plate", id}] ×≤4
dead = core contains {kind:"status", type:"dead"}
```

Server counts by walking `vessels{}.contains[]`; unknown kinds ignored; garbage JSON → reject.

## Damage-event → paperfold patch mapping (deterministic, in `client/src/damage.ts`)

- `PartDestroyed{vessel}` → `[{op:"deleteVessel", vesselId, vessel:<current value>}]` (weapon/armor elements go with it).
- `Kill{victim}` → `[{op:"insertElement", vesselId:"core", element:{kind:"status",type:"dead",id:"dead"}}]` (exact op names verified against paperfold's actual API in Task 8 — use `diffBodies(before, after)` to generate lawful patches if op literals differ).
- Clients keep per-mech patch history (for future killcam); on `respawn`/`spawn` the history resets with the fresh body.

## papermold profiles (`client/src/profiles.ts`)

- `deployable`: core exists; ≥1 locomotion vessel; ≤2 weapon-bearing arm vessels; core forbids `{kind:"status",type:"dead"}`.
- `alive`: core exists and forbids dead status. `mobile-biped`/`mobile-quad`/`mobile-tracked`: ≥1 corresponding leg/treads vessel exists. `armed`: ≥1 arm vessel containing a weapon element.
- Budget/counts are numeric (data is invisible to papermold) — checked in `mech.ts` and authoritatively on the server.

## File structure

```
server/Cargo.toml, server/src/{main,model,parts,sim,engine}.rs
client/{index.html,src/{protocol,net,mech,profiles,damage,mesh,garage,game}.ts}
package.json, tsconfig.json, vite.config.ts (root of papermech)
```

Responsibilities: `model.rs` shapes+constants only; `parts.rs` body-JSON → `MechSpec` (stats, per-vessel HP, budget check) pure fns; `sim.rs` pure-ish 20 Hz world step producing facts; `engine.rs` fold pipeline + orchestration (join/input/respawn/tick), no I/O; `main.rs` wiring only. Client: `mech/profiles/damage` pure + tested; `mesh` pure (tested for totality); `garage/game/net` untested glue.

---

## Task 1: Scaffold (server crate + client workspace)
- [ ] `server/Cargo.toml` with fold path dep, axum ws, tokio full, serde, serde_json; stub main. `cargo build` passes.
- [ ] Root `package.json` (type module, scripts dev/build/test), `tsconfig.json`, `vite.config.ts` (root `client/`, vitest config), install `three @types/three vite vitest typescript paperdoll paperfold papermold`.
- [ ] `.gitignore` (target/, node_modules/, dist/). Commit "chore: scaffold server crate and client workspace".

## Task 2: `model.rs` — facts, commands, constants (TDD)
- [ ] Failing tests: `Fact` serde roundtrip for each variant; wire `Cmd` decodes join/input/respawn from the JSON above; `Cmd::Tick` is `#[serde(skip)]` and NOT wire-constructible.
- [ ] Implement constants table above, `Fact`, `Cmd`, `Snapshot`, `GameStateView`, `ServerMsg` (tagged enum for welcome/snapshot/event/gamestate/reject). Tests pass. Commit.

## Task 3: `parts.rs` — body walk → MechSpec (TDD)
- [ ] Failing tests: biped/quad/tracked bodies produce correct `MechSpec{chassis, cost, vessel_hp: BTreeMap<String,i64>, weapons: [(vessel, WeaponKind)], speed(), dash_allowed()}`; armor plates add +50 to containing vessel and cost; budget > 1000 → `Err`; >2 weapons → Err; no locomotion → Err; garbage JSON → Err; degradation: speed with legs destroyed per table (fn `speed(&alive_vessels)`).
- [ ] Implement pure `fn derive_spec(body: &serde_json::Value) -> Result<MechSpec, String>` and stat fns. Tests pass. Commit.

## Task 4: `sim.rs` — movement, hitboxes, weapons (TDD)
Vessel AABB layout (server-side mirror of client mesh placement, keyed by chassis):
core box 2×2×2 centered at h; arms 1×1×2 at ±1.5 x; biped legs 0.8×2×0.8 under core (h=3); quad legs at 4 corners (h=2.5); treads 3×1×4 (h=2). Arena walls ±60, static obstacle AABBs (fixed list of ~8 boxes), ground y=0.
- [ ] Failing tests: kinematics (throttle accelerates to chassis top speed; turn integrates yaw; dash impulse once per cooldown; walls clamp; obstacle collision stops penetration); hitscan ray from A aimed at B's core hits `core` and decrements HP by weapon damage; leg shot hits leg vessel; refire gate blocks earlier shots; rocket travels, direct hit → 50 to struck vessel + 25 splash to other vessels in radius; HP 0 → emits `PartDestroyed`, vessel removed from hitboxes and stats recompute (biped loses leg → speed halves); core 0 → `Kill` + mech dead (no further input).
- [ ] Implement `World{mechs, projectiles}`, `step(&mut, inputs, now_ms) -> Vec<Fact>`. Pure, no I/O, no fold. Tests pass. Commit.

## Task 5: `engine.rs` — fold pipeline + orchestration (TDD)
Pipeline (chat-example closure style is fine inside `Engine::new` if type nameability fights; else fn pointers): `(Count("facts"), Bag<Fact>("facts_log"), KeyBy(killer→)Aggregate table "kills", KeyBy(victim of Kill→) table "deaths", KeyBy(shooter of Damage→) sum table "damage_dealt", KeyBy(victim of PartDestroyed→) count table "part_losses")`. Steps match on Fact variant, contribute 0 otherwise.
- [ ] Failing tests: join up to 4 (5th → spectator/reject), spawn fact; valid body accepted, overbudget rejected with reason; tick advances world and inserts facts; kill updates scoreboard view incrementally; respawn only when dead, resets mech; despawn on leave; `gamestate()` view assembles tables; kill_feed = last 8 Kill facts newest-first.
- [ ] Implement `Engine{st, world, players}` with `apply(Cmd) -> Vec<ServerMsg>` (or snapshot getters). Tests pass. Commit.

## Task 6: `main.rs` — ws wiring + 20 Hz tick (no rules; smoke-tested)
- [ ] Wire exactly like chat example + pipeline-duel plan: mpsc, ingest thread, watch<(Snapshot, GameStateView)> or per-message broadcast channel; per-socket player-id assignment on join; 20 Hz tokio interval → `Cmd::Tick{now_ms}`. Port env `MECH_PORT` default 3000.
- [ ] Smoke: `cargo run` + scripted ws client (node one-liner) joins, receives welcome+snapshot. Commit.

## Task 7: `client/src/protocol.ts` + `net.ts` (TDD for protocol)
- [ ] Vitest: encode join/input/respawn matches wire JSON; decode snapshot/event/gamestate samples (fixtures copied from model.rs tests). Implement types + encoders + a thin `Net` class (connect, onMessage dispatch, send). Commit.

## Task 8: `mech.ts` + `profiles.ts` (TDD — the paper\* core)
- [ ] Vitest: each chassis builder returns a `parseDocument`-valid paperdoll body; budget calculator matches parts table; `deployable` profile passes for all garage builds and fails for: no legs, 3 weapons, dead status; `alive`/`mobile-*`/`armed` flip when vessels removed. Verify actual paperdoll/papermold API names against node_modules typings while writing.
- [ ] Implement builders `buildMech(chassis, weapons[], armor)` and profile documents + `judge` helpers. Commit.

## Task 9: `damage.ts` (TDD — event → patch)
- [ ] Vitest: for every fact kind: patch applies via paperfold to a lawful body (`applyPatch` succeeds, result `parseDocument`-valid); PartDestroyed(arm-l) removes weapon element too; apply-then-`invertPatch` returns structurally-equal original; Kill inserts dead status and `alive` judgment flips; patch history accumulates and resets on respawn.
- [ ] Implement `factToPatch(fact, currentBody)` + `MechMirror` (holds body + history, applies facts). Commit.

## Task 10: `mesh.ts` (TDD for totality) 
- [ ] Vitest (three.js in node): every garage build compiles to an Object3D with one child per vessel; after applying a PartDestroyed patch the rebuilt mesh lacks that child; unknown vessel names don't throw. Placement table mirrors Task 4 AABBs.
- [ ] Implement `compileMesh(body, chassisKind): THREE.Group` — flat-shaded boxes/cylinders, per-player tint color. Commit.

## Task 11: `garage.ts` + `game.ts` + `index.html` (glue, playtested not unit-tested)
- [ ] Garage overlay: chassis pick, 2 weapon slots, armor +/- per vessel, live budget, deploy button (disabled unless `deployable` + budget OK). Shown on load and on death.
- [ ] Game loop: pointer-lock mouse look (yaw/pitch), WASD, shift dash, mouse buttons fire[0]/fire[1]; send input @ each frame (throttled ≥ 30 Hz); interpolate remote mechs 100 ms behind; apply `event` facts through `MechMirror` → re-judge profiles → HUD status lines + mesh rebuild; scoreboard + kill feed panels from `gamestate`; low-res render target upscale, fog, one directional light. First-person camera at core height; own weapon boxes at screen edges.
- [ ] Commit.

## Task 12: End-to-end verification
- [ ] `cargo test` (server all green), `npm test` (client all green), `cargo run` + `npm run dev`, open two browser windows: join both, drive, shoot legs off, observe speed drop + HUD flip + mesh losing parts, kill → garage → respawn, scoreboard updates. Fix what playtest reveals; commit fixes individually.
- [ ] Write `README.md` (run instructions). Final commit.
