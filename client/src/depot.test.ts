// Repair depot client half: PartRestored facts run the recorded
// destruction patch IN REVERSE (paperfold invertPatch) — sever then
// restore is structurally the identity — with a reconstruction fallback
// for observers who never saw the sever. papermold re-judges either way.

import { describe, expect, test } from "vitest";
import { canonicalizeBody } from "paperfold";

import { MechMirror, reconstructVesselPatch } from "./damage";
import { buildMech } from "./mech";
import { isArmed, isFlightCapable, isMobile, isSensing, statusLines } from "./profiles";
import type { Fact } from "./protocol";

const severed = (vessel: string, id = 1): Fact => ({
  part_destroyed: { event_id: id, victim: "p1", vessel, by: "p2", at_ms: 0 },
});
const restored = (vessel: string, id = 2): Fact => ({
  part_restored: { event_id: id, player: "p1", vessel, at_ms: 0 },
});

const fullBody = () =>
  buildMech({ chassis: "biped", weapons: ["cannon", "mg"], armor: {}, modules: 0 });

describe("part_restored inverts the recorded destruction patch", () => {
  test("sever then restore is structurally the original body", () => {
    const body = fullBody();
    const m = new MechMirror(body);
    expect(m.applyFact(severed("head"))).toBe(true);
    expect("head" in m.body.vessels).toBe(false);
    expect(m.applyFact(restored("head"))).toBe(true);
    expect(canonicalizeBody(m.body)).toEqual(canonicalizeBody(body));
  });

  test("a regrown arm carries its weapon back (inverse of a lawful delete)", () => {
    const m = new MechMirror(fullBody());
    m.applyFact(severed("arm-l"));
    expect(isArmed(m.body)).toBe(true); // arm-r still armed
    m.applyFact(severed("arm-r", 3));
    expect(isArmed(m.body)).toBe(false);
    m.applyFact(restored("arm-l", 4));
    const weapon = m.body.vessels["arm-l"]?.contains?.find((e) => e.kind === "weapon");
    expect(weapon?.type).toBe("cannon");
    expect(isArmed(m.body)).toBe(true);
  });

  test("multiple severs restore in any order, each from its own patch", () => {
    const body = fullBody();
    const m = new MechMirror(body);
    m.applyFact(severed("pack", 1));
    m.applyFact(severed("leg-l", 2));
    m.applyFact(restored("leg-l", 3));
    m.applyFact(restored("pack", 4));
    expect(canonicalizeBody(m.body)).toEqual(canonicalizeBody(body));
  });

  test("history records the inverse patch; stale restores are no-ops", () => {
    const m = new MechMirror(fullBody());
    m.applyFact(severed("head"));
    const len = m.history.length;
    m.applyFact(restored("head"));
    expect(m.history.length).toBe(len + 1);
    // duplicate restore: vessel already back, fact ignored
    expect(m.applyFact(restored("head", 9))).toBe(false);
    expect(m.history.length).toBe(len + 1);
  });
});

describe("fallback reconstruction for unseen severs", () => {
  test("an observer who joined late still regrows the vessel", () => {
    // mirror built from a body ALREADY missing its head — no recorded patch
    const withHead = fullBody();
    const late = new MechMirror(withHead);
    late.applyFact(severed("head"));
    const observer = new MechMirror(late.body); // fresh mirror, empty history
    expect(observer.severedAt.size).toBe(0);
    expect(observer.applyFact(restored("head"))).toBe(true);
    expect("head" in observer.body.vessels).toBe(true);
    expect(isSensing(observer.body)).toBe(true);
  });

  test("reconstructVesselPatch refuses stale and unanchorable vessels", () => {
    const body = fullBody();
    expect(reconstructVesselPatch(body, "head")).toBeNull(); // already there
    const m = new MechMirror(body);
    m.applyFact(severed("head"));
    m.applyFact(severed("pack", 2));
    // pack anchors on the head; with both gone the pack cannot reconstruct
    const headless = new MechMirror(m.body);
    expect(reconstructVesselPatch(headless.body, "pack")).toBeNull();
    // but the server regrows head first (REGROW_ORDER), unblocking the pack
    headless.applyFact(restored("head"));
    expect(reconstructVesselPatch(headless.body, "pack")).not.toBeNull();
    expect(headless.applyFact(restored("pack", 3))).toBe(true);
  });
});

describe("papermold re-judges on regrowth", () => {
  test("SENSORS OFFLINE un-flips when the head regrows", () => {
    const m = new MechMirror(fullBody());
    m.applyFact(severed("head"));
    expect(isSensing(m.body)).toBe(false);
    expect(statusLines(m.body, "biped")).toContain("SENSORS OFFLINE");
    m.applyFact(restored("head"));
    expect(isSensing(m.body)).toBe(true);
    expect(statusLines(m.body, "biped")).not.toContain("SENSORS OFFLINE");
  });

  test("thrusters and mobility judgments un-flip too", () => {
    const m = new MechMirror(fullBody());
    m.applyFact(severed("pack", 1));
    m.applyFact(severed("leg-l", 2));
    m.applyFact(severed("leg-r", 3));
    expect(isFlightCapable(m.body)).toBe(false);
    expect(isMobile(m.body, "biped")).toBe(false);
    m.applyFact(restored("pack", 4));
    m.applyFact(restored("leg-l", 5));
    expect(isFlightCapable(m.body)).toBe(true);
    expect(isMobile(m.body, "biped")).toBe(true); // one leg is mobile enough
  });
});
