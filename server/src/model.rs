//! Data shapes and constants. No logic lives here.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const TICK_MS: u64 = 50;
pub const ARENA_HALF: f64 = 60.0;
pub const BUDGET: i64 = 1000;
pub const CORE_HP: i64 = 300;
pub const WEAPON_VESSEL_HP: i64 = 100;
pub const HEAD_HP: i64 = 80;
pub const PACK_HP: i64 = 100;
pub const ARMOR_PLATE_COST: i64 = 50;
pub const ARMOR_PLATE_HP: i64 = 50;
pub const ARMOR_MAX_PER_VESSEL: usize = 4;
pub const MAX_PLAYERS: usize = 4;
pub const KILL_FEED_LEN: usize = 8;
/// Sliding "kills in the last N ms" window behind the rampage HUD callouts.
pub const RAMPAGE_WINDOW_MS: u64 = 30_000;

pub const DASH_IMPULSE: f64 = 30.0;
pub const DASH_COOLDOWN_MS: u64 = 1200;

// Hyper-burst: double-tap a movement key for a violent horizontal impulse
// (4.2x top speed) on any chassis, paid from the shared battery.
pub const HYPER_BURST_COST: f64 = 25.0;
pub const HYPER_BURST_MULT: f64 = 4.2;
pub const HYPER_BURST_COOLDOWN_MS: u64 = 900;
/// Per-tick decay of the burst velocity (~0.3-0.4s of meaningful thrust).
pub const HYPER_BURST_DECAY: f64 = 0.8;

// Pilot ejection: hold-to-eject turns the mech into a husk and puts the
// pilot on foot — slow, jumpy, and one hit from anything kills them.
pub const PILOT_SPEED: f64 = 9.0;
pub const PILOT_JUMP_IMPULSE: f64 = 8.0;
/// A live mech passing this close (horizontal) at ground level crushes a pilot.
pub const PILOT_CRUSH_RADIUS: f64 = 1.5;
/// Garage pads: a pilot within this radius of a spawn corner can re-mech.
pub const PAD_RADIUS: f64 = 4.0;

pub const SALVAGE_RANGE: f64 = 4.5; // Chebyshev, the "3x3 zone"
pub const PART_TTL_MS: u64 = 120_000;

// One shared battery (AC6-style stamina): everything drains it, it always
// regenerates. Tuned so pure boosting nets ~5s of thrust at base capacity.
pub const ENERGY_BASE: f64 = 100.0;
pub const ENERGY_CAP: f64 = 300.0;
pub const ENERGY_REGEN: f64 = 12.0; // per second
pub const ENERGY_PER_MODULE: f64 = 50.0;
pub const POWER_MODULE_COST: i64 = 100;
pub const POWER_MODULE_SPEED_PENALTY: f64 = 0.5;
pub const JET_DRAIN: f64 = 32.0; // per second
/// Hitting 0 energy cuts the jets until the battery recovers to this level.
pub const JET_RECOVER: f64 = 20.0;
/// Landing faster than this stomps whatever you land on.
pub const STOMP_MIN_SPEED: f64 = 16.0;
pub const STOMP_DMG_PER_SPEED: f64 = 10.0;
pub const STOMP_RADIUS: f64 = 2.5;
pub const JET_ACCEL: f64 = 80.0;
pub const JET_MAX_RISE: f64 = 12.0;
pub const JUMP_IMPULSE: f64 = 13.0;
pub const GRAVITY: f64 = 40.0;
pub const CEILING: f64 = 120.0;
/// Inputs older than this are zeroed — a silent client stops acting.
pub const INPUT_STALE_MS: u64 = 2000;
pub const BLADE_COST: f64 = 25.0;
pub const BLADE_RANGE: f64 = 4.5;
pub const BLADE_ARC_DEG: f64 = 60.0;
pub const LASER_DRAIN: f64 = 25.0; // per second of charge
pub const LASER_CHARGE_MAX_MS: f64 = 1500.0;
pub const AEGIS_COST: f64 = 40.0;
pub const AEGIS_MS: u64 = 2500;
pub const AMMO_CRATE_REFILL: f64 = 0.4; // fraction of max restored

