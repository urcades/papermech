// Wire types — mirrors server/src/model.rs. Facts are externally tagged
// ({"damage": {...}}) because fold's storage encoding requires it.

import type { Body } from "paperdoll";

export const BUDGET = 1000;

export type Vec3 = { x: number; y: number; z: number };

export type Fact =
  | { damage: { event_id: number; shooter: string; victim: string; vessel: string; amount: number; at_ms: number } }
  | { part_destroyed: { event_id: number; victim: string; vessel: string; by: string; at_ms: number } }
  | { kill: { event_id: number; killer: string; victim: string; at_ms: number } }
  | { spawn: { event_id: number; player: string; at_ms: number } }
  | { despawn: { event_id: number; player: string; at_ms: number } }
  | { salvaged: { event_id: number; player: string; part_id: number; kind: string; vessel: string; at_ms: number } }
  | { terrain_destroyed: { event_id: number; structure: string; voxel: string; by: string; at_ms: number } }
  | { name_bound: { event_id: number; player: string; name: string; at_ms: number } }
  | { ejected: { event_id: number; player: string; at_ms: number } };

  | { part_restored: { event_id: number; player: string; vessel: string; at_ms: number } };

export type MechView = {
  id: string;
  name: string;
  pos: Vec3;
  yaw: number;
  pitch: number;
  vel: Vec3;
  parts: Record<string, number>;
  alive: boolean;
  chassis: string;
  energy: number;
  energy_max: number;
  ammo: [number | null, number | null];
  shielded: boolean;
  charge: number;
  jet_locked: boolean;
  /** Overshield pool; both 0 when the mech has no live shield generator. */
  overshield: number;
  overshield_max: number;
};

export type Snapshot = {
  now_ms: number;
  mechs: MechView[];
  projectiles: { pos: Vec3; vel: Vec3 }[];
  tracers: { from: Vec3; to: Vec3; hit: boolean; kind: string }[];
  parts: { id: number; kind: string; pos: Vec3; ammo?: number | null }[];
  /** On-foot ejected pilots — tiny, visible, and very shootable. */
  pilots?: PilotView[];
};

export type PilotView = { player: string; pos: Vec3; yaw: number };

export type ScoreRow = {
  player: string;
  kills: number;
  deaths: number;
  damage_dealt: number;
  parts_lost: number;
};

/** rampage: [player slot, kills within the server's 30s sliding window] */
export type GameStateView = { scoreboard: ScoreRow[]; kill_feed: Fact[]; rampage: [string, number][] };

/** Initial voxel state, sent once per connection right after welcome. */
export type TerrainStructView = { id: string; dims: [number, number, number]; missing: string[] };
export type SensorHit = { line: string; at_ms: number; score: number };

export type ServerMsg =
  | ({ type: "welcome" } & { player_id: string })
  | { type: "terrain"; structures: TerrainStructView[] }
  | ({ type: "snapshot" } & Snapshot)
  | { type: "event"; facts: Fact[] }
  | ({ type: "gamestate" } & GameStateView)
  | { type: "reject"; reason: string }
  | { type: "sensor"; results: SensorHit[] }
  | { type: "obituary"; by_name: string; times: number }
  | { type: "pilot_docked" };

  /** A depot retracted one Damage fact: visuals hint only — the retraction
   *  already corrected the log; snapshots carry the restored HP. */
  | { type: "repaired"; player: string; vessel: string; amount: number };

/** Repair depot pads (x, z) + radius — mirrors server model.rs DEPOTS. */
export const DEPOTS: [number, number][] = [
  [0, 0],
  [0, 22],
  [0, -22],
];
export const DEPOT_RADIUS = 5.0;

export type InputState = {
  throttle: number;
  strafe: number;
  turn: number;
  pitch: number;
  dash: boolean;
  jump: boolean;
  jet: boolean;
  /** hyper-burst edge: double-tap of a movement key (latched server-side) */
  burst: boolean;
  fire: [boolean, boolean];
};

export function encodeJoin(name: string, body: Body): string {
  return JSON.stringify({ type: "join", name, body });
}

export function encodeInput(seq: number, input: InputState): string {
  return JSON.stringify({ type: "input", seq, ...input });
}

export function encodeRespawn(body: Body): string {
  return JSON.stringify({ type: "respawn", body });
}

export function encodeSalvage(partId: number, target: string): string {
  return JSON.stringify({ type: "salvage", part_id: partId, target });
}

export function encodeEject(): string {
  return JSON.stringify({ type: "eject" });
}

export function encodeSensor(query: string): string {
  return JSON.stringify({ type: "sensor", query });
}

export function decodeServerMsg(json: string): ServerMsg {
  return JSON.parse(json) as ServerMsg;
}
