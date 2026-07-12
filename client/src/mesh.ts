// Body document -> three.js geometry. No modeled assets: every vessel in
// the paperdoll body becomes one flat-shaded primitive, so when a paperfold
// patch deletes a vessel the rebuilt mesh is visibly missing that part.
// Placement mirrors the server's hitbox table in sim.rs — keep them in sync.

import * as THREE from "three";
import type { Body } from "paperdoll";

import type { ChassisKind } from "./mech";

export const CORE_HEIGHT: Record<ChassisKind, number> = { biped: 3.0, quad: 2.5, tracked: 2.0 };

type Box = { x: number; y: number; z: number; hx: number; hy: number; hz: number };

/** Per-vessel placement (center + half extents), matching sim.rs. */
export function vesselBox(vessel: string, chassis: ChassisKind): Box {
  const h = CORE_HEIGHT[chassis];
  const table: Record<string, Box> = {
    core: { x: 0, y: h, z: 0, hx: 1, hy: 1, hz: 1 },
    // +x renders screen-left for the wielder; matches sim.rs hitboxes
    "arm-l": { x: 1.5, y: h, z: 0, hx: 0.5, hy: 0.5, hz: 1 },
    "arm-r": { x: -1.5, y: h, z: 0, hx: 0.5, hy: 0.5, hz: 1 },
    "leg-l": { x: -0.6, y: 1.5, z: 0, hx: 0.4, hy: 1.5, hz: 0.4 },
    "leg-r": { x: 0.6, y: 1.5, z: 0, hx: 0.4, hy: 1.5, hz: 0.4 },
    "leg-fl": { x: -1.2, y: 1.25, z: 1.2, hx: 0.4, hy: 1.25, hz: 0.4 },
    "leg-fr": { x: 1.2, y: 1.25, z: 1.2, hx: 0.4, hy: 1.25, hz: 0.4 },
    "leg-bl": { x: -1.2, y: 1.25, z: -1.2, hx: 0.4, hy: 1.25, hz: 0.4 },
    "leg-br": { x: 1.2, y: 1.25, z: -1.2, hx: 0.4, hy: 1.25, hz: 0.4 },
    treads: { x: 0, y: 0.5, z: 0, hx: 1.5, hy: 0.5, hz: 2 },
    // structural hubs: small connectors, purely cosmetic
    hips: { x: 0, y: h - 1.4, z: 0, hx: 0.7, hy: 0.3, hz: 0.7 },
    rear: { x: 0, y: h - 1.4, z: -1.0, hx: 0.6, hy: 0.25, hz: 0.6 },
  };
  return table[vessel] ?? { x: 0, y: h + 1.4, z: 0, hx: 0.4, hy: 0.4, hz: 0.4 };
}

/**
 * Compile a body into a Group with one named child mesh per vessel.
 * Rebuild-on-patch: callers replace the whole group when structure changes.
 */
export function compileMesh(body: Body, chassis: ChassisKind, tint: number): THREE.Group {
  const group = new THREE.Group();
  const material = new THREE.MeshLambertMaterial({ color: tint, flatShading: true });
  const darker = new THREE.MeshLambertMaterial({
    color: new THREE.Color(tint).multiplyScalar(0.6),
    flatShading: true,
  });
  for (const vessel of Object.keys(body.vessels)) {
    const b = vesselBox(vessel, chassis);
    const geo = new THREE.BoxGeometry(b.hx * 2, b.hy * 2, b.hz * 2);
    const isStructure = vessel === "hips" || vessel === "rear";
    const mesh = new THREE.Mesh(geo, isStructure ? darker : material);
    mesh.position.set(b.x, b.y, b.z);
    mesh.name = vessel;
    group.add(mesh);
    // a weapon barrel makes armed arms readable at a glance
    const hasWeapon = (body.vessels[vessel].contains ?? []).some((e) => e.kind === "weapon");
    if (hasWeapon) {
      const barrel = new THREE.Mesh(new THREE.BoxGeometry(0.3, 0.3, 2.2), darker);
      barrel.position.set(b.x, b.y, b.z + b.hz + 1.1);
      barrel.name = `${vessel}-barrel`;
      group.add(barrel);
    }
  }
  return group;
}
