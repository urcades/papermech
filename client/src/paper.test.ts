import { describe, expect, test } from "vitest";
import { applyPatch, canonicalizeBody, invertPatch } from "paperfold";
import type { Body } from "paperdoll";

import { MechMirror, factToPatch } from "./damage";
import { buildCost, buildMech, pilotBody, validateBody, type ChassisKind, type GarageConfig } from "./mech";
import { isAlive, isArmed, isCrewed, isDeployable, isFlightCapable, isMobile, isSensing, statusLines } from "./profiles";
import { decodeServerMsg, encodeInput, encodeJoin, encodeRespawn } from "./protocol";
import type { Fact } from "./protocol";

const cfg = (chassis: ChassisKind, w0: GarageConfig["weapons"][0] = "cannon", w1: GarageConfig["weapons"][1] = null): GarageConfig => ({
  chassis,
  weapons: [w0, w1],
  armor: {},
  modules: 0,
});

const canon = (b: Body) => {
  const c = canonicalizeBody(b);
  return JSON.parse(
    JSON.stringify(c, (_k, v) =>
      v && typeof v === "object" && !Array.isArray(v)
        ? Object.fromEntries(Object.entries(v).sort(([a], [b2]) => a.localeCompare(b2)))
        : v,
    ),
  );
};

const partDestroyed = (vessel: string): Fact => ({
  part_destroyed: { event_id: 1, victim: "p1", vessel, by: "p2", at_ms: 0 },
});
const killFact: Fact = { kill: { event_id: 2, killer: "p2", victim: "p1", at_ms: 0 } };

describe("protocol", () => {
  test("encoders match the wire shapes", () => {
    const body = buildMech(cfg("biped"));
    expect(JSON.parse(encodeJoin("ed", body))).toMatchObject({ type: "join", name: "ed" });
    const input = JSON.parse(
      encodeInput(7, { throttle: 1, strafe: 0, turn: -0.02, pitch: 0.01, dash: false, jump: false, jet: false, burst: false, fire: [true, false] }),
    );
    expect(input).toMatchObject({ type: "input", seq: 7, throttle: 1, fire: [true, false] });
    expect(JSON.parse(encodeRespawn(body)).type).toBe("respawn");
    const msg = decodeServerMsg('{"type":"welcome","player_id":"p1"}');
    expect(msg.type).toBe("welcome");
  });
});

describe("mech garage builds", () => {
  const chassis: ChassisKind[] = ["biped", "quad", "tracked"];

  test.each(chassis)("%s builds a paperdoll-valid body", (c) => {
    expect(validateBody(buildMech(cfg(c, "mg", "rocket")))).toEqual([]);
    expect(validateBody(buildMech(cfg(c, null as never, null)))).toEqual([]);
  });

  test("cost matches the parts table", () => {
    expect(buildCost(cfg("biped", "mg", "cannon"))).toBe(300 + 150 + 250);
    expect(buildCost({ chassis: "quad", weapons: ["rocket", null], armor: { core: 2, "leg-fl": 1 } , modules: 0 })).toBe(
      350 + 300 + 3 * 50,
    );
    // rebalance pins: blade up to 250 (energy melee outlier), quad down to 350
    expect(buildCost(cfg("biped", "blade", null))).toBe(300 + 250);
    expect(buildCost(cfg("quad", "burst", null))).toBe(350 + 200);
  });

  test.each(chassis)("%s build is deployable, alive, mobile, armed", (c) => {
    const body = buildMech(cfg(c, "cannon", null));
    expect(isDeployable(body)).toBe(true);
    expect(isAlive(body)).toBe(true);
    expect(isMobile(body, c)).toBe(true);
    expect(isArmed(body)).toBe(true);
  });
});

describe("papermold judgments flip on structure", () => {
  test("losing all legs fails mobile; one biped leg left is still mobile", () => {
    const m = new MechMirror(buildMech(cfg("biped")));
    m.applyFact(partDestroyed("leg-l"));
    expect(isMobile(m.body, "biped")).toBe(true);
    m.applyFact(partDestroyed("leg-r"));
    expect(isMobile(m.body, "biped")).toBe(false);
    expect(isDeployable(m.body)).toBe(false); // no locomotion at all
  });

  test("severed arm takes its weapon: armed flips", () => {
    const m = new MechMirror(buildMech(cfg("biped", "cannon", null)));
    expect(isArmed(m.body)).toBe(true);
    m.applyFact(partDestroyed("arm-l"));
    expect(isArmed(m.body)).toBe(false);
    expect("arm-l" in m.body.vessels).toBe(false);
  });

  test("kill inserts dead status; alive flips; statusLines reports", () => {
    const m = new MechMirror(buildMech(cfg("tracked")));
    m.applyFact(killFact);
    expect(isAlive(m.body)).toBe(false);
    expect(statusLines(m.body, "tracked")).toEqual(["CORE DESTROYED"]);
  });
});

describe("head and pack dismemberment", () => {
  test("every build carries a severable head and pack", () => {
    const body = buildMech(cfg("biped"));
    expect("head" in body.vessels).toBe(true);
    expect("pack" in body.vessels).toBe(true);
    expect(validateBody(body)).toEqual([]);
  });

  test("losing the head flips sensing; losing the pack flips flight", () => {
    const m = new MechMirror(buildMech(cfg("quad")));
    expect(isSensing(m.body)).toBe(true);
    expect(isFlightCapable(m.body)).toBe(true);
    m.applyFact(partDestroyed("head"));
    expect(isSensing(m.body)).toBe(false);
    expect(statusLines(m.body, "quad")).toContain("SENSORS OFFLINE");
    m.applyFact(partDestroyed("pack"));
    expect(isFlightCapable(m.body)).toBe(false);
    expect(statusLines(m.body, "quad")).toContain("THRUSTERS DESTROYED");
  });
});