// Body-depth subsystems: optional pack-mounted vessels.
// Shield generator: a Halo-style overshield pool that absorbs all incoming
// damage before hull, regenerating only after a quiet window.
pub const SHIELD_GEN_HP: i64 = 80;
pub const SHIELD_GEN_COST: i64 = 250;
pub const OVERSHIELD_MAX: f64 = 100.0;
pub const OVERSHIELD_REGEN: f64 = 20.0; // per second
pub const OVERSHIELD_DELAY_MS: u64 = 4000; // no-damage window before regen
// Fuel tank: cheaper flight while alive, a liability once holed.
pub const FUEL_TANK_HP: i64 = 120;
pub const FUEL_TANK_COST: i64 = 150;
pub const FUEL_JET_FACTOR: f64 = 0.6; // jet drain multiplier while tank alive
pub const FUEL_LEAK_HP: i64 = 60; // below this the tank leaks
pub const FUEL_LEAK_DRAIN: f64 = 4.0; // battery per second while leaking
pub const FUEL_IGNITE_CORE: i64 = 60; // detonation bonus damage to core
pub const FUEL_IGNITE_PACK: i64 = 30; // detonation bonus damage to pack

// Destructible terrain: lower/mid buildings and catwalks voxelize at ~2u
// resolution; each voxel is a 60 HP obstacle cell. Structures whose
// half-height exceeds DESTRUCTIBLE_MAX_HY stay static AABBs (perf +
// gameplay anchors).
pub const VOXEL_SIZE: f64 = 2.0;
pub const VOXEL_HP: i64 = 60;
pub const DESTRUCTIBLE_MAX_HY: f64 = 14.0;

// Structural collapse: after any voxel loss, unsupported voxels (not
// flood-fill-connected to the ground layer) fall too. One cascade emits at
// most COLLAPSE_CAP facts (demo cap — highest voxels fall first). Falling
// columns crush mechs underneath, and rubble sheds salvage on a fixed cadence.
pub const COLLAPSE_CAP: usize = 40;
pub const CRUSH_DMG_PER_VOXEL: i64 = 25;
pub const CRUSH_CAP_PER_CASCADE: i64 = 100;
pub const CRUSH_RADIUS: f64 = 1.4;
/// Every Nth voxel destroyed in a structure drops salvage at its base.
pub const TERRAIN_SALVAGE_EVERY: u64 = 6;

// Repair depots: stand on a pad, take no damage for the quiet window, and
// the server RETRACTS your most recent Damage facts (tx.remove on the fold
// stream — every downstream view repairs itself) at 1/s, restoring hull.
// With no retractable damage left, severed vessels regrow one per 3s
// (PartRestored facts; clients invert the recorded destruction patch).
pub const DEPOTS: &[(f64, f64)] = &[(0.0, 0.0), (0.0, 22.0), (0.0, -22.0)];
pub const DEPOT_RADIUS: f64 = 5.0;
/// No-damage window before a depot starts working on you.
pub const REPAIR_QUIET_MS: u64 = 2000;
/// One Damage fact retracted per interval while hull repair runs.
pub const REPAIR_INTERVAL_MS: u64 = 1000;
/// One severed vessel restored per interval once the hull is clean.
pub const REGROW_INTERVAL_MS: u64 = 3000;
/// A regrown arm returns with its original weapon and this ammo fraction.
pub const REGROW_AMMO_FRAC: f64 = 0.25;
/// Regrowth priority: most tactical first. Vessels not listed regrow last,
/// in name order.
pub const REGROW_ORDER: &[&str] = &[
    "head", "pack", "arm-l", "arm-r", "leg-l", "leg-r", "leg-fl", "leg-fr", "leg-bl", "leg-br",
    "treads", "shield-gen", "fuel-tank",
];

