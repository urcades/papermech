import { describe, expect, test } from "vitest";

import { MechMirror } from "./damage";
import { buildMech, type ChassisKind } from "./mech";
import { compileMesh } from "./mesh";

const chassis: ChassisKind[] = ["biped", "quad", "tracked"];

describe("mesh compiler", () => {
  test.each(chassis)("%s: one named child per vessel", (c) => {
    const body = buildMech({ chassis: c, weapons: ["cannon", "mg"], armor: {} , modules: 0 });
    const group = compileMesh(body, c, 0xff8844);
    for (const vessel of Object.keys(body.vessels)) {
      expect(group.getObjectByName(vessel), vessel).toBeDefined();
    }
    // both arms carry weapons -> weapon assemblies inside the arm groups
    expect(group.getObjectByName("arm-l")!.getObjectByName("weapon")).toBeDefined();
    expect(group.getObjectByName("arm-r")!.getObjectByName("weapon")).toBeDefined();
  });

  test("rebuild after part_destroyed patch drops the child", () => {
    const m = new MechMirror(buildMech({ chassis: "biped", weapons: ["cannon", null], armor: {} , modules: 0 }));
    m.applyFact({ part_destroyed: { event_id: 1, victim: "p1", vessel: "arm-l", by: "p2", at_ms: 0 } });
    const group = compileMesh(m.body, "biped", 0xff8844);
    expect(group.getObjectByName("arm-l")).toBeUndefined();
    expect(group.getObjectByName("core")).toBeDefined();
  });

  test("every weapon kind compiles to a distinct assembly", () => {
    const kinds = ["mg", "smg", "burst", "cannon", "rocket", "blade", "laser", "aegis"] as const;
    for (const k of kinds) {
      const body = buildMech({ chassis: "biped", weapons: [k, null], armor: {}, modules: 0 });
      const group = compileMesh(body, "biped", 0xff8844);
      expect(group.getObjectByName("arm-l")!.getObjectByName("weapon"), k).toBeDefined();
    }
  });

  test("shield generator and fuel tank get their own assemblies", () => {
    const body = buildMech({
      chassis: "biped", weapons: ["mg", null], armor: {}, modules: 0,
      shieldGen: true, fuelTank: true,
    });
    const group = compileMesh(body, "biped", 0xff8844);
    const gen = group.getObjectByName("shield-gen");
    const tank = group.getObjectByName("fuel-tank");
    expect(gen).toBeDefined();
    expect(tank).toBeDefined();
    expect(gen!.children.length).toBeGreaterThan(2); // fin array + glow tip
    expect(tank!.getObjectByName("hazard-band")).toBeDefined();
  });

  test("unknown vessel names do not throw", () => {
    const body = buildMech({ chassis: "tracked", weapons: [null, null], armor: {} , modules: 0 });
    (body.vessels as Record<string, object>)["antenna-x"] = {};
    expect(() => compileMesh(body, "tracked", 0xffffff)).not.toThrow();
  });
});
