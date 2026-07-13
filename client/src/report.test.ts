import { describe, expect, test } from "vitest";
import { PAPER_DOLL_PROTOCOL, parseDocument } from "paperdoll";
import type { Body } from "paperdoll";

import { MechMirror } from "./damage";
import { bodyDiagramSvg } from "./diagram";
import { buildMech, type ChassisKind, type GarageConfig } from "./mech";
import { composeHistory, lifeReport, lifeStates, stepCaption } from "./report";
import type { Fact } from "./protocol";

const cfg = (chassis: ChassisKind, w0: GarageConfig["weapons"][0] = "cannon", w1: GarageConfig["weapons"][1] = null): GarageConfig => ({
  chassis,
  weapons: [w0, w1],
  armor: {},
  modules: 0,
});

const partDestroyed = (vessel: string): Fact => ({
  part_destroyed: { event_id: 1, victim: "p1", vessel, by: "p2", at_ms: 0 },
});
const salvaged = (kind: string, vessel: string, part_id = 7): Fact => ({
  salvaged: { event_id: 3, player: "p1", part_id, kind, vessel, at_ms: 0 },
});
const killFact: Fact = { kill: { event_id: 2, killer: "p2", victim: "p1", at_ms: 0 } };

/** A full dramatic life: lose the cannon arm, salvage an mg back, die. */
function dramaticLife(): { initial: Body; mirror: MechMirror } {
  const initial = buildMech(cfg("biped", "cannon", null));
  const mirror = new MechMirror(initial);
  mirror.applyFact(partDestroyed("arm-l"));
  mirror.applyFact(salvaged("mg", "arm-l"));
  mirror.applyFact(salvaged("plate", "core", 8));
  mirror.applyFact(killFact);
  return { initial, mirror };
}

describe("lifeReport", () => {
  test("sever + salvage + kill compose into humane lines", () => {
    const { initial, mirror } = dramaticLife();
    expect(mirror.history.length).toBe(4);
    const lines = lifeReport(initial, mirror.history);
    expect(lines.some((l) => l.startsWith("lost:") && l.includes("arm-l (cannon)"))).toBe(true);
    expect(lines.some((l) => l.startsWith("grafted:") && l.includes("mg onto arm-l"))).toBe(true);
    expect(lines.some((l) => l.includes("armor gained: +1 plate on core"))).toBe(true);
    expect(lines[lines.length - 1]).toBe("status: DESTROYED");
  });

  test("a zero-patch life is unscathed", () => {
    const initial = buildMech(cfg("quad"));
    expect(lifeReport(initial, [])).toEqual(["unscathed — no structural change"]);
    expect(composeHistory([]).patch).toEqual([]);
  });

  test("unknown ops become a generic line, never a throw", () => {
    const initial = buildMech(cfg("biped"));
    const weird = { protocol: "paperfold/v1", patch: [{ op: "transmogrify" }] } as never;
    const lines = lifeReport(initial, [weird]);
    expect(lines).toContain("structural change: transmogrify");
  });

  test("the crew element in the core never leaks into or breaks the report", () => {
    const { initial, mirror } = dramaticLife();
    // initial bodies now carry the embedded pilot; composePatches flows are
    // untouched and the summarizer says nothing about the crew
    expect((initial.vessels["core"].contains ?? []).some((e) => e.kind === "crew")).toBe(true);
    const lines = lifeReport(initial, mirror.history);
    expect(lines.some((l) => l.includes("crew") || l.includes("pilot"))).toBe(false);
    expect(lines[lines.length - 1]).toBe("status: DESTROYED");
  });
});

describe("lifeStates", () => {
  test("replays [initial, ...steps, final] and every state is lawful paperdoll", () => {
    const { initial, mirror } = dramaticLife();
    const states = lifeStates(initial, mirror.history);
    expect(states.length).toBe(mirror.history.length + 1);
    for (const body of states) {
      const r = parseDocument({ protocol: PAPER_DOLL_PROTOCOL, body });
      expect(r.ok).toBe(true);
    }
    expect("arm-l" in states[0].vessels).toBe(true);
    expect("arm-l" in states[1].vessels).toBe(false); // severed
    expect("arm-l" in states[2].vessels).toBe(true); // re-grafted
    // final body matches the mirror's live body vessel set
    expect(Object.keys(states[states.length - 1].vessels).sort()).toEqual(
      Object.keys(mirror.body.vessels).sort(),
    );
  });

  test("captions derive from each step's patch", () => {
    const { mirror } = dramaticLife();
    expect(stepCaption(mirror.history[0])).toBe("arm-l severed");
    expect(stepCaption(mirror.history[1])).toBe("mg grafted onto arm-l");
    expect(stepCaption(mirror.history[2])).toBe("plate bolted onto core");
    expect(stepCaption(mirror.history[3])).toBe("core destroyed");
  });
});

describe("diagram helper", () => {
  test("renders every killcam state with one rect per vessel, no HP needed", () => {
    const { initial, mirror } = dramaticLife();
    for (const body of lifeStates(initial, mirror.history)) {
      const svg = bodyDiagramSvg(body);
      expect(svg.startsWith("<svg")).toBe(true);
      const rects = svg.match(/<rect /g)?.length ?? 0;
      expect(rects).toBe(Object.keys(body.vessels).length);
      expect(svg.includes("undefined</text>")).toBe(false);
    }
  });
});
