// Pure chronicle logic: fact-walk -> per-mech structural reconstruction.

import { describe, expect, it } from "vitest";

import { chronicleState, defaultChronicleBody, describeFact } from "./chronicle";
import { bodyDiagramSvg } from "./diagram";
import type { Fact } from "./protocol";

let id = 0;
const bind = (player: string, name: string): Fact => ({ name_bound: { event_id: ++id, player, name, at_ms: id } });
const spawn = (player: string): Fact => ({ spawn: { event_id: ++id, player, at_ms: id } });
const despawn = (player: string): Fact => ({ despawn: { event_id: ++id, player, at_ms: id } });
const kill = (killer: string, victim: string): Fact => ({ kill: { event_id: ++id, killer, victim, at_ms: id } });
const sever = (victim: string, vessel: string, by = "p9"): Fact => ({
  part_destroyed: { event_id: ++id, victim, vessel, by, at_ms: id },
});

describe("chronicleState", () => {
  it("spawn creates a fresh default biped body", () => {
    const facts = [bind("p1", "alice"), spawn("p1")];
    const st = chronicleState(facts, facts.length);
    const p1 = st.get("p1")!;
    expect(p1.name).toBe("alice");
    expect(p1.alive).toBe(true);
    expect(Object.keys(p1.mirror!.body.vessels)).toEqual(
      expect.arrayContaining(["core", "arm-l", "arm-r", "leg-l", "leg-r", "head", "pack"]),
    );
  });

  it("part_destroyed severs the vessel through the paperfold relay", () => {
    const facts = [bind("p1", "alice"), spawn("p1"), sever("p1", "arm-l")];
    const st = chronicleState(facts, facts.length);
    expect("arm-l" in st.get("p1")!.mirror!.body.vessels).toBe(false);
    // scrubbing back before the severing shows the arm again
    const earlier = chronicleState(facts, 2);
    expect("arm-l" in earlier.get("p1")!.mirror!.body.vessels).toBe(true);
  });

  it("kill marks dead and inserts the dead status element", () => {
    const facts = [bind("p1", "alice"), spawn("p1"), kill("p2", "p1")];
    const p1 = chronicleState(facts, facts.length).get("p1")!;
    expect(p1.alive).toBe(false);
    expect(p1.mirror!.body.vessels["core"].contains?.some((e) => e.type === "dead")).toBe(true);
  });

  it("unlawful facts against the stand-in body are skipped, not fatal", () => {
    // a quad leg never exists on the biped stand-in
    const facts = [spawn("p1"), sever("p1", "leg-fl"), sever("p1", "leg-fl")];
    expect(() => chronicleState(facts, facts.length)).not.toThrow();
    expect(chronicleState(facts, facts.length).get("p1")!.alive).toBe(true);
  });

  it("slot reuse: the same slot renames across despawn/rebind", () => {
    const facts = [bind("p1", "alice"), spawn("p1"), despawn("p1"), bind("p1", "bob"), spawn("p1")];
    expect(chronicleState(facts, 2).get("p1")!.name).toBe("alice");
    const later = chronicleState(facts, facts.length).get("p1")!;
    expect(later.name).toBe("bob");
    expect(later.present).toBe(true);
    // mid-gap: departed
    expect(chronicleState(facts, 3).get("p1")!.present).toBe(false);
  });
});

describe("describeFact", () => {
  it("substitutes pilot names for slots", () => {
    const f = kill("p1", "p2");
    expect(describeFact(f, (s) => (s === "p1" ? "alice" : "bob"))).toBe("alice destroyed bob");
  });
});

describe("bodyDiagramSvg (shared helper)", () => {
  it("renders every vessel of the default body as a labelled box", () => {
    const svg = bodyDiagramSvg(defaultChronicleBody(), { core: 300 });
    for (const v of ["core", "arm-l", "arm-r", "leg-l", "leg-r", "head", "pack", "hips"]) {
      expect(svg).toContain(`>${v}</text>`);
    }
    expect(svg).toContain("300"); // hp shown
    expect(svg.startsWith("<svg")).toBe(true);
  });
});
