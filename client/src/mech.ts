// Garage logic: mechs are paperdoll bodies, built here and only here.
// Topology note: paperdoll allows at most four ports per vessel (one per
// side), so chassis legs hang off structural hub vessels ("hips", "rear").
// Hubs carry no HP server-side and are not hit targets.

import type { Body, Vessel, ContainedElement } from "paperdoll";
import { PAPER_DOLL_PROTOCOL, parseDocument } from "paperdoll";

export type ChassisKind = "biped" | "quad" | "tracked";
export type WeaponKind = "mg" | "cannon" | "rocket" | "blade" | "burst" | "laser" | "smg" | "aegis";

export const CHASSIS_COST: Record<ChassisKind, number> = { biped: 300, quad: 350, tracked: 350 };
export const WEAPON_COST: Record<WeaponKind, number> = {
  mg: 150,
  smg: 150,
  burst: 200,
  blade: 250,
  cannon: 250,
  rocket: 300,
  aegis: 300,
  laser: 350,
};
export const WEAPON_BLURB: Record<WeaponKind, string> = {
  mg: "hitscan, steady",
  smg: "hitscan, hosepipe",
  blade: "melee arc, energy",
  burst: "3-slug shotgun volley",
  cannon: "hitscan, heavy",
  rocket: "splash projectile",
  aegis: "2.5s damage bubble",
  laser: "hold to charge",
};
export const BALLISTIC: WeaponKind[] = ["mg", "smg", "burst", "cannon", "rocket"];
export const POWER_MODULE_COST = 100;
export const SHIELD_GEN_COST = 250;
export const FUEL_TANK_COST = 150;
export const POWER_MODULE_MAX = 2;
export const ARMOR_PLATE_COST = 50;
export const ARMOR_MAX_PER_VESSEL = 4;

export const CHASSIS_LEGS: Record<ChassisKind, string[]> = {
  biped: ["leg-l", "leg-r"],
  quad: ["leg-fl", "leg-fr", "leg-bl", "leg-br"],
  tracked: ["treads"],
};

/** Vessels that can carry armor plates for a given chassis. */
export function armorableVessels(chassis: ChassisKind): string[] {
  return ["core", ...CHASSIS_LEGS[chassis]];
}

export type GarageConfig = {
  chassis: ChassisKind;
  weapons: [WeaponKind | null, WeaponKind | null];
  /** vessel name -> plate count (0..4) */
  armor: Record<string, number>;
  /** heavy power modules in the core: +50 max energy, -0.5 speed each */
  modules?: number;
  /** pack-left overshield generator: 100-pt Halo-style shield pool */
  shieldGen?: boolean;
  /** pack-bottom fuel tank: cheaper jets, leaks and detonates when holed */
  fuelTank?: boolean;
};

/**
 * THE EMBEDDED-BODY SHOWCASE: every mech's core contains a crew element
 * whose `body` field is a complete, parseDocument-valid paperdoll body of
 * its own — a pilot vessel strapped to a life-support vessel. papermold's
 * ConformsToDemand recurses into it (see profiles.ts "crewed").
 */
export function pilotBody(): Body {
  return {
    root: "pilot",
    vessels: {
      pilot: { ports: { bottom: { vessel: "life-support", side: "top" } } },
      "life-support": { ports: { top: { vessel: "pilot", side: "bottom" } } },
    },
  };
}

export function crewElement(): ContainedElement {
  return { kind: "crew", type: "pilot", id: "pilot", body: pilotBody() };
}

export function buildCost(cfg: GarageConfig): number {
  let cost = CHASSIS_COST[cfg.chassis];
  for (const w of cfg.weapons) if (w) cost += WEAPON_COST[w];
  for (const n of Object.values(cfg.armor)) cost += n * ARMOR_PLATE_COST;
  cost += (cfg.modules ?? 0) * POWER_MODULE_COST;
  if (cfg.shieldGen) cost += SHIELD_GEN_COST;
  if (cfg.fuelTank) cost += FUEL_TANK_COST;
  return cost;
}

function armorPlates(vessel: string, n: number): ContainedElement[] {
  return Array.from({ length: n }, (_, i) => ({ kind: "armor", type: "plate", id: `${vessel}-plate-${i}` }));
}

