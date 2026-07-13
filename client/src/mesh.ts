// Body document -> three.js geometry. No modeled assets: every vessel in
// the paperdoll body becomes one named assembly, so when a paperfold patch
// deletes a vessel the rebuilt mesh is visibly missing that part.
//
// Each assembly is built INSIDE its vessel's hitbox envelope (the table
// below mirrors sim.rs exactly), so silhouettes track hitboxes: what you
// see is roughly what you can shoot. The visual language is PS1-mecha:
// reverse-ish jointed legs (thigh / knee / shin / foot), shoulder
// pauldrons, elbow joints, a sensor-pod head, backpack thrusters, and
// per-kind weapon assemblies — all low-poly flat-shaded primitives.

import * as THREE from "three";
import type { Body } from "paperdoll";

import type { ChassisKind } from "./mech";

export const CORE_HEIGHT: Record<ChassisKind, number> = { biped: 3.0, quad: 2.5, tracked: 2.0 };

type Box = { x: number; y: number; z: number; hx: number; hy: number; hz: number };

/** Per-vessel hitbox placement (center + half extents), matching sim.rs. */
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
    head: { x: 0, y: h + 1.25, z: 0.2, hx: 0.32, hy: 0.25, hz: 0.38 },
    pack: { x: 0, y: h + 0.1, z: -1.25, hx: 0.6, hy: 0.5, hz: 0.3 },
    // pack-mounted subsystems, mirrors sim.rs exactly
    "shield-gen": { x: 1.0, y: h + 0.1, z: -1.25, hx: 0.35, hy: 0.4, hz: 0.25 },
    "fuel-tank": { x: 0, y: h - 0.75, z: -1.25, hx: 0.45, hy: 0.3, hz: 0.25 },
    // structural hubs: pelvis blocks, purely cosmetic
    hips: { x: 0, y: h - 1.4, z: 0, hx: 0.7, hy: 0.3, hz: 0.7 },
    rear: { x: 0, y: h - 1.4, z: -1.0, hx: 0.6, hy: 0.25, hz: 0.6 },
  };
  return table[vessel] ?? { x: 0, y: h + 1.4, z: 0, hx: 0.4, hy: 0.4, hz: 0.4 };
}

/** Shared material kit per mech, keyed off the player tint. */
type Kit = {
  hull: THREE.Material; // main tinted plating
  plate: THREE.Material; // darker secondary plating
  joint: THREE.Material; // near-black mechanical joints
  accent: THREE.Material; // pale trim (parapet gold, matches the city)
  glow: THREE.Material; // sensors / emitters
  blade: THREE.Material; // energy surfaces
};

function makeKit(tint: number): Kit {
  const lambert = (color: THREE.Color | number) =>
    new THREE.MeshLambertMaterial({ color, flatShading: true });
  return {
    hull: lambert(tint),
    plate: lambert(new THREE.Color(tint).multiplyScalar(0.55)),
    joint: lambert(0x241f2b),
    accent: lambert(0x8a7a55),
    glow: new THREE.MeshBasicMaterial({ color: 0x66ffee }),
    blade: new THREE.MeshBasicMaterial({ color: 0x66ffee, transparent: true, opacity: 0.75 }),
  };
}

// low-poly helpers ------------------------------------------------------------

function box(w: number, h: number, d: number, mat: THREE.Material): THREE.Mesh {
  return new THREE.Mesh(new THREE.BoxGeometry(w, h, d), mat);
}

/** A joint cylinder with its axis along world X (knees, elbows, hips). */
function jointX(r: number, len: number, mat: THREE.Material): THREE.Mesh {
  const m = new THREE.Mesh(new THREE.CylinderGeometry(r, r, len, 6), mat);
  m.rotation.z = Math.PI / 2;
  return m;
}

function cylZ(r0: number, r1: number, len: number, mat: THREE.Material, seg = 8): THREE.Mesh {
  const m = new THREE.Mesh(new THREE.CylinderGeometry(r0, r1, len, seg), mat);
  m.rotation.x = Math.PI / 2;
  return m;
}

