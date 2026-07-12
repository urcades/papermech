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
    // both arms carry weapons -> barrels
    expect(group.getObjectByName("arm-l-barrel")).toBeDefined();
  });

  test("rebuild after part_destroyed patch drops the child", () => {
    const m = new MechMirror(buildMech({ chassis: "biped", weapons: ["cannon", null], armor: {} , modules: 0 }));
    m.applyFact({ part_destroyed: { event_id: 1, victim: "p1", vessel: "arm-l", by: "p2", at_ms: 0 } });
    const group = compileMesh(m.body, "biped", 0xff8844);
    expect(group.getObjectByName("arm-l")).toBeUndefined();
    expect(group.getObjectByName("core")).toBeDefined();
  });

  test("unknown vessel names do not throw", () => {
    const body = buildMech({ chassis: "tracked", weapons: [null, null], armor: {} , modules: 0 });
    (body.vessels as Record<string, object>)["antenna-x"] = {};
    expect(() => compileMesh(body, "tracked", 0xffffff)).not.toThrow();
  });
});