export function buildMech(cfg: GarageConfig): Body {
  const armorOf = (v: string) => armorPlates(v, cfg.armor[v] ?? 0);
  const vessels: Record<string, Vessel> = {};
  const modules: ContainedElement[] = Array.from({ length: cfg.modules ?? 0 }, (_, i) => ({
    kind: "module",
    type: "power",
    id: `power-${i}`,
  }));
  // the pilot always rides in the core, free of charge (see crewElement)
  const core: Vessel = { ports: {}, contains: [crewElement(), ...armorOf("core"), ...modules] };
  vessels["core"] = core;

  // every frame carries a sensor head and a thruster pack — both are
  // precision dismemberment targets (blind / ground the mech)
  core.ports!.top = { vessel: "head", side: "bottom" };
  vessels["head"] = {
    ports: {
      bottom: { vessel: "core", side: "top" },
      left: { vessel: "pack", side: "right" },
    },
  };
  const pack: Vessel = { ports: { right: { vessel: "head", side: "left" } } };
  vessels["pack"] = pack;

  // optional pack-mounted subsystems (pack sides: right→head is taken,
  // left→shield-gen, top→fuel-tank, bottom stays free — 4-port legal).
  // NOTE: the tank rides pack.top, not pack.bottom: paperdoll's derived
  // layout puts pack.bottom on the same grid cell as arm-l (layout
  // collision), and bodies must stay parseDocument-valid.
  if (cfg.shieldGen) {
    pack.ports!.left = { vessel: "shield-gen", side: "right" };
    vessels["shield-gen"] = { ports: { right: { vessel: "pack", side: "left" } } };
  }
  if (cfg.fuelTank) {
    pack.ports!.top = { vessel: "fuel-tank", side: "bottom" };
    vessels["fuel-tank"] = { ports: { bottom: { vessel: "pack", side: "top" } } };
  }

  // weapon arms: slot 0 on the left, slot 1 on the right
  const [w0, w1] = cfg.weapons;
  if (w0) {
    core.ports!.left = { vessel: "arm-l", side: "right" };
    vessels["arm-l"] = {
      ports: { right: { vessel: "core", side: "left" } },
      contains: [{ kind: "weapon", type: w0, id: `arm-l-${w0}` }],
    };
  }
  if (w1) {
    core.ports!.right = { vessel: "arm-r", side: "left" };
    vessels["arm-r"] = {
      ports: { left: { vessel: "core", side: "right" } },
      contains: [{ kind: "weapon", type: w1, id: `arm-r-${w1}` }],
    };
  }

  // locomotion
  if (cfg.chassis === "tracked") {
    core.ports!.bottom = { vessel: "treads", side: "top" };
    vessels["treads"] = { ports: { top: { vessel: "core", side: "bottom" } }, contains: armorOf("treads") };
  } else if (cfg.chassis === "biped") {
    core.ports!.bottom = { vessel: "hips", side: "top" };
    vessels["hips"] = {
      ports: {
        top: { vessel: "core", side: "bottom" },
        left: { vessel: "leg-l", side: "right" },
        right: { vessel: "leg-r", side: "left" },
      },
    };
    vessels["leg-l"] = { ports: { right: { vessel: "hips", side: "left" } }, contains: armorOf("leg-l") };
    vessels["leg-r"] = { ports: { left: { vessel: "hips", side: "right" } }, contains: armorOf("leg-r") };
  } else {
    core.ports!.bottom = { vessel: "hips", side: "top" };
    vessels["hips"] = {
      ports: {
        top: { vessel: "core", side: "bottom" },
        left: { vessel: "leg-fl", side: "right" },
        right: { vessel: "leg-fr", side: "left" },
        bottom: { vessel: "rear", side: "top" },
      },
    };
    vessels["rear"] = {
      ports: {
        top: { vessel: "hips", side: "bottom" },
        left: { vessel: "leg-bl", side: "right" },
        right: { vessel: "leg-br", side: "left" },
      },
    };
    vessels["leg-fl"] = { ports: { right: { vessel: "hips", side: "left" } }, contains: armorOf("leg-fl") };
    vessels["leg-fr"] = { ports: { left: { vessel: "hips", side: "right" } }, contains: armorOf("leg-fr") };
    vessels["leg-bl"] = { ports: { right: { vessel: "rear", side: "left" } }, contains: armorOf("leg-bl") };
    vessels["leg-br"] = { ports: { left: { vessel: "rear", side: "right" } }, contains: armorOf("leg-br") };
  }

  return { root: "core", vessels };
}

/** paperdoll kernel validity — throws never, returns error strings. */
export function validateBody(body: Body): string[] {
  const r = parseDocument({ protocol: PAPER_DOLL_PROTOCOL, body });
  return r.ok ? [] : r.errors.map((e) => `${e.path}: ${e.message}`);
}
