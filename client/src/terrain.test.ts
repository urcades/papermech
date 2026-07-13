import { describe, expect, test } from "vitest";
import { applyPatch, canonicalizeBody, invertPatch } from "paperfold";
import type { Body } from "paperdoll";

import { validateBody } from "./mech";
import {
  CASCADE_FEED_MIN,
  TerrainMirror,
  allVoxelIds,
  buildTerrainBody,
  cellSize,
  groupTerrainFacts,
  isDestructible,
  structureDims,
  terrainToPatch,
  voxelCenter,
  voxelId,
  type CityTuple,
} from "./terrain";
import type { Fact } from "./protocol";

// the sim.rs test wall: x [-1,1], y [0,4], z [2,4] -> 1x2x1 voxels
const WALL: CityTuple = [0, 2, 3, 1, 2, 1];
// a small building like the CITY lower stock
const HUT: CityTuple = [18, 6, 32, 4, 6, 4];
// a catwalk deck
const DECK: CityTuple = [14, 20.5, 0, 2, 0.5, 10];
// a tall tower — indestructible
const TOWER: CityTuple = [0, 27, 34, 8, 27, 6];

const destroyed = (structure: string, voxel: string): Fact => ({
  terrain_destroyed: { event_id: 9, structure, voxel, by: "p1", at_ms: 0 },
});

const canon = (b: Body) => JSON.parse(JSON.stringify(canonicalizeBody(b)));

describe("voxel grid mirrors the server", () => {
  test("destructibility predicate: lower/mid + catwalks yes, towers no", () => {
    expect(isDestructible(WALL)).toBe(true);
    expect(isDestructible(HUT)).toBe(true);
    expect(isDestructible(DECK)).toBe(true);
    expect(isDestructible(TOWER)).toBe(false);
  });

  test("dims, cell sizes and centers match sim.rs derivation", () => {
    expect(structureDims(WALL)).toEqual([1, 2, 1]);
    expect(structureDims(HUT)).toEqual([4, 6, 4]);
    expect(structureDims(DECK)).toEqual([2, 1, 10]);
    expect(cellSize(WALL)).toEqual([2, 2, 2]);
    // wall upper voxel center: x 0, y 3, z 3
    expect(voxelCenter(WALL, 0, 1, 0)).toEqual({ x: 0, y: 3, z: 3 });
    expect(voxelId(1, 0, 3)).toBe("vx-1-0-3");
    expect(allVoxelIds(WALL)).toEqual(["vx-0-0-0", "vx-0-1-0"]);
  });
});

describe("terrain bodies are paperdoll-valid", () => {
  test.each([["wall", WALL], ["hut", HUT], ["deck", DECK]] as [string, CityTuple][])(
    "%s parses as a kernel-valid flat body",
    (_n, t) => {
      const body = buildTerrainBody(t);
      expect(validateBody(body)).toEqual([]);
      expect(body.root).toBe("base");
      expect(Object.keys(body.vessels).length).toBe(allVoxelIds(t).length + 1);
    },
  );
});

describe("TerrainDestroyed -> lawful deleteVessel patch", () => {
  test("patch applies, body stays valid, invert round-trips to identity", () => {
    const body = buildTerrainBody(WALL);
    const patch = terrainToPatch(destroyed("wall-0", "vx-0-1-0"), body)!;
    expect(patch).not.toBeNull();
    const fwd = applyPatch(body, patch);
    expect(fwd.ok).toBe(true);
    if (!fwd.ok) return;
    expect(validateBody(fwd.value)).toEqual([]);
    expect("vx-0-1-0" in fwd.value.vessels).toBe(false);
    const back = applyPatch(fwd.value, invertPatch(patch));
    expect(back.ok).toBe(true);
    if (back.ok) expect(canon(back.value)).toEqual(canon(body));
  });

  test("non-terrain facts and already-missing voxels patch nothing", () => {
    const body = buildTerrainBody(WALL);
    expect(terrainToPatch({ spawn: { event_id: 1, player: "a", at_ms: 0 } }, body)).toBeNull();
    const m = new TerrainMirror("wall-0", WALL);
    expect(m.applyFact(destroyed("wall-0", "vx-0-0-0"))).toBe(true);
    expect(m.applyFact(destroyed("wall-0", "vx-0-0-0"))).toBe(false); // stale
    expect(m.applyFact(destroyed("other", "vx-0-1-0"))).toBe(false); // not ours
    expect(m.history.length).toBe(1);
  });
});

describe("papermold standing judgment flips", () => {
  test("intact -> breached -> destroyed as voxels fall", () => {
    const m = new TerrainMirror("wall-0", WALL);
    expect(m.state()).toBe("intact");
    expect(m.isStanding()).toBe(true);
    m.applyFact(destroyed("wall-0", "vx-0-1-0"));
    expect(m.state()).toBe("breached");
    expect(m.isStanding()).toBe(true);
    m.applyFact(destroyed("wall-0", "vx-0-0-0"));
    expect(m.isStanding()).toBe(false);
    expect(m.state()).toBe("destroyed");
  });
});

describe("collapse cascade batching", () => {
  test("groups one Event message's terrain facts by structure", () => {
    const facts: Fact[] = [
      destroyed("bldg-1", "vx-0-0-0"),
      { spawn: { event_id: 2, player: "a", at_ms: 0 } },
      ...Array.from({ length: 9 }, (_, j) => destroyed("bldg-1", voxelId(0, j + 1, 0))),
      destroyed("bldg-2", "vx-3-0-3"),
    ];
    const groups = groupTerrainFacts(facts);
    expect(groups.get("bldg-1")?.length).toBe(10);
    expect(groups.get("bldg-2")).toEqual(["vx-3-0-3"]);
    // bldg-1 crosses the collapse feed threshold; bldg-2 does not
    expect((groups.get("bldg-1")?.length ?? 0) >= CASCADE_FEED_MIN).toBe(true);
    expect((groups.get("bldg-2")?.length ?? 0) >= CASCADE_FEED_MIN).toBe(false);
    // mid-tier buildings (hy up to 14) are now destructible
    expect(isDestructible([14, 11, 14, 5, 11, 5])).toBe(true);
    expect(isDestructible([-14, 14, 14, 5, 14, 5])).toBe(true);
  });
});
