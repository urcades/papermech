import { describe, expect, test } from "vitest";
import { applyPatch, invertPatch } from "paperfold";
import { validateScene } from "paperchain";

import { MechMirror, factToPatch } from "./damage";
import { buildCost, buildMech } from "./mech";
import { isArmed } from "./profiles";
import { buildSalvageScene, legalTargets, salvageableIds } from "./salvage";
import type { Fact, Snapshot } from "./protocol";

const snap = (parts: Snapshot["parts"]): Snapshot => ({
  now_ms: 0,
  mechs: [],
  projectiles: [],
  tracers: [],
  parts,
});

const salvagedFact = (kind: string, vessel: string, partId = 7): Fact => ({
  salvaged: { event_id: 9, player: "p1", part_id: partId, kind, vessel, at_ms: 0 },
});

describe("paperchain salvage scene", () => {
  const body = buildMech({ chassis: "biped", weapons: ["cannon", null], armor: {} , modules: 0 });
  const me = { x: 0, y: 0, z: 0 };

  test("scene validates and in-range parts get salvageable-by relations", () => {
    const s = snap([
      { id: 1, kind: "cannon", pos: { x: 2, y: 0, z: 2 } }, // in range
      { id: 2, kind: "plate", pos: { x: 30, y: 0, z: 30 } }, // far away
    ]);
    const scene = buildSalvageScene("p1", body, me, s);
    expect(validateScene(scene)).toEqual([]);
    expect(salvageableIds("p1", body, me, s)).toEqual([1]);
  });

  test("chebyshev 3x3 boundary", () => {
    const s = snap([{ id: 1, kind: "mg", pos: { x: 4.5, y: 0, z: 4.5 } }]);
    expect(salvageableIds("p1", body, me, s)).toEqual([1]);
    const s2 = snap([{ id: 1, kind: "mg", pos: { x: 4.6, y: 0, z: 0 } }]);
    expect(salvageableIds("p1", body, me, s2)).toEqual([]);
  });

  test("fromMax 1 law: a part claimed twice is protocol-invalid", () => {
    const scene = buildSalvageScene("p1", body, me, snap([{ id: 1, kind: "mg", pos: { x: 1, y: 0, z: 1 } }]));
    scene.bodies["p2"] = buildMech({ chassis: "tracked", weapons: [null, null], armor: {} , modules: 0 });
    scene.relations.push({ kind: "salvageable-by", from: "part-1/shell", to: "p2/core" });
    expect(validateScene(scene).length).toBeGreaterThan(0);
  });
});

describe("legal attach targets", () => {
  test("weapon targets are only dead/absent hardpoints", () => {
    const oneArm = buildMech({ chassis: "biped", weapons: ["cannon", null], armor: {} , modules: 0 });
    expect(legalTargets("mg", oneArm)).toEqual(["arm-r"]);
    const m = new MechMirror(oneArm);
    m.applyFact({ part_destroyed: { event_id: 1, victim: "p1", vessel: "arm-l", by: "x", at_ms: 0 } });
    expect(legalTargets("mg", m.body).sort()).toEqual(["arm-l", "arm-r"]);
  });

  test("plates target unsaturated non-hub vessels", () => {
    const body = buildMech({ chassis: "biped", weapons: [null, null], armor: { core: 4 } , modules: 0 });
    const targets = legalTargets("plate", body);
    expect(targets).not.toContain("core"); // full
    expect(targets).not.toContain("hips"); // hub
    expect(targets).toContain("leg-l");
  });
});

describe("supplies", () => {
  test("ammo crates are instant-use, batteries mount to the core", () => {
    const body = buildMech({ chassis: "biped", weapons: ["cannon", null], armor: {}, modules: 0 });
    expect(legalTargets("ammo", body)).toEqual(["use"]);
    expect(legalTargets("battery", body)).toEqual(["core"]);
  });

  test("battery salvage inserts a structural module; ammo patches nothing", () => {
    const m = new MechMirror(buildMech({ chassis: "tracked", weapons: ["laser", null], armor: {}, modules: 0 }));
    expect(m.applyFact(salvagedFact("battery", "core", 5))).toBe(true);
    const mods = (m.body.vessels["core"].contains ?? []).filter((e) => e.kind === "module");
    expect(mods).toHaveLength(1);
    expect(mods[0]).toMatchObject({ type: "battery", id: "salvage-5" });
    expect(m.applyFact(salvagedFact("ammo", "use", 6))).toBe(false);
  });

  test("garage power modules are structural core elements and cost budget", () => {
    const cfg = { chassis: "biped" as const, weapons: [null, null] as [null, null], armor: {}, modules: 2 };
    const body = buildMech(cfg);
    const mods = (body.vessels["core"].contains ?? []).filter((e) => e.kind === "module" && e.type === "power");
    expect(mods).toHaveLength(2);
    expect(buildCost(cfg)).toBe(300 + 200);
  });
});

describe("salvaged fact -> growth patch", () => {
  test("weapon salvage re-grows a severed arm and re-arms the mech", () => {
    const m = new MechMirror(buildMech({ chassis: "biped", weapons: ["cannon", null], armor: {} , modules: 0 }));
    m.applyFact({ part_destroyed: { event_id: 1, victim: "p1", vessel: "arm-l", by: "x", at_ms: 0 } });
    expect(isArmed(m.body)).toBe(false);
    const before = structuredClone(m.body);
    expect(m.applyFact(salvagedFact("mg", "arm-l"))).toBe(true);
    expect(isArmed(m.body)).toBe(true);
    expect(m.body.vessels["arm-l"].contains?.[0]).toMatchObject({ kind: "weapon", type: "mg" });
    // lawful + invertible
    const patch = m.history[m.history.length - 1];
    const back = applyPatch(m.body, invertPatch(patch));
    expect(back.ok).toBe(true);
    if (back.ok) expect(Object.keys(back.value.vessels).sort()).toEqual(Object.keys(before.vessels).sort());
  });

  test("plate salvage inserts an armor element", () => {
    const m = new MechMirror(buildMech({ chassis: "quad", weapons: [null, null], armor: {} , modules: 0 }));
    m.applyFact(salvagedFact("plate", "leg-fl", 42));
    const plates = (m.body.vessels["leg-fl"].contains ?? []).filter((e) => e.kind === "armor");
    expect(plates.length).toBe(1);
    expect(plates[0].id).toBe("salvage-42");
  });

  test("weapon salvage onto a living arm is a no-op patch", () => {
    const body = buildMech({ chassis: "biped", weapons: ["cannon", null], armor: {} , modules: 0 });
    expect(factToPatch(salvagedFact("mg", "arm-l"), body)).toBeNull();
  });
});
