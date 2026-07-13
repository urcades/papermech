// The reification relay, client half: server facts -> deterministic
// paperfold patches. Every client derives the same patch from the same
// fact, so bodies stay consistent without shipping structure over the wire.
// Patch history is retained per mech (killcam-by-invertPatch later).

import type { Body } from "paperdoll";
import type { PaperfoldDocument } from "paperfold";
import { PAPERFOLD_PROTOCOL, applyPatch, diffBodies } from "paperfold";

import type { Fact } from "./protocol";

/**
 * Map a fact to the patch it implies at `body`, or null when the fact has
 * no structural consequence (plain damage, spawns).
 *
 * - part_destroyed: delete the vessel and any port on a surviving vessel
 *   that pointed at it (diffBodies generates the lawful entry set; a
 *   severed arm takes its mounted weapon with it for free).
 * - kill: insert the dead status element into the core.
 * - ejected: remove the crew element from the core — the paperfold
 *   reification of the pilot leaving; papermold "crewed" flips false.
 */
export function factToPatch(fact: Fact, body: Body): PaperfoldDocument | null {
  if ("ejected" in fact) {
    const after: Body = structuredClone(body) as Body;
    const core = after.vessels["core"];
    if (!core?.contains?.some((e) => e.kind === "crew")) return null; // already uncrewed
    (core as { contains?: unknown[] }).contains = core.contains!.filter((e) => e.kind !== "crew");
    const d = diffBodies(body, after);
    if (!d.ok) throw new Error("unlawful eject diff");
    return d.value;
  }
  if ("part_destroyed" in fact) {
    const vessel = fact.part_destroyed.vessel;
    // a husk's core being demolished has no lawful patch against a rooted
    // body (the root vessel cannot be deleted) — and the pilot is already
    // out, so the mirror simply stops mattering
    if (vessel === "core") return null;
    if (!(vessel in body.vessels)) return null; // already gone
    const after: Body = structuredClone(body) as Body;
    delete after.vessels[vessel];
    for (const v of Object.values(after.vessels)) {
      if (!v.ports) continue;
      for (const [side, addr] of Object.entries(v.ports)) {
        if (addr && addr.vessel === vessel) delete (v.ports as Record<string, unknown>)[side];
      }
    }
    const d = diffBodies(body, after);
    if (!d.ok) throw new Error(`unlawful part_destroyed diff for ${vessel}`);
    return d.value;
  }
  if ("salvaged" in fact) {
    const { part_id, kind, vessel } = fact.salvaged;
    if (kind === "ammo") return null; // consumable: numeric only, no structure
    if (kind === "battery") {
      return {
        protocol: PAPERFOLD_PROTOCOL,
        patch: [
          {
            op: "insertElement",
            vesselId: "core",
            index: 0,
            element: { kind: "module", type: "battery", id: `salvage-${part_id}` },
          },
        ],
      } as PaperfoldDocument;
    }
    if (kind === "plate") {
      return {
        protocol: PAPERFOLD_PROTOCOL,
        patch: [
          {
            op: "insertElement",
            vesselId: vessel,
            index: 0,
            element: { kind: "armor", type: "plate", id: `salvage-${part_id}` },
          },
        ],
      } as PaperfoldDocument;
    }
    // weapon: re-grow the arm vessel, ported to the core, carrying the gun
    if (vessel in body.vessels) return null; // stale/duplicate fact
    const coreSide = vessel === "arm-l" ? "left" : "right";
    const armSide = vessel === "arm-l" ? "right" : "left";
    const after: Body = structuredClone(body) as Body;
    (after.vessels as Record<string, unknown>)[vessel] = {
      ports: { [armSide]: { vessel: "core", side: coreSide } },
      contains: [{ kind: "weapon", type: kind, id: `salvage-${part_id}` }],
    };
    const corePorts = (after.vessels["core"].ports ?? {}) as Record<string, unknown>;
    corePorts[coreSide] = { vessel, side: armSide };
    (after.vessels["core"] as { ports?: unknown }).ports = corePorts;
    const d = diffBodies(body, after);
    if (!d.ok) throw new Error(`unlawful salvage diff for ${vessel}`);
    return d.value;
  }
  if ("kill" in fact) {
    return {
      protocol: PAPERFOLD_PROTOCOL,
      patch: [
        { op: "insertElement", vesselId: "core", index: 0, element: { kind: "status", type: "dead", id: "dead" } },
      ],
    } as PaperfoldDocument;
  }
  return null;
}

/**
 * A mech's client-side structural mirror: the current body plus the patch
 * history that produced it. Reset wholesale on (re)spawn.
 */
export class MechMirror {
  body: Body;
  history: PaperfoldDocument[] = [];

  constructor(body: Body) {
    this.body = structuredClone(body) as Body;
  }

  /** Apply one fact; returns true when the body structurally changed. */
  applyFact(fact: Fact): boolean {
    const patch = factToPatch(fact, this.body);
    if (!patch) return false;
    const r = applyPatch(this.body, patch);
    if (!r.ok) throw new Error(`patch refused: ${r.errors.map((e) => e.message).join("; ")}`);
    this.body = r.value;
    this.history.push(patch);
    return true;
  }

  respawn(body: Body): void {
    this.body = structuredClone(body) as Body;
    this.history = [];
  }
}