describe("pilot: the embedded body showcase", () => {
  test("every build carries a crew element with a parseDocument-valid embedded body", () => {
    for (const c of ["biped", "quad", "tracked"] as ChassisKind[]) {
      const body = buildMech(cfg(c));
      expect(validateBody(body)).toEqual([]);
      const crew = (body.vessels["core"].contains ?? []).find((e) => e.kind === "crew");
      expect(crew).toBeDefined();
      expect(crew!.body).toBeDefined();
      // the embedded body is a lawful paperdoll document in its own right
      expect(validateBody(crew!.body!)).toEqual([]);
      expect(Object.keys(crew!.body!.vessels).sort()).toEqual(["life-support", "pilot"]);
    }
    expect(validateBody(pilotBody())).toEqual([]);
  });

  test("crewed profile recurses into the embedded body and flips when crew is removed", () => {
    const body = buildMech(cfg("biped"));
    expect(isCrewed(body)).toBe(true);
    // rip the pilot out: recursive conformance fails
    const uncrewed = structuredClone(body);
    uncrewed.vessels["core"] = {
      ...uncrewed.vessels["core"],
      contains: (uncrewed.vessels["core"].contains ?? []).filter((e) => e.kind !== "crew"),
    };
    expect(isCrewed(uncrewed)).toBe(false);
    // a crew element whose embedded body lacks life-support also fails
    const noLs = structuredClone(body);
    noLs.vessels["core"] = {
      ...noLs.vessels["core"],
      contains: [{ kind: "crew", type: "pilot", id: "pilot", body: { root: "pilot", vessels: { pilot: {} } } }],
    };
    expect(isCrewed(noLs)).toBe(false);
    // pilots are free: crew never changes the build cost
    expect(buildCost(cfg("biped"))).toBe(300 + 250);
  });
});

describe("pack subsystems: shield generator + fuel tank", () => {
  const subCfg: GarageConfig = { chassis: "biped", weapons: ["mg", null], armor: {}, modules: 0, shieldGen: true, fuelTank: true };

  test("bodies with subsystems stay parseDocument-valid and 4-port legal", () => {
    const body = buildMech(subCfg);
    expect(validateBody(body)).toEqual([]);
    expect(body.vessels["pack"].ports).toMatchObject({
      right: { vessel: "head", side: "left" },
      left: { vessel: "shield-gen", side: "right" },
      top: { vessel: "fuel-tank", side: "bottom" },
    });
    expect(body.vessels["pack"].ports!.bottom).toBeUndefined();
  });

  test("garage costs: shield-gen 250, fuel-tank 150", () => {
    expect(buildCost(subCfg)).toBe(300 + 150 + 250 + 150);
    expect(buildCost({ ...subCfg, shieldGen: false })).toBe(300 + 150 + 150);
    expect(buildCost({ ...subCfg, fuelTank: false })).toBe(300 + 150 + 250);
  });

  test("leak/ignite arrive via the existing part_destroyed flow: lawful patches", () => {
    const m = new MechMirror(buildMech(subCfg));
    // the fuel tank detonating is just a part_destroyed fact
    expect(m.applyFact(partDestroyed("fuel-tank"))).toBe(true);
    expect("fuel-tank" in m.body.vessels).toBe(false);
    expect(m.body.vessels["pack"].ports!.bottom).toBeUndefined();
    expect(validateBody(m.body)).toEqual([]);
    // the shield generator too
    expect(m.applyFact(partDestroyed("shield-gen"))).toBe(true);
    expect("shield-gen" in m.body.vessels).toBe(false);
    expect(validateBody(m.body)).toEqual([]);
    // and duplicates no-op
    expect(m.applyFact(partDestroyed("fuel-tank"))).toBe(false);
  });
});

describe("damage relay patches", () => {
  test("every structural fact maps to a lawful patch and inverts to identity", () => {
    for (const fact of [partDestroyed("leg-r"), partDestroyed("arm-l"), killFact]) {
      const body = buildMech(cfg("biped", "cannon", "mg"));
      const patch = factToPatch(fact, body)!;
      expect(patch).not.toBeNull();
      const fwd = applyPatch(body, patch);
      expect(fwd.ok).toBe(true);
      if (!fwd.ok) continue;
      expect(validateBody(fwd.value)).toEqual([]);
      const back = applyPatch(fwd.value, invertPatch(patch));
      expect(back.ok).toBe(true);
      if (back.ok) expect(canon(back.value)).toEqual(canon(body));
    }
  });

  test("non-structural facts patch nothing", () => {
    const body = buildMech(cfg("quad"));
    expect(factToPatch({ damage: { event_id: 1, shooter: "a", victim: "b", vessel: "core", amount: 8, at_ms: 0 } }, body)).toBeNull();
    expect(factToPatch({ spawn: { event_id: 1, player: "a", at_ms: 0 } }, body)).toBeNull();
  });

  test("history accumulates and respawn resets it", () => {
    const m = new MechMirror(buildMech(cfg("quad", "mg", null)));
    m.applyFact(partDestroyed("leg-fl"));
    m.applyFact(partDestroyed("leg-fr"));
    expect(m.history.length).toBe(2);
    m.respawn(buildMech(cfg("tracked")));
    expect(m.history.length).toBe(0);
    expect("treads" in m.body.vessels).toBe(true);
  });

  test("destroying an already-missing vessel is a no-op", () => {
    const m = new MechMirror(buildMech(cfg("biped")));
    m.applyFact(partDestroyed("leg-l"));
    expect(m.applyFact(partDestroyed("leg-l"))).toBe(false);
  });
});