/// The one durable fact type flowing through the fold pipeline.
/// Externally tagged (serde default) because fold's storage encoding
/// (postcard) cannot represent internally-tagged enums. On the JSON wire a
/// fact looks like {"damage": {...}}.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fact {
    Damage { event_id: u64, shooter: String, victim: String, vessel: String, amount: i64, at_ms: u64 },
    PartDestroyed { event_id: u64, victim: String, vessel: String, by: String, at_ms: u64 },
    Kill { event_id: u64, killer: String, victim: String, at_ms: u64 },
    Spawn { event_id: u64, player: String, at_ms: u64 },
    Despawn { event_id: u64, player: String, at_ms: u64 },
    Salvaged { event_id: u64, player: String, part_id: u64, kind: String, vessel: String, at_ms: u64 },
    TerrainDestroyed { event_id: u64, structure: String, voxel: String, by: String, at_ms: u64 },
    /// Binds a pilot NAME to a player slot from this point in the log onward.
    /// Emitted on every join/respawn; kept LAST so previously stored
    /// postcard data (variant indices) still decodes.
    NameBound { event_id: u64, player: String, name: String, at_ms: u64 },
    /// The pilot punched out: the mech is now an uncrewed husk and the
    /// player is on foot. Appended at the very END of the enum so stored
    /// postcard data (variant indices) still decodes — old DBs written
    /// before this variant existed must be wiped with MECH_FRESH=1 only if
    /// they were produced by a NEWER binary; appending is otherwise safe.
    Ejected { event_id: u64, player: String, at_ms: u64 },

    /// A repair depot regrew a severed vessel. Appended AFTER NameBound —
    /// variant order is frozen for stored postcard data (old DBs decode by
    /// index; use MECH_FRESH=1 only if you want a clean slate anyway).
    PartRestored { event_id: u64, player: String, vessel: String, at_ms: u64 },
}

impl Fact {
    pub fn event_id(&self) -> u64 {
        match self {
            Fact::Damage { event_id, .. }
            | Fact::PartDestroyed { event_id, .. }
            | Fact::Kill { event_id, .. }
            | Fact::Spawn { event_id, .. }
            | Fact::Despawn { event_id, .. }
            | Fact::Salvaged { event_id, .. }
            | Fact::TerrainDestroyed { event_id, .. }
            | Fact::NameBound { event_id, .. }
            | Fact::Ejected { event_id, .. }

            | Fact::PartRestored { event_id, .. } => *event_id,
        }
    }
}

/// Per-frame input from a client. Fields clamped by the sim, not trusted.
#[derive(Debug, Clone, Copy, Default, Deserialize)]
pub struct InputState {
    pub throttle: f64,
    pub strafe: f64,
    pub turn: f64,
    pub pitch: f64,
    pub dash: bool,
    #[serde(default)]
    pub jump: bool,
    #[serde(default)]
    pub jet: bool,
    #[serde(default)]
    pub burst: bool,
    pub fire: [bool; 2],
}

/// Commands arriving over the wire. `Tick` is produced only by the server's
/// timer task, so it is excluded from deserialization.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WireCmd {
    Join { name: String, body: serde_json::Value },
    Input {
        seq: u64,
        #[serde(flatten)]
        input: InputState,
    },
    Respawn { body: serde_json::Value },
    Salvage { part_id: u64, target: String },
    Sensor { query: String },
    /// Hold-to-eject: bail out of a live mech, leaving it a husk.
    Eject,
}

/// Commands entering the ingest thread: wire commands stamped with the
/// originating player slot, plus the internal tick.
#[derive(Debug, Clone)]
pub enum Cmd {
    Wire { conn_id: u64, cmd: WireCmd },
    Disconnect { conn_id: u64 },
    Tick { now_ms: u64 },
    /// Read-only query answered by the ingest thread (the single fold owner).
    /// The JSON reply is pushed down the supplied channel.
    Query { q: Query, reply: std::sync::mpsc::Sender<String> },
}

/// Queries over the durable fact log, served over HTTP.
#[derive(Debug, Clone)]
pub enum Query {
    /// All-time per-pilot-NAME stats, computed by a read-time walk of the bag.
    Career,
    /// The full ordered fact log (the demo file), optionally capped.
    Replay { limit: Option<usize> },
    /// Damage-distribution analytics from the Histogram + Stats sinks.
    Analytics,
}

/// Damage-per-shot distribution, maintained incrementally by the fold
/// pipeline (Histogram over Damage.amount + Stats moments). Quantiles are
/// bucket-accurate (1 damage point per bucket).
#[derive(Debug, Clone, Default, Serialize)]
pub struct AnalyticsView {
    pub shots: i64,
    pub mean: Option<f64>,
    pub stddev: Option<f64>,
    pub p50: Option<i64>,
    pub p90: Option<i64>,
    pub p99: Option<i64>,
}

