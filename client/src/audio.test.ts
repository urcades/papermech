// Pure spatialization math only — the WebAudio graph itself is untestable
// headless (no AudioContext in node) and Sfx methods no-op without one.

import { describe, expect, it } from "vitest";

import { distanceGain, spatialize } from "./audio";

const L = { x: 0, y: 0, z: 0 };

describe("distanceGain", () => {
  it("is full volume up close and clamped to 1", () => {
    expect(distanceGain(0)).toBeLessThanOrEqual(1);
    expect(distanceGain(0)).toBeGreaterThan(0.9);
  });

  it("decreases monotonically with distance", () => {
    // (the clamp keeps everything inside ~6 u at full volume)
    let prev = distanceGain(6);
    for (const d of [8, 12, 20, 40, 80]) {
      const g = distanceGain(d);
      expect(g).toBeLessThan(prev);
      prev = g;
    }
  });

  it("is near-silent far away and safe on junk input", () => {
    expect(distanceGain(200)).toBeLessThan(0.06);
    expect(distanceGain(-1)).toBe(0);
    expect(distanceGain(NaN)).toBe(0);
  });
});

describe("spatialize", () => {
  it("pans 0 for a source dead ahead (yaw 0 faces +z)", () => {
    const { pan } = spatialize(L, 0, { x: 0, y: 0, z: 10 });
    expect(pan).toBeCloseTo(0, 5);
  });

  it("pans opposite signs for sources on opposite sides", () => {
    const right = spatialize(L, 0, { x: 5, y: 0, z: 0 }).pan;
    const left = spatialize(L, 0, { x: -5, y: 0, z: 0 }).pan;
    expect(right).toBeCloseTo(-left, 5);
    expect(Math.abs(right)).toBeGreaterThan(0.3);
  });

  it("rotates with the listener yaw", () => {
    // a source at +x is dead ahead when the listener faces +x (yaw = pi/2)
    const { pan } = spatialize(L, Math.PI / 2, { x: 10, y: 0, z: 0 });
    expect(pan).toBeCloseTo(0, 5);
  });

  it("keeps pan in [-1,1] and gain falls with distance", () => {
    const near = spatialize(L, 1.2, { x: 3, y: 1, z: -2 });
    const far = spatialize(L, 1.2, { x: 30, y: 10, z: -20 });
    expect(Math.abs(near.pan)).toBeLessThanOrEqual(1);
    expect(far.gain).toBeLessThan(near.gain);
  });

  it("handles a source directly on the listener", () => {
    const s = spatialize(L, 0.4, { x: 0, y: 0, z: 0 });
    expect(s.pan).toBe(0);
    expect(Number.isFinite(s.gain)).toBe(true);
  });
});
