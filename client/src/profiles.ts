// papermold judgments. Game-significant states are structural conformance
// flips, never scripted flags: the server reifies damage into structure
// (via facts -> paperfold patches in damage.ts) and these profiles re-judge.
// Budget and weapon-count limits are numeric (data is invisible to
// papermold) and live in mech.ts / server parts.rs.

import type { Body } from "paperdoll";
import type { PapermoldDocument } from "papermold";
import { PAPERMOLD_PROTOCOL, conforms, judge } from "papermold";

import { CHASSIS_LEGS, type ChassisKind } from "./mech";

const legCheck = (vessel: string) => ({ vessel, check: { exists: true as const } });

export const PROFILES: PapermoldDocument = {
  protocol: PAPERMOLD_PROTOCOL,
  profiles: {
    // legal to deploy from the garage: a live core and at least one
    // locomotion vessel of any chassis
    deployable: {
      vessels: {
        core: { exists: true, forbids: [{ kind: "status", type: "dead" }] },
      },
      atLeast: {
        n: 1,
        of: [...CHASSIS_LEGS.biped, ...CHASSIS_LEGS.quad, ...CHASSIS_LEGS.tracked].map(legCheck),
      },
    },
    alive: {
      vessels: {
        core: { exists: true, forbids: [{ kind: "status", type: "dead" }] },
      },
    },
    "mobile-biped": { atLeast: { n: 1, of: CHASSIS_LEGS.biped.map(legCheck) } },
    "mobile-quad": { atLeast: { n: 1, of: CHASSIS_LEGS.quad.map(legCheck) } },
    "mobile-tracked": { atLeast: { n: 1, of: CHASSIS_LEGS.tracked.map(legCheck) } },
    sensing: { vessels: { head: { exists: true } } },
    "flight-capable": { vessels: { pack: { exists: true } } },
    // RECURSIVE CONFORMANCE (papermold ConformsToDemand): the core must
    // contain a crew element whose EMBEDDED BODY conforms, in its own
    // right, to the "viable-pilot" profile below. Structure judging
    // structure, all the way down.
    crewed: {
      vessels: {
        core: { conformsTo: { token: { kind: "crew" }, profile: "viable-pilot" } },
      },
    },
    // judged against the pilot's embedded body, not the mech's
    "viable-pilot": {
      vessels: {
        pilot: { exists: true },
        "life-support": { exists: true },
      },
    },
    armed: {
      atLeast: {
        n: 1,
        of: [
          { vessel: "arm-l", check: { containsAtLeast: [{ kind: "weapon" }] } },
          { vessel: "arm-r", check: { containsAtLeast: [{ kind: "weapon" }] } },
        ],
      },
    },
  },
};

export function isDeployable(body: Body): boolean {
  return conforms(body, PROFILES, "deployable");
}

export function isAlive(body: Body): boolean {
  return conforms(body, PROFILES, "alive");
}

export function isMobile(body: Body, chassis: ChassisKind): boolean {
  return conforms(body, PROFILES, `mobile-${chassis}`);
}

export function isArmed(body: Body): boolean {
  return conforms(body, PROFILES, "armed");
}

export function isSensing(body: Body): boolean {
  return conforms(body, PROFILES, "sensing");
}

export function isFlightCapable(body: Body): boolean {
  return conforms(body, PROFILES, "flight-capable");
}

/** Recursive: true only when the core's crew element embeds a viable pilot body. */
export function isCrewed(body: Body): boolean {
  return conforms(body, PROFILES, "crewed");
}

/** Human-readable reasons a body fails a profile (for garage/HUD). */
export function judgeReasons(body: Body, profileId: string): string[] {
  return judge(body, PROFILES, profileId).map((e) => e.message);
}

/** HUD status lines derived purely from structure. */
export function statusLines(body: Body, chassis: ChassisKind): string[] {
  const lines: string[] = [];
  if (!isAlive(body)) return ["CORE DESTROYED"];
  if (!isCrewed(body)) lines.push("UNCREWED");
  if (!isMobile(body, chassis)) lines.push("MOBILITY LOST");
  if (!isArmed(body)) lines.push("DISARMED");
  if (!isSensing(body)) lines.push("SENSORS OFFLINE");
  if (!isFlightCapable(body)) lines.push("THRUSTERS DESTROYED");
  return lines;
}