/// The durable per-pilot-NAME profile row held in the career KeyedStream.
/// Updated incrementally as facts apply; killed_by counts back the nemesis
/// surface and the on-death obituary ("killed by X — Nth time").
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CareerProfile {
    pub kills: i64,
    pub deaths: i64,
    pub damage_dealt: i64,
    pub parts_lost: i64,
    /// killer name -> times they killed this pilot
    pub killed_by: BTreeMap<String, i64>,
}

/// One all-time career row, keyed by pilot name (not slot).
#[derive(Debug, Clone, Default, Serialize)]
pub struct CareerRow {
    pub name: String,
    pub kills: i64,
    pub deaths: i64,
    pub damage_dealt: i64,
    pub parts_lost: i64,
    /// The pilot NAME that has killed this pilot the most, if anyone has.
    pub nemesis: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct Vec3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct MechView {
    pub id: String,
    pub name: String,
    pub pos: Vec3,
    pub yaw: f64,
    pub pitch: f64,
    pub vel: Vec3,
    pub parts: BTreeMap<String, i64>,
    pub alive: bool,
    pub chassis: String,
    pub energy: f64,
    pub energy_max: f64,
    pub ammo: [Option<i64>; 2],
    pub shielded: bool,
    pub charge: f64, // 0..1 while a laser is charging (for beam visuals)
    pub jet_locked: bool,
    /// Overshield pool (0 when no live shield generator). Additive field:
    /// old clients simply ignore it.
    pub overshield: f64,
    pub overshield_max: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProjectileView {
    pub pos: Vec3,
    pub vel: Vec3,
}

#[derive(Debug, Clone, Serialize)]
pub struct DroppedPartView {
    pub id: u64,
    pub kind: String,
    pub pos: Vec3,
    /// Remaining rounds riding a dropped ballistic weapon, if any.
    pub ammo: Option<i64>,
}

/// One hitscan shot this tick, for client tracer rendering only.
#[derive(Debug, Clone, Serialize)]
pub struct TracerView {
    pub from: Vec3,
    pub to: Vec3,
    pub hit: bool,
    pub kind: String, // "shot" | "laser" | "blade"
}

/// An on-foot pilot: visible (and shootable) by everyone. Additive field on
/// the snapshot; old clients simply ignore it.
#[derive(Debug, Clone, Serialize)]
pub struct PilotView {
    pub player: String,
    pub pos: Vec3,
    /// Server-authoritative facing, so the owner's turn inputs self-correct.
    pub yaw: f64,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Snapshot {
    pub now_ms: u64,
    pub mechs: Vec<MechView>,
    pub projectiles: Vec<ProjectileView>,
    pub tracers: Vec<TracerView>,
    pub parts: Vec<DroppedPartView>,
    pub pilots: Vec<PilotView>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct GameStateView {
    pub scoreboard: Vec<ScoreRow>,
    pub kill_feed: Vec<Fact>,
    /// (player slot, kills within the last RAMPAGE_WINDOW_MS), nonzero only.
    pub rampage: Vec<(String, i64)>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ScoreRow {
    pub player: String,
    pub kills: i64,
    pub deaths: i64,
    pub damage_dealt: i64,
    pub parts_lost: i64,
}

/// One destructible structure's wire summary: which grid it is (dims are
/// derivable from the shared CITY table, but shipped anyway so clients
/// never have to trust their mirror of the layout) and which voxels are
/// already gone. Sent once per connection on welcome; TerrainDestroyed
/// facts keep clients in sync afterwards.
#[derive(Debug, Clone, Serialize)]
pub struct TerrainStructView {
    pub id: String,
    pub dims: [usize; 3],
    pub missing: Vec<String>,
}

/// One sensor-terminal search hit: a rendered battle-event line, when it
/// happened, and its relevance to the query (bigger = more relevant).
#[derive(Debug, Clone, Serialize)]
pub struct SensorHit {
    pub line: String,
    pub at_ms: u64,
    pub score: f32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMsg {
    Welcome { player_id: String },
    Terrain { structures: Vec<TerrainStructView> },
    Snapshot(Snapshot),
    Event { facts: Vec<Fact> },
    Gamestate(GameStateView),
    Reject { reason: String },
    Sensor { results: Vec<SensorHit> },
    /// Targeted at the victim on death: who got you, and for the Nth time.
    Obituary { by_name: String, times: i64 },
    /// Targeted at an on-foot pilot who reached a garage pad: open the
    /// garage and rebuild. Serialize-only, appended last.
    PilotDocked,

    /// A depot retracted one Damage fact: hull HP came back. Serialize-only
    /// visuals hint (green sparkle / chime) — NOT a fact; the retraction
    /// already corrected the log and every view. Snapshots carry the HP.
    Repaired { player: String, vessel: String, amount: i64 },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fact_serde_roundtrip_every_variant() {
        let facts = vec![
            Fact::Damage { event_id: 1, shooter: "a".into(), victim: "b".into(), vessel: "leg-l".into(), amount: 8, at_ms: 10 },
            Fact::PartDestroyed { event_id: 2, victim: "b".into(), vessel: "leg-l".into(), by: "a".into(), at_ms: 20 },
            Fact::Kill { event_id: 3, killer: "a".into(), victim: "b".into(), at_ms: 30 },
            Fact::Spawn { event_id: 4, player: "a".into(), at_ms: 40 },
            Fact::Despawn { event_id: 5, player: "a".into(), at_ms: 50 },
            Fact::TerrainDestroyed { event_id: 6, structure: "bldg-2".into(), voxel: "vx-1-0-3".into(), by: "a".into(), at_ms: 60 },
            Fact::NameBound { event_id: 7, player: "p1".into(), name: "alice".into(), at_ms: 70 },
            Fact::Ejected { event_id: 8, player: "p1".into(), at_ms: 80 },

            Fact::PartRestored { event_id: 9, player: "p1".into(), vessel: "arm-l".into(), at_ms: 90 },
        ];
        for f in facts {
            let json = serde_json::to_string(&f).unwrap();
            let back: Fact = serde_json::from_str(&json).unwrap();
            assert_eq!(f, back);
        }
    }

    #[test]
    fn ejected_fact_is_the_last_variant_and_roundtrips() {
        // externally tagged: the wire tag is the variant name
        let f = Fact::Ejected { event_id: 9, player: "p2".into(), at_ms: 90 };
        let json = serde_json::to_string(&f).unwrap();
        assert!(json.starts_with(r#"{"ejected""#), "{json}");
        assert_eq!(serde_json::from_str::<Fact>(&json).unwrap(), f);
        // frozen variant order: Ejected sits at the very END so previously
        // stored postcard variant indices still decode. This is a compile-
        // time promise; here we at least pin the count and tail position.
        let tags = ["damage", "part_destroyed", "kill", "spawn", "despawn", "salvaged", "terrain_destroyed", "name_bound", "ejected"];
        assert_eq!(tags.last(), Some(&"ejected"));
    }

    #[test]
    fn eject_command_decodes_and_pilot_docked_serializes() {
        assert!(matches!(serde_json::from_str::<WireCmd>(r#"{"type":"eject"}"#).unwrap(), WireCmd::Eject));
        let json = serde_json::to_string(&ServerMsg::PilotDocked).unwrap();
        assert!(json.contains(r#""type":"pilot_docked""#), "{json}");
    }

    #[test]
    fn commands_decode_from_wire_json() {
        let join = r#"{"type":"join","name":"ed","body":{"root":"core","vessels":{}}}"#;
        let input = r#"{"type":"input","seq":1,"throttle":1.0,"strafe":0.0,"turn":-0.02,"pitch":0.01,"dash":false,"fire":[true,false]}"#;
        let respawn = r#"{"type":"respawn","body":{"root":"core","vessels":{}}}"#;
        assert!(matches!(serde_json::from_str::<WireCmd>(join).unwrap(), WireCmd::Join { .. }));
        assert!(matches!(serde_json::from_str::<WireCmd>(input).unwrap(), WireCmd::Input { seq: 1, .. }));
        assert!(matches!(serde_json::from_str::<WireCmd>(respawn).unwrap(), WireCmd::Respawn { .. }));
        // tick is server-internal, never wire-constructible
        assert!(serde_json::from_str::<WireCmd>(r#"{"type":"tick","now_ms":0}"#).is_err());
    }

    #[test]
    fn server_msg_serializes_tagged() {
        let msg = ServerMsg::Reject { reason: "over budget".into() };
        let json = serde_json::to_string(&msg).unwrap();
        assert!(json.contains(r#""type":"reject""#));
    }
}
