// Pilot ejection, client half: the Ejected fact becomes a lawful paperfold
// removeElement patch (crew leaves the core), papermold "crewed" flips
// false, the HUD reads UNCREWED, and the wire command encodes as expected.

import { describe, expect, test } from "vitest";

import { describeFact } from "./chronicle";
import { MechMirror, factToPatch } from "./damage";
import { buildMech } from "./mech";
import { isAlive, isCrewed, statusLines } from "./profiles";
import { encodeEject } from "./protocol";
import type { Fact } from "./protocol";

const body = () => buildMech({ chassis: "biped", weapons: ["cannon", null], armor: {}, modules: 0 });
const ejected: Fact = { ejected: { event_id: 7, player: "p1", at_ms: 1000 } };

describe("pilot ejection relay", () => {
  test("ejected fact maps to a lawful removeElement patch", () => {
    const b = body();
    const patch = factToPatch(ejected, b);
    expect(patch).not.toBeNull();
    expect(patch!.patch.some((e) => e.op === "removeElement")).toBe(true);
    // the removed element is the crew element in the core
    const rm = patch!.patch.find((e) => e.op === "removeElement") as {
      vesselId: string;
      element?: { kind?: string };
    };
    expect(rm.vesselId).toBe("core");
    expect(rm.element?.kind).toBe("crew");
  });

  test("applying the eject fact flips crewed false and keeps the mech alive", () => {
    const mirror = new MechMirror(body());
    expect(isCrewed(mirror.body)).toBe(true);
    expect(mirror.applyFact(ejected)).toBe(true);
    expect(isCrewed(mirror.body)).toBe(false);
    expect(isAlive(mirror.body)).toBe(true); // an uncrewed husk is not dead
    expect(mirror.history).toHaveLength(1);
  });

  test("ejecting twice is a structural no-op", () => {
    const mirror = new MechMirror(body());
    mirror.applyFact(ejected);
    expect(factToPatch(ejected, mirror.body)).toBeNull();
    expect(mirror.applyFact(ejected)).toBe(false);
  });

  test("statusLines reads UNCREWED once the crew element is gone", () => {
    const mirror = new MechMirror(body());
    expect(statusLines(mirror.body, "biped")).not.toContain("UNCREWED");
    mirror.applyFact(ejected);
    expect(statusLines(mirror.body, "biped")).toContain("UNCREWED");
  });

  test("a husk core demolition (part_destroyed core) has no patch", () => {
    const mirror = new MechMirror(body());
    mirror.applyFact(ejected);
    const demolished: Fact = {
      part_destroyed: { event_id: 8, victim: "p1", vessel: "core", by: "p2", at_ms: 2000 },
    };
    expect(factToPatch(demolished, mirror.body)).toBeNull();
    expect(mirror.applyFact(demolished)).toBe(false);
  });

  test("eject encodes as the unit wire command", () => {
    expect(JSON.parse(encodeEject())).toEqual({ type: "eject" });
  });

  test("chronicle humanizes the ejected fact", () => {
    expect(describeFact(ejected, (s) => (s === "p1" ? "alice" : s))).toBe(
      "alice punched out — pilot on foot",
    );
  });
});