function at<T extends THREE.Object3D>(o: T, x: number, y: number, z: number): T {
  o.position.set(x, y, z);
  return o;
}

// vessel assemblies -----------------------------------------------------------
// All builders work in vessel-local coordinates (origin = hitbox center)
// and stay inside the hitbox half-extents.

/** Torso: chest + abdomen + head sensor pod + antenna + backpack thrusters. */
function buildCore(kit: Kit, hasArmor: boolean): THREE.Group {
  const g = new THREE.Group();
  g.add(at(box(1.7, 0.9, 1.5, kit.hull), 0, 0.35, 0)); // chest
  g.add(at(box(1.1, 0.7, 1.1, kit.plate), 0, -0.45, 0)); // abdomen
  const chestPlate = at(box(1.2, 0.55, 0.3, kit.plate), 0, 0.45, 0.72); // glacis
  chestPlate.rotation.x = -0.25;
  g.add(chestPlate);
  // neck actuator (the head itself is a separate, severable vessel)
  g.add(at(new THREE.Mesh(new THREE.CylinderGeometry(0.18, 0.22, 0.35, 6), kit.joint), 0, 0.95, 0.2));
  // extra armor reads as a collar ridge
  if (hasArmor) g.add(at(box(1.85, 0.2, 1.6, kit.accent), 0, 0.85, 0));
  return g;
}

/** Pelvis hub: block + hip actuator cylinders. */
function buildHips(kit: Kit, wide: boolean): THREE.Group {
  const g = new THREE.Group();
  g.add(box(wide ? 1.2 : 1.0, 0.5, 1.0, kit.plate));
  g.add(at(jointX(0.22, wide ? 1.5 : 1.3, kit.joint), 0, -0.1, 0));
  return g;
}

/**
 * Biped leg inside a (0.8 x 3 x 0.8) envelope: thigh canted forward,
 * knee joint, shin canted back (the classic reverse-ish silhouette),
 * ankle joint, broad foot.
 */
function buildBipedLeg(kit: Kit, hasArmor: boolean): THREE.Group {
  const g = new THREE.Group();
  const thigh = at(box(0.5, 1.1, 0.62, kit.hull), 0, 0.85, 0.1);
  thigh.rotation.x = 0.18;
  g.add(thigh);
  g.add(at(jointX(0.26, 0.68, kit.joint), 0, 0.22, 0.16)); // knee
  const shin = at(box(0.42, 1.15, 0.5, kit.plate), 0, -0.42, 0.02);
  shin.rotation.x = -0.22;
  g.add(shin);
  g.add(at(jointX(0.18, 0.5, kit.joint), 0, -1.1, -0.08)); // ankle
  g.add(at(box(0.55, 0.28, 1.1, kit.hull), 0, -1.36, 0.15)); // foot
  g.add(at(box(0.55, 0.18, 0.3, kit.accent), 0, -1.31, 0.72)); // toe cap
  if (hasArmor) g.add(at(box(0.68, 0.5, 0.74, kit.accent), 0, 0.95, 0.12)); // thigh plate
  return g;
}

/** Quad leg: hip ball at inner-top, upper limb splayed out, tapered lower. */
function buildQuadLeg(kit: Kit, sx: number, sz: number, hasArmor: boolean): THREE.Group {
  const g = new THREE.Group();
  const hip = new THREE.Mesh(new THREE.SphereGeometry(0.26, 6, 5), kit.joint);
  g.add(at(hip, -0.15 * sx, 1.0, -0.15 * sz));
  const upper = at(box(0.42, 1.1, 0.42, kit.hull), 0.02 * sx, 0.55, 0.02 * sz);
  upper.rotation.z = -0.3 * sx;
  upper.rotation.x = 0.3 * sz;
  g.add(upper);
  g.add(at(jointX(0.2, 0.5, kit.joint), 0.08 * sx, 0.02, 0.08 * sz)); // knee
  const lower = new THREE.Mesh(new THREE.CylinderGeometry(0.14, 0.24, 1.15, 6), kit.plate);
  g.add(at(lower, 0.1 * sx, -0.6, 0.1 * sz));
  g.add(at(box(0.5, 0.16, 0.5, kit.hull), 0.12 * sx, -1.18, 0.12 * sz)); // pad foot
  if (hasArmor) g.add(at(box(0.55, 0.45, 0.55, kit.accent), 0.02 * sx, 0.62, 0.02 * sz));
  return g;
}

