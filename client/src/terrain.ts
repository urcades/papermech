// Destructible terrain, the paper* half. Every destructible structure is
// ALSO a paperdoll body (root vessel + one vessel per voxel; flat, no
// ports) so terrain damage rides the exact relay mechs use: the server
// counts voxel HP -> TerrainDestroyed facts -> every client derives the
// same deterministic paperfold deleteVessel patch -> papermold judges
// "standing" per structure. Rendering reads the mirror; game states are
// conformance flips.

import type { Body } from "paperdoll";
import type { PaperfoldDocument } from "paperfold";
import { applyPatch, diffBodies } from "paperfold";
import type { PapermoldDocument } from "papermold";
import { PAPERMOLD_PROTOCOL, conforms } from "papermold";

import type { Fact } from "./protocol";

// Mirrors server model.rs — keep in sync.
export const VOXEL_SIZE = 2;
export const DESTRUCTIBLE_MAX_HY = 14;

/** A burst of this many voxel losses in one structure reads as a collapse. */
export const CASCADE_FEED_MIN = 8;

/**
 * Group one Event message's terrain facts by structure. A structure losing
 * several voxels in the same message is a collapse cascade (the server's
 * support check fells them in one tick): the renderer animates those as
 * falling debris and, at CASCADE_FEED_MIN+, posts a feed line.
 */
export function groupTerrainFacts(facts: Fact[]): Map<string, string[]> {
  const out = new Map<string, string[]>();
  for (const f of facts) {
    if (!("terrain_destroyed" in f)) continue;
    const { structure, voxel } = f.terrain_destroyed;
    const list = out.get(structure) ?? [];
    list.push(voxel);
    out.set(structure, list);
  }
  return out;
}

/** One CITY row: (x, y-center, z, hx, hy, hz). */
export type CityTuple = [number, number, number, number, number, number];

export function isDestructible(t: CityTuple): boolean {
  return t[4] <= DESTRUCTIBLE_MAX_HY;
}

/** Grid dims: ceil(extent / VOXEL_SIZE) per axis, min 1 — mirrors sim.rs. */
export function structureDims(t: CityTuple): [number, number, number] {
  const n = (e: number) => Math.max(1, Math.ceil(e / VOXEL_SIZE));
  return [n(t[3] * 2), n(t[4] * 2), n(t[5] * 2)];
}

/** Per-axis actual cell size (extent / dims, nominally VOXEL_SIZE). */
export function cellSize(t: CityTuple): [number, number, number] {
  const d = structureDims(t);
  return [(t[3] * 2) / d[0], (t[4] * 2) / d[1], (t[5] * 2) / d[2]];
}

export function voxelId(i: number, j: number, k: number): string {
  return `vx-${i}-${j}-${k}`;
}

/** World-space center of voxel (i, j, k). */
export function voxelCenter(t: CityTuple, i: number, j: number, k: number): { x: number; y: number; z: number } {
  const [cx, cy, cz] = cellSize(t);
  return {
    x: t[0] - t[3] + (i + 0.5) * cx,
    y: t[1] - t[4] + (j + 0.5) * cy,
    z: t[2] - t[5] + (k + 0.5) * cz,
  };
}

/** All voxel ids of a structure, in the server's k-outer/i-inner order. */
export function allVoxelIds(t: CityTuple): string[] {
  const [nx, ny, nz] = structureDims(t);
  const out: string[] = [];
  for (let k = 0; k < nz; k++)
    for (let j = 0; j < ny; j++)
      for (let i = 0; i < nx; i++) out.push(voxelId(i, j, k));
  return out;
}

/**
 * The structure as a paperdoll body: a root "base" vessel plus one vessel
 * per voxel. Deliberately flat — buildings have no articulation, so no
 * ports; a flat body is still kernel-valid (verified in tests via
 * parseDocument) and gives paperfold real vessels to delete.
 */
export function buildTerrainBody(t: CityTuple): Body {
  const vessels: Record<string, object> = { base: {} };
  for (const id of allVoxelIds(t)) vessels[id] = {};
  return { root: "base", vessels } as Body;
}

/**
 * The deterministic patch a voxel loss implies at `body`, or null when the
 * voxel is already gone (duplicate/stale fact). Same diffBodies flow as
 * mech part_destroyed in damage.ts.
 */
export function voxelLossPatch(body: Body, voxel: string): PaperfoldDocument | null {
  if (!(voxel in body.vessels)) return null;
  const after: Body = structuredClone(body) as Body;
  delete after.vessels[voxel];
  const d = diffBodies(body, after);
  if (!d.ok) throw new Error(`unlawful terrain diff for ${voxel}`);
  return d.value;
}

/** Fact wrapper over voxelLossPatch; null for non-terrain facts. */
export function terrainToPatch(fact: Fact, body: Body): PaperfoldDocument | null {
  if (!("terrain_destroyed" in fact)) return null;
  return voxelLossPatch(body, fact.terrain_destroyed.voxel);
}

/** papermold profiles for one structure: standing = at least 1 voxel left. */
export function terrainProfiles(t: CityTuple): PapermoldDocument {
  return {
    protocol: PAPERMOLD_PROTOCOL,
    profiles: {
      standing: {
        atLeast: { n: 1, of: allVoxelIds(t).map((vessel) => ({ vessel, check: { exists: true as const } })) },
      },
    },
  } as PapermoldDocument;
}

export type StructureState = "intact" | "breached" | "destroyed";

/**
 * A destructible structure's client-side structural mirror, the terrain
 * sibling of MechMirror: body + patch history, judged by papermold.
 */
export class TerrainMirror {
  body: Body;
  history: PaperfoldDocument[] = [];
  private profiles: PapermoldDocument;
  private total: number;

  constructor(
    public readonly id: string,
    public readonly tuple: CityTuple,
  ) {
    this.body = buildTerrainBody(tuple);
    this.profiles = terrainProfiles(tuple);
    this.total = allVoxelIds(tuple).length;
  }

  /** Remove one voxel by id; returns true when structure changed. */
  removeVoxel(voxel: string): boolean {
    const patch = voxelLossPatch(this.body, voxel);
    if (!patch) return false;
    const r = applyPatch(this.body, patch);
    if (!r.ok) throw new Error(`terrain patch refused: ${r.errors.map((e) => e.message).join("; ")}`);
    this.body = r.value;
    this.history.push(patch);
    return true;
  }

  /** Apply one fact (terrain_destroyed for this structure only). */
  applyFact(fact: Fact): boolean {
    if (!("terrain_destroyed" in fact) || fact.terrain_destroyed.structure !== this.id) return false;
    return this.removeVoxel(fact.terrain_destroyed.voxel);
  }

  voxelPresent(voxel: string): boolean {
    return voxel in this.body.vessels;
  }

  /** papermold judgment: standing (>=1 voxel) or leveled. */
  isStanding(): boolean {
    return conforms(this.body, this.profiles, "standing");
  }

  /** intact -> breached (some voxels lost) -> destroyed (none left). */
  state(): StructureState {
    if (!this.isStanding()) return "destroyed";
    const remaining = Object.keys(this.body.vessels).length - 1; // minus base
    return remaining === this.total ? "intact" : "breached";
  }
}
