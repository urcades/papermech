# Body-depth subsystems — spec addendum

Addendum to `2026-07-12-papermech-design.md`. Adds three body-depth features:
a shield generator, a fuel tank, and a pilot as an EMBEDDED BODY. All server
logic stays deterministic (no RNG); no new `Fact` variants, no reordering —
everything rides the existing `Damage` / `PartDestroyed` flows.

## 1. Shield generator (garage part, 250 pt, max 1)

- Vessel `shield-gen`, 80 HP, ported off `pack.left` (reciprocal
  `shield-gen.right`). Soft target: no armor plates (mirrors head/pack in
  `salvage.ts` `legalTargets`).
- **Overshield pool** while the vessel lives: max 100. In `apply_damage`,
  the pool absorbs ALL incoming damage before hull; a partial absorb passes
  the integer leftover through (`ceil(amount - pool)`), and a full absorb
  emits **no** Damage fact (facts describe hull truth).
- Regen 20/s, gated on 4 s with no damage reaching the mech
  (`last_damaged_ms`); any hit — absorbed or not — restarts the window.
- Destroying `shield-gen` zeroes the pool instantly; `overshield_max`
  reports 0 from then on. `shed_vessel` drops a Battery.
- Aegis interaction: the aegis full-invuln check runs FIRST, so during the
  bubble nothing lands and the overshield does not tick down.
- Wire: `MechView` gains `overshield: f64`, `overshield_max: f64`
  (additive serde; both 0 without a live generator).
- Client: blue-white OS bar above EN; remote mechs get a faint wireframe
  shimmer bubble (distinct from the opaque aegis bubble) while the pool is
  above 30%.

## 2. Fuel tank (garage part, 150 pt, max 1)

- Vessel `fuel-tank`, 120 HP, ported off `pack.top`. **Deviation from the
  original sketch (`pack.bottom`)**: paperdoll's `deriveLayout` places
  `pack.bottom` on the same grid cell as `arm-l` — a layout collision that
  fails `parseDocument` — so the tank rides topside. Hitbox/mesh still sit
  visually under the pack; the port side is graph topology, not geometry.
- Alive tank: jet drain × 0.6 (`FUEL_JET_FACTOR`).
- **Leak** below 60 HP (half): battery drains 4/s continuously; client
  drips small dark-green boxes from the tank position (`fx.drip`).
- **Ignition**: any new damage to a leaking tank detonates it. The tank HP
  is forced to 0 (normal `PartDestroyed` flow) and two deterministic bonus
  hits are enqueued through the same damage pipeline, attributed to the
  shooter: 60 to `core`, 30 to `pack`. Client renders a size-3 explosion on
  the tank's `PartDestroyed`.
- Drops nothing when destroyed (it exploded).

## 3. Pilot — the embedded-body showcase

This is the paper* feature demo: `ContainedElement.body` (paperdoll) and
`ConformsToDemand` (papermold recursive conformance), both previously unused.

- `buildMech` always inserts, free of cost:

  ```json
  { "kind": "crew", "type": "pilot", "id": "pilot",
    "body": { "root": "pilot", "vessels": {
      "pilot":        { "ports": { "bottom": { "vessel": "life-support", "side": "top" } } },
      "life-support": { "ports": { "top":    { "vessel": "pilot", "side": "bottom" } } } } } }
  ```

  The embedded body is a complete, parseDocument-valid paperdoll body
  nested inside the mech's core.
- papermold profiles (`profiles.ts`):
  - `viable-pilot`: `pilot` and `life-support` vessels exist — judged
    against the EMBEDDED body.
  - `crewed`: the mech's `core` must contain a `{kind:"crew"}` element
    whose embedded body conforms to `viable-pilot` — structure judging
    structure, recursively.
- Server (`derive_spec`): rejects bodies whose core lacks a crew element
  with an embedded body containing a `pilot` vessel. The test helper
  `parts::tests::body` (and thus every server test body) carries the same
  crew element the client builds.
- Gameplay hook (client-only, no server state): `game.ts` records the last
  single-hit Damage amount per victim; when the local mech dies, the death
  report appends `pilot lost` if the killing blow was >= 80 in one hit,
  else `pilot ejected`.
- `report.ts` / `diagram.ts` need no changes: the crew element flows
  through composePatches untouched and renders as a `pilot` chip inside the
  core like any contained element.

## Constants (model.rs)

| constant | value |
|---|---|
| SHIELD_GEN_HP / COST | 80 / 250 |
| OVERSHIELD_MAX / REGEN / DELAY_MS | 100 / 20 per s / 4000 |
| FUEL_TANK_HP / COST | 120 / 150 |
| FUEL_JET_FACTOR | 0.6 |
| FUEL_LEAK_HP / DRAIN | 60 / 4 per s |
| FUEL_IGNITE_CORE / PACK | 60 / 30 |