/** Tread unit: skirt, dark running gear strip, sprockets, glacis, turret ring. */
function buildTreads(kit: Kit, hasArmor: boolean): THREE.Group {
  const g = new THREE.Group();
  g.add(at(box(3.0, 0.55, 4.0, kit.hull), 0, 0.2, 0)); // upper skirt
  for (const sx of [-1.05, 1.05]) {
    g.add(at(box(0.9, 0.55, 3.9, kit.joint), sx, -0.22, 0)); // running gear
    for (let i = -1; i <= 1; i++) {
      g.add(at(jointX(0.16, 0.95, kit.plate), sx, -0.35, i * 1.25)); // road wheels
    }
  }
  const glacis = at(box(2.6, 0.4, 0.7, kit.plate), 0, 0.4, 1.85);
  glacis.rotation.x = 0.5;
  g.add(glacis);
  const ring = new THREE.Mesh(new THREE.CylinderGeometry(0.75, 0.85, 0.3, 8), kit.plate);
  g.add(at(ring, 0, 0.62, 0)); // turret ring under the core
  if (hasArmor) g.add(at(box(3.2, 0.18, 4.1, kit.accent), 0, 0.52, 0));
  return g;
}

/** Sensor head: pod + glowing visor + antenna. Shoot it off = SENSORS OFFLINE. */
function buildHead(kit: Kit): THREE.Group {
  const g = new THREE.Group();
  g.add(at(box(0.55, 0.4, 0.65, kit.plate), 0, 0, 0));
  g.add(at(box(0.46, 0.1, 0.1, kit.glow), 0, 0.02, 0.34)); // visor slit
  g.add(at(box(0.04, 0.75, 0.04, kit.joint), 0.24, 0.45, -0.2)); // antenna
  g.add(at(box(0.2, 0.1, 0.3, kit.accent), 0, 0.24, 0.05)); // crest
  return g;
}

/** Thruster pack: twin pods + nozzles. Shoot it off = no more flight. */
function buildPack(kit: Kit): THREE.Group {
  const g = new THREE.Group();
  g.add(at(box(1.1, 0.35, 0.45, kit.plate), 0, 0.32, 0)); // manifold
  for (const sx of [-0.35, 0.35]) {
    g.add(at(box(0.42, 0.8, 0.4, kit.hull), sx, -0.1, 0)); // pod
    const nozzle = new THREE.Mesh(new THREE.CylinderGeometry(0.11, 0.17, 0.28, 6), kit.joint);
    g.add(at(nozzle, sx, -0.6, 0));
    g.add(at(box(0.2, 0.05, 0.2, kit.glow), sx, -0.75, 0)); // burn glow
  }
  return g;
}

/** Shield generator: emitter fin array with a glowing projector tip. */
function buildShieldGen(kit: Kit): THREE.Group {
  const g = new THREE.Group();
  g.add(at(box(0.3, 0.5, 0.35, kit.plate), 0, -0.1, 0)); // housing
  for (const [oy, oz] of [[0.05, -0.12], [0.15, 0], [0.05, 0.12]] as const) {
    const fin = at(box(0.28, 0.4, 0.05, kit.hull), 0, oy + 0.15, oz); // emitter fins
    fin.rotation.x = oz * 1.4;
    g.add(fin);
  }
  g.add(at(box(0.1, 0.12, 0.1, kit.glow), 0, 0.42, 0)); // projector tip
  return g;
}

