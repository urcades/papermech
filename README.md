# papermech

A 4-player browser mech arena shooter — Quake speed applied to multi-part mechs
with Armored Core-style part customization, in PS1-grade low-poly 3D.

It is a demonstration of two library families doing exactly what they were
designed for:

- **paper\*** (TypeScript): mechs are [paperdoll](https://github.com/urcades/paperdoll)
  containment graphs; damage is **paperfold** patches; "alive / legless /
  disarmed" are **papermold** conformance judgments, not scripted flags.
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

Up to 4 pilots; open more browser windows to join. A scripted bot pilot for
playtesting:

```sh
node tools/bot.mjs razor cannon      # MECH_PORT=3210 node tools/bot.mjs ...
node tools/bot.mjs bruiser mg
```

## Controls

WASD move · mouse aim (or Q/E to turn) · click to fire · 1/2 to switch weapons · shift boost-dash
(intact bipeds only) · click canvas to lock pointer.

## The game

- **Budget:** 1000 pts per build. Chassis (biped 300 / quad 400 / tracked 350),
  weapons (mg 150 / cannon 250 / rocket 300, max 2), armor plates (50 pts,
  +50 HP on the vessel that carries them, max 4 per vessel).
- **Chassis matter structurally:** bipeds are fast and can dash until they lose
  a leg; quads degrade gracefully leg by leg; tracked mechs run at full speed
  until the treads pop, then sit there.
- **Damage is at part level.** Shoot the legs off a biped and it crawls.
  Shoot an arm off and the weapon goes with it. Core destruction is death —
  back to the garage, rebuild, redeploy. Endless deathmatch; join any time.

## Tests

```sh
cd server && cargo test    # 26 tests: parts, sim, engine + fold views
npm test                   # 20 tests: garage builds, profiles, patches, mesh
```

## Layout

- `server/src/model.rs` — shapes and constants only
- `server/src/parts.rs` — body JSON → stats/HP/budget (pure)
- `server/src/sim.rs` — 20 Hz world: movement, hitboxes, weapons (pure)
- `server/src/engine.rs` — fold pipeline + orchestration (no I/O)
- `server/src/main.rs` — axum websocket wiring only
- `client/src/{mech,profiles,damage,mesh}.ts` — the paper\* core (all tested)
- `client/src/{garage,game,net}.ts` — DOM/three.js glue

Design docs: `docs/superpowers/specs/`, implementation plan: `docs/superpowers/plans/`.

## v2 sketches (deliberately out of scope)

Killcam by `invertPatch` over the recorded patch history (data already
captured), ese+anny semantic battle-log recall, paperchain tether weapons,
scavenging severed parts off the arena floor.
