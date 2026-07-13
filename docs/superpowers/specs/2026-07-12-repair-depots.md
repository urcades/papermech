# Repair depots — retraction + inversion addendum

The fold-retraction and paperfold-inversion showcase: stand on a depot
pad, linger, and damage UN-HAPPENS. Hull repair is literal fact
retraction on the main fold stream; limb regrowth is `invertPatch` of the
recorded destruction patch on the client.

## Zones

- `DEPOTS: &[(f64, f64)] = [(0,0), (0,22), (0,-22)]` — three mid-lane
  plazas along the central corridor, clear of the CITY footprints;
  `DEPOT_RADIUS = 5.0`. Mirrored verbatim in `client/src/protocol.ts`.
- Client renders each as a flat emissive pad with a green cross — a
  visible, contested landmark.

## Hull repair via retraction

While a mech is **alive**, **on a pad**, and has taken **no damage for
2 s** (`REPAIR_QUIET_MS`), then once per second (`REPAIR_INTERVAL_MS`,
tick-driven):

- the server picks the MOST RECENT `Damage` fact whose victim is this
  player **from the current life** (fenced by the life's `Spawn`
  event id, tracked per slot in `Engine.life_start`) and whose vessel
  still exists (facts against a since-severed vessel are skipped until
  regrowth brings the vessel back);
- **retracts** it — `tx.remove(&fact)` on the main stream — and restores
  the amount to that vessel's HP in the sim, capped at `spec.vessel_hp`
  (garage base, armor bonus included);
- every downstream view repairs itself incrementally: the shooter's
  `damage_dealt` Aggregate table, the analytics Histogram/Stats, the
  scoreboard. Two hand-maintained side stores are un-counted by hand:
  the career KeyedStream row and the sensor index (`Sensor::retract`,
  a no-op for Damage today since Damage is never indexed).
- broadcast: a **serialize-only** `ServerMsg::Repaired { player, vessel,
  amount }` — a retraction is NOT a fact, and the snapshot already
  carries the climbing HP; `repaired` exists purely for the green
  sparkle (`Fx.repairSparkle`) and the soft chime (`Sfx.repair`).

**The log is corrected truth**: `/replay` and the chronicle lose
retracted events. By design.

## Limb regrowth via inversion

If no retractable damage remains, the mech is still on the pad, and
severed spec vessels exist (`spec.vessel_hp` keys missing from
`vessel_hp`), then once per 3 s (`REGROW_INTERVAL_MS`), in
`REGROW_ORDER` (head, pack, arm-l, arm-r, legs, treads, shield-gen,
fuel-tank — most tactical first; the fuel tank regrows whole even after
detonating):

- server: `World::restore_vessel` re-inserts the vessel at spec base HP;
  a restored arm re-sets `spec.weapons[slot]` from the
  `Mech.original_weapons` copy (shed had `.take()`n it) with 25% of a
  magazine (`REGROW_AMMO_FRAC`);
- a NEW fact — `Fact::PartRestored { event_id, player, vessel, at_ms }`,
  appended at the very END of the enum (after `NameBound`; variant order
  is frozen for stored postcard data — `MECH_FRESH=1` for a clean slate);
- client: `MechMirror` keeps `severedAt: Map<vessel, history index>` of
  the deleteVessel patch that removed each vessel; `part_restored`
  applies `invertPatch(history[i])`, so the vessel returns with
  everything it structurally carried (mounted weapon included). Fallback
  for observers who never saw the sever: reconstruct the vessel bare at
  its canonical anchor port (like the salvage-regrow path).
- papermold re-judges: SENSORS OFFLINE un-flips when the head regrows,
  THRUSTERS DESTROYED when the pack does, etc.

## Interruption & non-goals

- Any damage resets the 2 s quiet window AND both cadence timers
  (repair and regrowth).
- Depots do nothing for dead mechs, restore neither energy nor ammo
  (crates/batteries keep their role), and never touch previous lives.

## Wire additions

- `Fact::PartRestored` (new variant, appended last).
- `ServerMsg::Repaired { player, vessel, amount }` (serialize-only).
- No changes to existing shapes; old clients ignore both.

## Known caveats

- Career un-counting resolves the shooter's slot with the CURRENT
  NameBound binding; if the shooter's slot was rebound between the shot
  and the retraction, the decrement lands on the new name (the fenced
  current-life window makes this a same-session edge case).
- Retracting damage against a vessel that regrew above cap (mid-match
  plates) heals 0 HP but still removes the fact — the correction is to
  the record, not the armor.
- After a severed vessel regrows, older Damage facts against it become
  retractable again — lingering longer keeps draining the shooter's
  score even though the fresh vessel has nothing left to heal.

## Tests

- `server`: retraction shrinks damage_dealt/analytics/career + restores
  hull; quiet-window gating; current-life fencing; regrowth order,
  cadence, weapon + 25% ammo; interruption resets; off-pad/dead no-ops.
- `client`: sever→restore structural round-trip via `invertPatch`;
  weapon rides the inverse patch; fallback reconstruction (incl. the
  pack-needs-head anchor chain); papermold un-flips.