/** Fuel tank: pressure cylinder with a hazard-accent band and filler cap. */
function buildFuelTank(kit: Kit): THREE.Group {
  const g = new THREE.Group();
  const tank = new THREE.Mesh(new THREE.CylinderGeometry(0.24, 0.24, 0.8, 8), kit.plate);
  tank.rotation.z = Math.PI / 2; // lies across the back
  g.add(tank);
  const band = new THREE.Mesh(new THREE.CylinderGeometry(0.26, 0.26, 0.14, 8), kit.accent);
  band.name = "hazard-band";
  band.rotation.z = Math.PI / 2;
  g.add(band);
  g.add(at(box(0.1, 0.14, 0.1, kit.joint), 0.32, 0.2, 0)); // filler cap
  return g;
}

// weapon assemblies -----------------------------------------------------------
// Local frame: origin = arm hitbox center, +z = muzzle direction.

function weaponAssembly(kind: string, kit: Kit): THREE.Group {
  const g = new THREE.Group();
  switch (kind) {
    case "cannon": {
      g.add(at(box(0.5, 0.55, 1.0, kit.plate), 0, 0, 0.3)); // receiver
      g.add(at(cylZ(0.14, 0.14, 1.9, kit.joint), 0, 0.05, 1.6)); // barrel
      g.add(at(box(0.3, 0.3, 0.35, kit.accent), 0, 0.05, 2.5)); // muzzle brake
      break;
    }
    case "mg": {
      g.add(at(box(0.42, 0.45, 0.9, kit.plate), 0, 0, 0.25));
      g.add(at(cylZ(0.07, 0.07, 1.5, kit.joint), 0, 0.08, 1.4));
      g.add(at(cylZ(0.05, 0.05, 1.5, kit.joint), 0, -0.08, 1.4)); // twin barrel
      g.add(at(box(0.3, 0.35, 0.4, kit.accent), 0, -0.35, 0.15)); // ammo box
      break;
    }
    case "smg": {
      g.add(at(box(0.38, 0.4, 0.65, kit.plate), 0, 0, 0.2));
      g.add(at(cylZ(0.06, 0.08, 0.9, kit.joint), 0, 0, 0.95));
      g.add(at(box(0.12, 0.3, 0.18, kit.joint), 0, -0.3, 0.35)); // mag
      break;
    }
    case "burst": {
      g.add(at(box(0.5, 0.5, 0.8, kit.plate), 0, 0, 0.2));
      for (const [ox, oy] of [[-0.13, -0.08], [0.13, -0.08], [0, 0.14]] as const) {
        g.add(at(cylZ(0.07, 0.07, 1.3, kit.joint), ox, oy, 1.15)); // slug tubes
      }
      break;
    }
    case "rocket": {
      g.add(at(box(0.6, 0.6, 1.1, kit.plate), 0, 0, 0.25)); // pod
      for (const [ox, oy] of [[-0.16, 0.16], [0.16, 0.16], [-0.16, -0.16], [0.16, -0.16]] as const) {
        g.add(at(cylZ(0.11, 0.11, 0.35, kit.joint), ox, oy, 0.9)); // tube mouths
        g.add(at(cylZ(0.06, 0.06, 0.1, kit.accent), ox, oy, 1.09)); // warhead tips
      }
      break;
    }
    case "laser": {
      g.add(at(box(0.4, 0.45, 0.9, kit.plate), 0, 0, 0.1)); // capacitor bank
      g.add(at(box(0.14, 0.14, 2.0, kit.joint), 0, 0.05, 1.4)); // rail
      g.add(at(box(0.05, 0.4, 1.0, kit.plate), 0, 0.05, 1.2)); // dorsal fin
      g.add(at(box(0.1, 0.1, 0.25, kit.glow), 0, 0.05, 2.45)); // emitter
      break;
    }
    case "blade": {
      g.add(at(box(0.35, 0.4, 0.6, kit.plate), 0, 0, 0.1)); // hilt housing
      g.add(at(box(0.3, 0.16, 0.16, kit.accent), 0, 0, 0.45)); // guard
      g.add(at(box(0.06, 0.32, 1.7, kit.blade), 0, 0, 1.45)); // energy edge
      break;
    }
    case "aegis": {
      g.add(at(box(0.4, 0.45, 0.7, kit.plate), 0, 0, 0));
      const dish = new THREE.Mesh(new THREE.CylinderGeometry(0.5, 0.42, 0.18, 8), kit.plate);
      dish.rotation.x = Math.PI / 2;
      g.add(at(dish, 0, 0, 0.75)); // projector dish
      g.add(at(cylZ(0.16, 0.16, 0.1, kit.glow), 0, 0, 0.87)); // emitter eye
      break;
    }
    default: {
      // unknown / remote "mounted" weapon: generic gun pod
      g.add(at(box(0.45, 0.45, 0.9, kit.plate), 0, 0, 0.2));
      g.add(at(cylZ(0.1, 0.1, 1.4, kit.joint), 0, 0, 1.3));
    }
  }
  return g;
}

