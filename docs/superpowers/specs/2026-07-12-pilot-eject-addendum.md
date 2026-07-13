# Addendum: pilot ejection (2026-07-12)

Every mech has always carried its pilot as structure — a `crew` element in
the core embedding a complete paperdoll body, judged recursively by the
papermold `crewed` profile. This addendum makes the pilot **playable**.

## The mechanic

1. **Input.** Hold **X for 0.5s** (client-side hold detection, HUD hint
   "EJECTING… n%") → `WireCmd::Eject` (unit variant, `{"type":"eject"}`).
   Meaningful only while alive and mech'd; the server rejects the rest.

2. **Husk.** On eject the mech gets `pilot_out: true`: it accepts no input
   and fires nothing, but keeps its hitboxes and remaining `vessel_hp`.
   When a husk's **core** is destroyed it sheds everything as usual and
   emits `PartDestroyed("core")`, then the mech is removed — **no Kill
   fact**: killing a husk never counts as killing the pilot.

3. **On-foot pilot.** `sim::Pilot { player_id, pos, yaw, vy, docked }`
   tracked in `World::pilots`. Movement: 9 u/s, jump impulse 8, gravity;
   no jets/dash/burst/fire. One small AABB (0.5 × 1.2 × 0.5). ANY damage
   — hitscan, splash, blade, stomp proximity — kills instantly via the
   `"pilot"` pseudo-vessel path in `apply_damage`, emitting a real
   `Kill { killer, victim }` (rampage, career, feed, nemesis, obituary all
   just work). A live, crewed mech within 1.5u horizontal at ground level
   crushes the pilot each tick (walkover check parallel to stomps).

4. **The relay.** The eject is reified as ONE new fact variant appended at
   the very END of the frozen `Fact` enum: `Ejected { event_id, player,
   at_ms }`. Clients map it (damage.ts `factToPatch`) to a lawful
   paperfold `removeElement` patch — the crew element leaves the core —
   and papermold `crewed` flips false; `statusLines` adds **UNCREWED**.
   `part_destroyed("core")` (husk demolition) deliberately maps to no
   patch: a rooted body cannot lawfully lose its root vessel.

5. **Garage pads.** The four `SPAWN_POINTS` corners are re-mech pads
   (client renders glowing discs). A pilot within `PAD_RADIUS = 4` of a
   pad docks: the engine records the pad index and sends a targeted
   `ServerMsg::PilotDocked` (serialize-only, appended last); the client
   opens the garage ("PILOT RECOVERED — rebuild"). The existing `Respawn`
   command deploys the fresh mech at the docked pad's corner. Respawn
   guard: allowed when (mech dead/absent/husk) AND (no pilot on foot OR
   pilot docked).

6. **Snapshot.** Additive `pilots: Vec<PilotView { player, pos, yaw }>`.
   Everyone sees (and can shoot) on-foot pilots; the client renders a
   tiny humanoid at ~1/8 mech scale. The on-foot local player gets a
   first-person camera at y+1.1, movement + jump only, mouseFire ignored,
   and a HUD bearing hint to the nearest pad ("ON FOOT — REACH A GARAGE
   PAD · NE 34u").

7. **Chronicle & sensor.** `describe()` renders "pN punched out — pilot on
   foot"; the chronicle applies the same removeElement patch and tags the
   mech `UNCREWED` (departed-mech, not a death).

## Wire & storage compatibility

- `Fact::Ejected` is appended after `NameBound` — stored postcard variant
  indices for all pre-existing facts decode unchanged. DBs that contain
  `Ejected` facts cannot be read by older binaries: wipe with
  `MECH_FRESH=1` when downgrading.
- `WireCmd::Eject`, `ServerMsg::PilotDocked`, `Snapshot.pilots`, and
  `PilotView` are all additive; old clients ignore them.
