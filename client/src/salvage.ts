// paperchain layer: dropped parts and mechs form a scene; "salvageable-by"
// relations (law: fromMax 1 — a part can only be claimable by one mech at a
// time) drive the in-range list. The scene is validated protocol structure,
// not an if-statement pile.

import type { Body } from "paperdoll";
import type { Relation, Scene } from "paperchain";
import { PAPERCHAIN_PROTOCOL, parseScene } from "paperchain";

import { ARMOR_MAX_PER_VESSEL, CHASSIS_LEGS } from "./mech";
import type { Snapshot, Vec3 } from "./protocol";

export const SALVAGE_RANGE = 4.5; // Chebyshev; mirrors server model.rs

// `ammo` is optional: the wire's dropped-part entries currently carry only
// id/kind/pos — if the server ever adds remaining rounds, the salvage list
// will surface them; until then nothing is shown (never invent data).
export type NearbyPart = { id: number; kind: string; pos: Vec3; ammo?: number | null };

function partBody(): Body {
  return { root: "shell", vessels: { shell: {} } };
}

function inRange(a: Vec3, b: Vec3): boolean {
  return Math.max(Math.abs(a.x - b.x), Math.abs(a.z - b.z)) <= SALVAGE_RANGE;
}

/**
 * Build the salvage scene for one observer: every dropped part is a body;
 * parts within the observer's 3x3 zone get a `salvageable-by` relation to
 * the observer's core. Throws never — an invalid scene returns [] nearby.
 */
export function buildSalvageScene(myId: string, myBody: Body, myPos: Vec3, snap: Snapshot): Scene {
  const bodies: Record<string, Body> = { [myId]: myBody };
  const relations: Relation[] = [];
  for (const p of snap.parts ?? []) {
    const name = `part-${p.id}`;
    bodies[name] = partBody();
    if (inRange(p.pos, myPos)) {
      relations.push({ kind: "salvageable-by", from: `${name}/shell`, to: `${myId}/core` });
    }
  }
  return {
    protocol: PAPERCHAIN_PROTOCOL,
    bodies,
    kinds: { "salvageable-by": { fromMax: 1, irreflexive: true } },
    relations,
  };
}

/** Part ids the observer may claim, read back off the validated scene. */
export function salvageableIds(myId: string, myBody: Body, myPos: Vec3, snap: Snapshot): number[] {
  const scene = buildSalvageScene(myId, myBody, myPos, snap);
  const parsed = parseScene(scene);
  if (!parsed.ok) return [];
  return parsed.value.relations
    .filter((r) => r.kind === "salvageable-by" && r.to.startsWith(`${myId}/`))
    .map((r) => Number(r.from.split("/")[0].slice("part-".length)));
}

/** Legal attach targets for a part kind against the observer's live body. */
export function legalTargets(kind: string, body: Body): string[] {
  if (kind === "ammo") return ["use"]; // instant: feeds both magazines
  if (kind === "battery") return ["core"]; // structural module install
  if (kind === "plate") {
    return Object.entries(body.vessels)
      .filter(([name, v]) => {
        if (name === "hips" || name === "rear") return false;
        if (name === "head" || name === "pack") return false; // precision targets stay soft
        if (name === "shield-gen" || name === "fuel-tank") return false; // subsystems stay soft too
        const plates = (v.contains ?? []).filter((e) => e.kind === "armor").length;
        return plates < ARMOR_MAX_PER_VESSEL;
      })
      .map(([name]) => name);
  }
  // weapons: an arm hardpoint whose vessel is not currently alive
  return ["arm-l", "arm-r"].filter((arm) => !(arm in body.vessels));
}

/** All vessels a chassis could ever have — used by the inventory diagram. */
export function chassisVessels(chassis: keyof typeof CHASSIS_LEGS): string[] {
  return ["core", "arm-l", "arm-r", ...CHASSIS_LEGS[chassis]];
}