/** Weapon arm: pauldron + shoulder joint + forearm housing + the gun itself. */
function buildArm(kit: Kit, side: 1 | -1, weaponKind: string | null): THREE.Group {
  const g = new THREE.Group();
  g.add(at(box(0.75, 0.7, 0.85, kit.hull), 0.2 * side, 0.35, -0.25)); // pauldron
  g.add(at(jointX(0.2, 0.5, kit.joint), -0.25 * side, 0.15, -0.25)); // shoulder pivot
  g.add(at(box(0.4, 0.45, 0.5, kit.plate), 0, -0.1, -0.45)); // upper arm
  g.add(at(jointX(0.17, 0.45, kit.joint), 0, -0.15, -0.05)); // elbow
  if (weaponKind !== null) {
    const weapon = weaponAssembly(weaponKind, kit);
    weapon.name = "weapon";
    weapon.position.set(0, -0.05, 0);
    g.add(weapon);
  }
  return g;
}

// ------------------------------------------------------------------------------

/**
 * Compile a body into a Group with one named child assembly per vessel.
 * Rebuild-on-patch: callers replace the whole group when structure changes.
 */
export function compileMesh(body: Body, chassis: ChassisKind, tint: number): THREE.Group {
  const group = new THREE.Group();
  const kit = makeKit(tint);
  const armored = (vessel: string) =>
    (body.vessels[vessel]?.contains ?? []).some((e) => e.kind === "armor");
  const weaponOf = (vessel: string): string | null => {
    const el = (body.vessels[vessel]?.contains ?? []).find((e) => e.kind === "weapon");
    return el ? (el.type ?? "mounted") : null;
  };

  for (const vessel of Object.keys(body.vessels)) {
    const b = vesselBox(vessel, chassis);
    let assembly: THREE.Group;
    switch (vessel) {
      case "core":
        assembly = buildCore(kit, armored("core"));
        break;
      case "head":
        assembly = buildHead(kit);
        break;
      case "pack":
        assembly = buildPack(kit);
        break;
      case "shield-gen":
        assembly = buildShieldGen(kit);
        break;
      case "fuel-tank":
        assembly = buildFuelTank(kit);
        break;
      case "hips":
        assembly = buildHips(kit, chassis === "quad");
        break;
      case "rear":
        assembly = buildHips(kit, true);
        break;
      case "leg-l":
      case "leg-r":
        assembly = buildBipedLeg(kit, armored(vessel));
        break;
      case "leg-fl":
        assembly = buildQuadLeg(kit, -1, 1, armored(vessel));
        break;
      case "leg-fr":
        assembly = buildQuadLeg(kit, 1, 1, armored(vessel));
        break;
      case "leg-bl":
        assembly = buildQuadLeg(kit, -1, -1, armored(vessel));
        break;
      case "leg-br":
        assembly = buildQuadLeg(kit, 1, -1, armored(vessel));
        break;
      case "treads":
        assembly = buildTreads(kit, armored("treads"));
        break;
      case "arm-l":
        assembly = buildArm(kit, 1, weaponOf(vessel));
        break;
      case "arm-r":
        assembly = buildArm(kit, -1, weaponOf(vessel));
        break;
      default: {
        assembly = new THREE.Group();
        assembly.add(box(b.hx * 2, b.hy * 2, b.hz * 2, kit.plate));
      }
    }
    assembly.name = vessel;
    assembly.position.set(b.x, b.y, b.z);
    group.add(assembly);
  }
  return group;
}
