//! The 20 Hz world: kinematics, per-vessel hitboxes, hitscan and rockets,
//! part HP. Pure state machine — no I/O, no fold. Emits `Fact`s; structural
//! consequences (paperfold patches, papermold flips) happen client-side.

use std::collections::BTreeMap;

use crate::model::{
    AEGIS_COST, AEGIS_MS, AMMO_CRATE_REFILL, ARENA_HALF, ARMOR_MAX_PER_VESSEL, ARMOR_PLATE_HP,
    BLADE_ARC_DEG, BLADE_COST, BLADE_RANGE, CEILING, COLLAPSE_CAP, CRUSH_CAP_PER_CASCADE, CRUSH_DMG_PER_VOXEL, CRUSH_RADIUS, DASH_COOLDOWN_MS, DESTRUCTIBLE_MAX_HY, ENERGY_CAP, ENERGY_PER_MODULE, ENERGY_REGEN, Fact, FUEL_IGNITE_CORE, FUEL_IGNITE_PACK, FUEL_JET_FACTOR, FUEL_LEAK_DRAIN, FUEL_LEAK_HP, GRAVITY, HYPER_BURST_COOLDOWN_MS, HYPER_BURST_COST, HYPER_BURST_DECAY, HYPER_BURST_MULT, INPUT_STALE_MS, InputState, JET_ACCEL, JET_DRAIN, JET_MAX_RISE, JET_RECOVER, JUMP_IMPULSE, LASER_CHARGE_MAX_MS, LASER_DRAIN, OVERSHIELD_DELAY_MS, OVERSHIELD_MAX, OVERSHIELD_REGEN, PART_TTL_MS, PILOT_CRUSH_RADIUS, PILOT_JUMP_IMPULSE, PILOT_SPEED, POWER_MODULE_SPEED_PENALTY, SALVAGE_RANGE, STOMP_DMG_PER_SPEED, STOMP_MIN_SPEED, STOMP_RADIUS, TERRAIN_SALVAGE_EVERY, TracerView, Vec3, VOXEL_HP, VOXEL_SIZE, WEAPON_VESSEL_HP,
};
use crate::parts::{ARM_SLOTS, WeaponClass, WeaponKind};
use crate::parts::MechSpec;

const MECH_RADIUS: f64 = 1.0;
const DASH_DECAY: f64 = 0.85;

impl Vec3 {
    pub fn new(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3 { x, y, z }
    }
    fn add(self, o: Vec3) -> Vec3 {
        Vec3::new(self.x + o.x, self.y + o.y, self.z + o.z)
    }
    fn scale(self, s: f64) -> Vec3 {
        Vec3::new(self.x * s, self.y * s, self.z * s)
    }
    fn dist(self, o: Vec3) -> f64 {
        ((self.x - o.x).powi(2) + (self.y - o.y).powi(2) + (self.z - o.z).powi(2)).sqrt()
    }
    fn len(self) -> f64 {
        (self.x * self.x + self.y * self.y + self.z * self.z).sqrt()
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Aabb {
    pub min: Vec3,
    pub max: Vec3,
}

impl Aabb {
    fn centered(center: Vec3, half: Vec3) -> Aabb {
        Aabb {
            min: Vec3::new(center.x - half.x, center.y - half.y, center.z - half.z),
            max: Vec3::new(center.x + half.x, center.y + half.y, center.z + half.z),
        }
    }

    pub fn center(&self) -> Vec3 {
        self.min.add(self.max).scale(0.5)
    }

    /// Inclusive slab test: distance along `dir` (unit) from `origin` to
    /// entry, if the ray hits within `tmax`.
    fn ray_hit(&self, origin: Vec3, dir: Vec3, tmax: f64) -> Option<f64> {
        let mut t_enter = 0.0f64;
        let mut t_exit = tmax;
        for (o, d, lo, hi) in [
            (origin.x, dir.x, self.min.x, self.max.x),
            (origin.y, dir.y, self.min.y, self.max.y),
            (origin.z, dir.z, self.min.z, self.max.z),
        ] {
            if d.abs() < 1e-12 {
                if o < lo || o > hi {
                    return None;
                }
            } else {
                let (mut t0, mut t1) = ((lo - o) / d, (hi - o) / d);
                if t0 > t1 {
                    std::mem::swap(&mut t0, &mut t1);
                }
                t_enter = t_enter.max(t0);
                t_exit = t_exit.min(t1);
                if t_enter > t_exit {
                    return None;
                }
            }
        }
        Some(t_enter)
    }

    fn contains_xz(&self, x: f64, z: f64, pad: f64) -> bool {
        x >= self.min.x - pad && x <= self.max.x + pad && z >= self.min.z - pad && z <= self.max.z + pad
    }
}

pub struct Mech {
    pub id: String,
    pub name: String,
    pub spec: MechSpec,
    /// Remaining HP per still-existing vessel; destroyed vessels are removed.
    pub vessel_hp: BTreeMap<String, i64>,
    pub pos: Vec3,
    pub yaw: f64,
    pub pitch: f64,
    pub vel: Vec3,
    pub alive: bool,
    pub armor: BTreeMap<String, u32>,
    pub vy: f64,
    /// true after the pilot ejected: the mech is a HUSK — no input, no
    /// fire, but its hitboxes and remaining vessel_hp stay live targets.
    pub pilot_out: bool,
    pub energy: f64,
    pub energy_max: f64,
    pub ammo: [Option<i64>; 2],
    pub shield_until_ms: u64,
    /// Overshield pool from a live shield generator; 0 without one. Absorbs
    /// all incoming damage before hull and regenerates after a quiet window.
    pub overshield: f64,
    /// Last moment any damage reached this mech (overshield regen gate).
    last_damaged_ms: u64,
    /// true after the battery hit 0 mid-burn; jets stay dead until recovery
    pub jet_locked: bool,
    /// ms of laser charge accumulated per slot while the trigger is held
    pub charge_ms: [f64; 2],
    input: InputState,
    input_at_ms: u64,
    /// Latched jump edge: input packets outpace sim ticks, so a one-packet
    /// jump press must survive until the next tick evaluates it.
    jump_latch: bool,
    /// Latched hyper-burst edge — same 60Hz-input-vs-20Hz-sim rationale.
    burst_latch: bool,
    dash_vel: Vec3,
    burst_vel: Vec3,
    next_dash_ms: u64,
    next_burst_ms: u64,
    next_fire_ms: [u64; 2],
    /// Salvaged battery packs bolted on mid-match: heavy, like garage
    /// power modules, so each one costs the same 0.5 u/s of top speed.
    battery_modules: u32,
    /// The loadout as built in the garage — `shed_vessel` takes weapons out
    /// of `spec.weapons` when arms come off, so depot regrowth restores the
    /// original gun from this copy (with REGROW_AMMO_FRAC of a magazine).
    original_weapons: [Option<WeaponKind>; 2],
}

impl Mech {
    fn alive_vessels(&self) -> std::collections::BTreeSet<String> {
        self.vessel_hp.keys().cloned().collect()
    }

    pub fn current_speed(&self) -> f64 {
        (self.spec.chassis.speed(&self.alive_vessels())
            - (self.spec.power_modules + self.battery_modules) as f64 * POWER_MODULE_SPEED_PENALTY)
            .max(1.0)
    }

    pub fn shielded(&self, now_ms: u64) -> bool {
        self.shield_until_ms > now_ms
    }

    /// Overshield capacity: 100 while the generator vessel lives, else 0.
    pub fn overshield_max(&self) -> f64 {
        if self.vessel_hp.contains_key("shield-gen") { OVERSHIELD_MAX } else { 0.0 }
    }

    /// Is the fuel tank alive but holed (below half HP)?
    fn fuel_leaking(&self) -> bool {
        self.vessel_hp.get("fuel-tank").is_some_and(|hp| *hp < FUEL_LEAK_HP)
    }

    /// Last moment any damage reached this mech (depot quiet-window gate).
    pub fn last_damaged_ms(&self) -> u64 {
        self.last_damaged_ms
    }

    pub fn dash_vel_magnitude(&self) -> f64 {
        self.dash_vel.len()
    }

    pub fn burst_vel_magnitude(&self) -> f64 {
        self.burst_vel.len()
    }

    /// True horizontal velocity including dash and hyper-burst components —
    /// what snapshots report, so clients can render speed effects honestly.
    pub fn total_vel(&self) -> Vec3 {
        self.vel.add(self.dash_vel).add(self.burst_vel)
    }

    fn core_height(&self) -> f64 {
        match self.spec.chassis {
            crate::parts::Chassis::Biped => 3.0,
            crate::parts::Chassis::Quad => 2.5,
            crate::parts::Chassis::Tracked => 2.0,
        }
    }

    pub fn eye(&self) -> Vec3 {
        Vec3::new(self.pos.x, self.pos.y + self.core_height(), self.pos.z)
    }

    /// World-space AABB for a vessel (axis-aligned; yaw is cosmetic — PS1 rules).
    fn vessel_aabb(&self, vessel: &str) -> Aabb {
        let h = self.core_height();
        let p = self.pos;
        let at = |dx: f64, y: f64, dz: f64, hx: f64, hy: f64, hz: f64| {
            Aabb::centered(Vec3::new(p.x + dx, p.y + y, p.z + dz), Vec3::new(hx, hy, hz))
        };
        match vessel {
            "core" => at(0.0, h, 0.0, 1.0, 1.0, 1.0),
            "head" => at(0.0, h + 1.25, 0.2, 0.32, 0.25, 0.38),
            "pack" => at(0.0, h + 0.1, -1.25, 0.6, 0.5, 0.3),
            // pack-mounted subsystems: small soft boxes hugging the torso.
            // shield-gen rides the pack's LEFT side (+x = screen-left, like arm-l)
            "shield-gen" => at(1.0, h + 0.1, -1.25, 0.35, 0.4, 0.25),
            "fuel-tank" => at(0.0, h - 0.75, -1.25, 0.45, 0.3, 0.25),
            // world +x renders screen-left for the wielder, so the LEFT arm
            // lives at +x (and reads correctly mirrored on facing mechs)
            "arm-l" => at(1.5, h, 0.0, 0.5, 0.5, 1.0),
            "arm-r" => at(-1.5, h, 0.0, 0.5, 0.5, 1.0),
            "leg-l" => at(-0.6, 1.5, 0.0, 0.4, 1.5, 0.4),
            "leg-r" => at(0.6, 1.5, 0.0, 0.4, 1.5, 0.4),
            "leg-fl" => at(-1.2, 1.25, 1.2, 0.4, 1.25, 0.4),
            "leg-fr" => at(1.2, 1.25, 1.2, 0.4, 1.25, 0.4),
            "leg-bl" => at(-1.2, 1.25, -1.2, 0.4, 1.25, 0.4),
            "leg-br" => at(1.2, 1.25, -1.2, 0.4, 1.25, 0.4),
            "treads" => at(0.0, 0.5, 0.0, 1.5, 0.5, 2.0),
            _ => at(0.0, h, 0.0, 0.5, 0.5, 0.5),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartKind {
    Weapon(WeaponKind),
    Plate,
    AmmoCrate,
    Battery,
}

impl PartKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            PartKind::Weapon(k) => k.as_str(),
            PartKind::Plate => "plate",
            PartKind::AmmoCrate => "ammo",
            PartKind::Battery => "battery",
        }
    }
}

/// One salvageable part lying in the arena. Weapon drops carry whatever
/// ammo their previous owner had left — looting a dry gun is a real risk.
#[derive(Debug, Clone)]
pub struct DroppedPart {
    pub id: u64,
    pub kind: PartKind,
    pub pos: Vec3,
    pub ammo: Option<i64>,
    expires_ms: u64,
}

/// An on-foot pilot: one tiny vessel of a target, killed by ANY damage.
pub struct Pilot {
    pub player_id: String,
    pub pos: Vec3,
    pub yaw: f64,
    pub vy: f64,
    /// set once the pilot has reached a garage pad (re-mech ready)
    pub docked: bool,
    input: InputState,
    input_at_ms: u64,
    jump_latch: bool,
}

impl Pilot {
    /// The pilot's single small hitbox: a 0.5 x 1.2 x 0.5 AABB on the ground.
    pub fn aabb(&self) -> Aabb {
        Aabb::centered(Vec3::new(self.pos.x, self.pos.y + 0.6, self.pos.z), Vec3::new(0.25, 0.6, 0.25))
    }
}

struct Projectile {
    owner: String,
    pos: Vec3,
    vel: Vec3,
    damage: i64,
    splash_radius: f64,
    splash_damage: i64,
}

pub struct World {
    mechs: BTreeMap<String, Mech>,
    pilots: BTreeMap<String, Pilot>,
    projectiles: Vec<Projectile>,
    obstacles: Vec<Aabb>,
    structures: Vec<VoxelStructure>,
    tracers: Vec<TracerView>,
    dropped: Vec<DroppedPart>,
    next_part_id: u64,
    pub now_ms: u64,
    next_event_id: u64,
}

/// The city: one authored table, mirrored verbatim in client game.ts
/// (CITY). Tuples are (x, y-center, z, hx, hy, hz).
pub const CITY: &[(f64, f64, f64, f64, f64, f64)] = &[
    (14.0, 11.0, 14.0, 5.0, 11.0, 5.0),
    (-14.0, 14.0, 14.0, 5.0, 14.0, 5.0),
    (14.0, 9.0, -14.0, 5.0, 9.0, 5.0),
    (-14.0, 12.0, -14.0, 5.0, 12.0, 5.0),
    (0.0, 27.0, 34.0, 8.0, 27.0, 6.0),
    (18.0, 6.0, 32.0, 4.0, 6.0, 4.0),
    (30.0, 16.0, 40.0, 6.0, 16.0, 5.0),
    (-18.0, 4.0, 32.0, 4.0, 4.0, 4.0),
    (-32.0, 20.0, 38.0, 6.0, 20.0, 5.0),
    (0.0, 24.0, -34.0, 8.0, 24.0, 6.0),
    (22.0, 8.0, -34.0, 5.0, 8.0, 5.0),
    (-22.0, 13.0, -36.0, 5.0, 13.0, 4.0),
    (38.0, 18.0, -40.0, 4.0, 18.0, 4.0),
    (-36.0, 5.0, -40.0, 5.0, 5.0, 5.0),
    (36.0, 22.0, 0.0, 6.0, 22.0, 8.0),
    (34.0, 7.0, 18.0, 4.0, 7.0, 4.0),
    (44.0, 10.0, -16.0, 4.0, 10.0, 4.0),
    (-36.0, 25.0, 0.0, 6.0, 25.0, 8.0),
    (-34.0, 9.0, 18.0, 4.0, 9.0, 4.0),
    (-44.0, 6.0, -16.0, 4.0, 6.0, 4.0),
    (8.0, 4.0, 26.0, 3.0, 4.0, 3.0),
    (24.0, 11.0, 26.0, 3.0, 11.0, 3.0),
    (-26.0, 10.0, 28.0, 3.0, 10.0, 3.0),
    (28.0, 6.0, -24.0, 3.0, 6.0, 3.0),
    (-28.0, 9.0, -26.0, 3.0, 9.0, 3.0),
    (44.0, 5.0, 34.0, 3.0, 5.0, 3.0),
    (-44.0, 7.0, 36.0, 3.0, 7.0, 3.0),
    (46.0, 8.0, -30.0, 3.0, 8.0, 3.0),
    (14.0, 20.5, 0.0, 2.0, 0.5, 10.0),
    (-14.0, 23.5, 0.0, 2.0, 0.5, 10.0),
    (0.0, 30.5, 0.0, 12.0, 0.5, 2.0),
];

pub fn arena_obstacles() -> Vec<Aabb> {
    CITY.iter()
        .map(|&(x, yc, z, hx, hy, hz)| {
            Aabb::centered(Vec3::new(x, yc, z), Vec3::new(hx, hy, hz))
        })
        .collect()
}

// ---- destructible terrain ---------------------------------------------------

/// A destructible structure: its footprint AABB voxelized on a regular grid.
/// Each cell carries HP; a cell at 0 no longer blocks movement or rays. The
/// grid is derived deterministically from the structure's AABB so clients
/// mirror it from the same CITY tuple with no extra wire data.
pub struct VoxelStructure {
    pub id: String,
    pub bounds: Aabb,
    pub dims: [usize; 3],
    /// per-axis cell size: extent / dims (nominally VOXEL_SIZE)
    pub cell: Vec3,
    /// HP per voxel, indexed i + dims[0]*(j + dims[1]*k)
    pub hp: Vec<i64>,
    /// Lifetime count of voxels destroyed here (drives the salvage cadence).
    pub destroyed: u64,
}

impl VoxelStructure {
    pub fn from_city_tuple(id: String, t: (f64, f64, f64, f64, f64, f64)) -> VoxelStructure {
        let (x, yc, z, hx, hy, hz) = t;
        let bounds = Aabb::centered(Vec3::new(x, yc, z), Vec3::new(hx, hy, hz));
        let n = |e: f64| ((e / VOXEL_SIZE).ceil() as usize).max(1);
        let dims = [n(hx * 2.0), n(hy * 2.0), n(hz * 2.0)];
        let cell = Vec3::new(
            hx * 2.0 / dims[0] as f64,
            hy * 2.0 / dims[1] as f64,
            hz * 2.0 / dims[2] as f64,
        );
        let hp = vec![VOXEL_HP; dims[0] * dims[1] * dims[2]];
        VoxelStructure { id, bounds, dims, cell, hp, destroyed: 0 }
    }

    /// Live voxels NOT flood-fill-connected (6-face adjacency) to the ground
    /// layer (j == 0). Elevated structures (catwalk decks, min.y > 0) are
    /// exempt: they are thin one-layer decks that already fall-through when
    /// shot, so they never collapse structurally. Deterministic.
    pub fn unsupported(&self) -> Vec<[usize; 3]> {
        if self.bounds.min.y > 0.01 {
            return Vec::new(); // elevated deck: exempt from collapse
        }
        let [nx, ny, nz] = self.dims;
        let mut supported = vec![false; nx * ny * nz];
        let mut queue: Vec<[usize; 3]> = Vec::new();
        for k in 0..nz {
            for i in 0..nx {
                if self.live(i, 0, k) {
                    supported[self.idx(i, 0, k)] = true;
                    queue.push([i, 0, k]);
                }
            }
        }
        while let Some([i, j, k]) = queue.pop() {
            let mut visit = |i: usize, j: usize, k: usize| {
                if self.live(i, j, k) && !supported[self.idx(i, j, k)] {
                    supported[self.idx(i, j, k)] = true;
                    queue.push([i, j, k]);
                }
            };
            if i > 0 { visit(i - 1, j, k); }
            if i + 1 < nx { visit(i + 1, j, k); }
            if j > 0 { visit(i, j - 1, k); }
            if j + 1 < ny { visit(i, j + 1, k); }
            if k > 0 { visit(i, j, k - 1); }
            if k + 1 < nz { visit(i, j, k + 1); }
        }
        let mut out = Vec::new();
        for k in 0..nz {
            for j in 0..ny {
                for i in 0..nx {
                    if self.live(i, j, k) && !supported[self.idx(i, j, k)] {
                        out.push([i, j, k]);
                    }
                }
            }
        }
        out
    }

    pub fn idx(&self, i: usize, j: usize, k: usize) -> usize {
        i + self.dims[0] * (j + self.dims[1] * k)
    }

    pub fn voxel_id(v: [usize; 3]) -> String {
        format!("vx-{}-{}-{}", v[0], v[1], v[2])
    }

    pub fn voxel_aabb(&self, i: usize, j: usize, k: usize) -> Aabb {
        let min = Vec3::new(
            self.bounds.min.x + i as f64 * self.cell.x,
            self.bounds.min.y + j as f64 * self.cell.y,
            self.bounds.min.z + k as f64 * self.cell.z,
        );
        Aabb { min, max: min.add(self.cell) }
    }

    pub fn live(&self, i: usize, j: usize, k: usize) -> bool {
        self.hp[self.idx(i, j, k)] > 0
    }

    /// Grid index ranges whose cells overlap [x-pad, x+pad] × [z-pad, z+pad].
    fn column_range(&self, x: f64, z: f64, pad: f64) -> Option<(std::ops::Range<usize>, std::ops::Range<usize>)> {
        let clamp_axis = |lo: f64, hi: f64, min: f64, cell: f64, n: usize| -> Option<std::ops::Range<usize>> {
            let a = ((lo - min) / cell).floor().max(0.0) as usize;
            let b = ((hi - min) / cell).ceil().max(0.0) as usize;
            if a >= n || b == 0 { None } else { Some(a..b.min(n)) }
        };
        let xi = clamp_axis(x - pad, x + pad, self.bounds.min.x, self.cell.x, self.dims[0])?;
        let zi = clamp_axis(z - pad, z + pad, self.bounds.min.z, self.cell.z, self.dims[2])?;
        Some((xi, zi))
    }

    /// Highest live-voxel top under (x, z) that is at or below `ymax`.
    fn top_below(&self, x: f64, z: f64, pad: f64, ymax: f64) -> f64 {
        let Some((xi, zi)) = self.column_range(x, z, pad) else { return 0.0 };
        let mut top = 0.0f64;
        for k in zi {
            for i in xi.clone() {
                for j in (0..self.dims[1]).rev() {
                    if self.live(i, j, k) {
                        let t = self.bounds.min.y + (j + 1) as f64 * self.cell.y;
                        if t <= ymax {
                            top = top.max(t);
                            break;
                        }
                    }
                }
            }
        }
        top
    }

    /// Does any live voxel block a hull at height `y` on column (x, z)?
    fn blocks(&self, x: f64, z: f64, y: f64, pad: f64) -> bool {
        if !self.bounds.contains_xz(x, z, pad) {
            return false;
        }
        let Some((xi, zi)) = self.column_range(x, z, pad) else { return false };
        for k in zi {
            for i in xi.clone() {
                for j in 0..self.dims[1] {
                    if !self.live(i, j, k) {
                        continue;
                    }
                    let lo = self.bounds.min.y + j as f64 * self.cell.y;
                    let hi = lo + self.cell.y;
                    if hi > y + 0.3 && lo < y + 3.5 {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Nearest live voxel the ray hits, after a cheap bounding-AABB reject.
    fn ray_hit(&self, origin: Vec3, dir: Vec3, tmax: f64) -> Option<(f64, [usize; 3])> {
        self.bounds.ray_hit(origin, dir, tmax)?;
        let mut best: Option<(f64, [usize; 3])> = None;
        for k in 0..self.dims[2] {
            for j in 0..self.dims[1] {
                for i in 0..self.dims[0] {
                    if !self.live(i, j, k) {
                        continue;
                    }
                    if let Some(t) = self.voxel_aabb(i, j, k).ray_hit(origin, dir, tmax) {
                        if best.is_none_or(|(bt, _)| t < bt) {
                            best = Some((t, [i, j, k]));
                        }
                    }
                }
            }
        }
        best
    }

    pub fn missing(&self) -> Vec<String> {
        let mut out = Vec::new();
        for k in 0..self.dims[2] {
            for j in 0..self.dims[1] {
                for i in 0..self.dims[0] {
                    if !self.live(i, j, k) {
                        out.push(Self::voxel_id([i, j, k]));
                    }
                }
            }
        }
        out
    }
}

/// Split the authored CITY into static AABBs (tall towers, indestructible)
/// and voxelized destructible structures (lower/mid buildings + catwalks).
/// Ids are `bldg-{index into CITY}` so both sides agree with no negotiation.
pub fn split_city() -> (Vec<Aabb>, Vec<VoxelStructure>) {
    let mut stat = Vec::new();
    let mut structures = Vec::new();
    for (i, &t) in CITY.iter().enumerate() {
        let (x, yc, z, hx, hy, hz) = t;
        if hy <= DESTRUCTIBLE_MAX_HY {
            structures.push(VoxelStructure::from_city_tuple(format!("bldg-{i}"), t));
        } else {
            stat.push(Aabb::centered(Vec3::new(x, yc, z), Vec3::new(hx, hy, hz)));
        }
    }
    (stat, structures)
}

impl World {
    pub fn new(obstacles: Vec<Aabb>) -> World {
        World::with_structures(obstacles, Vec::new())
    }

    pub fn with_structures(obstacles: Vec<Aabb>, structures: Vec<VoxelStructure>) -> World {
        World { mechs: BTreeMap::new(), pilots: BTreeMap::new(), projectiles: Vec::new(), obstacles, structures, tracers: Vec::new(), dropped: Vec::new(), next_part_id: 0, now_ms: 0, next_event_id: 0 }
    }

    pub fn obstacles(&self) -> &[Aabb] {
        &self.obstacles
    }

    pub fn structures(&self) -> &[VoxelStructure] {
        &self.structures
    }

    pub fn mech(&self, id: &str) -> Option<&Mech> {
        self.mechs.get(id)
    }

    /// Test-only teleport: reposition an on-foot pilot.
    #[cfg(test)]
    pub fn set_pilot_pos(&mut self, id: &str, pos: Vec3) {
        if let Some(p) = self.pilots.get_mut(id) {
            p.pos = pos;
        }
    }

    /// Test-only surgical strike: remove a vessel outright (no facts).
    #[cfg(test)]
    pub fn strip_vessel(&mut self, id: &str, vessel: &str) {
        if let Some(m) = self.mechs.get_mut(id) {
            m.vessel_hp.remove(vessel);
        }
    }

    pub fn mechs(&self) -> impl Iterator<Item = &Mech> {
        self.mechs.values()
    }

    pub fn projectiles(&self) -> impl Iterator<Item = (Vec3, Vec3)> + '_ {
        self.projectiles.iter().map(|p| (p.pos, p.vel))
    }

    pub fn projectile_count(&self) -> usize {
        self.projectiles.len()
    }

    pub fn dropped_parts(&self) -> impl Iterator<Item = &DroppedPart> {
        self.dropped.iter()
    }

    fn drop_part_with_ammo(&mut self, kind: PartKind, ammo: Option<i64>, around: Vec3, idx: usize) {
        // deterministic scatter ring around the wreck
        let a = idx as f64 * 2.4;
        self.dropped.push(DroppedPart {
            id: self.next_part_id,
            kind,
            pos: Vec3::new(
                (around.x + a.cos() * 2.5).clamp(-ARENA_HALF, ARENA_HALF),
                0.0,
                (around.z + a.sin() * 2.5).clamp(-ARENA_HALF, ARENA_HALF),
            ),
            ammo,
            expires_ms: self.now_ms + PART_TTL_MS,
        });
        self.next_part_id += 1;
    }

    fn drop_part(&mut self, kind: PartKind, around: Vec3, idx: usize) {
        self.drop_part_with_ammo(kind, None, around, idx);
    }

    /// Everything a destroyed vessel sheds: its weapon (arms) and its plates.
    fn shed_vessel(&mut self, victim: &str, vessel: &str, base_idx: &mut usize) {
        let Some(m) = self.mechs.get_mut(victim) else { return };
        let pos = m.pos;
        let mut drops: Vec<(PartKind, Option<i64>)> = Vec::new();
        if let Some(slot) = ARM_SLOTS.iter().position(|a| *a == vessel) {
            if let Some(kind) = m.spec.weapons[slot].take() {
                let ammo = m.ammo[slot].take();
                drops.push((PartKind::Weapon(kind), ammo));
                // supply drops ride along with the weapon class
                match kind.class() {
                    WeaponClass::Ballistic => drops.push((PartKind::AmmoCrate, None)),
                    WeaponClass::Energy => drops.push((PartKind::Battery, None)),
                }
            }
        }
        if vessel == "pack" || vessel == "shield-gen" {
            drops.push((PartKind::Battery, None));
        }
        // fuel-tank drops nothing: it detonated
        if let Some(plates) = m.armor.remove(vessel) {
            for _ in 0..plates {
                drops.push((PartKind::Plate, None));
            }
        }
        for (kind, ammo) in drops {
            self.drop_part_with_ammo(kind, ammo, pos, *base_idx);
            *base_idx += 1;
        }
    }

    /// Salvage `part_id` onto `target` for `player`. Validates range and
    /// attach rules; returns the fact to log (event_id stamped by the engine).
    pub fn salvage(&mut self, player: &str, part_id: u64, target: &str) -> Result<Fact, String> {
        let Some(m) = self.mechs.get(player) else { return Err("no such mech".into()) };
        if !m.alive {
            return Err("dead mechs cannot salvage".into());
        }
        let Some(pi) = self.dropped.iter().position(|p| p.id == part_id) else {
            return Err("part is gone".into());
        };
        let part = self.dropped[pi].clone();
        let cheb = (part.pos.x - m.pos.x).abs().max((part.pos.z - m.pos.z).abs());
        if cheb > SALVAGE_RANGE {
            return Err("part out of range".into());
        }
        let m = self.mechs.get_mut(player).unwrap();
        match part.kind {
            PartKind::Weapon(kind) => {
                let Some(slot) = ARM_SLOTS.iter().position(|a| *a == target) else {
                    return Err(format!("{target} is not a weapon hardpoint"));
                };
                if m.vessel_hp.contains_key(target) {
                    return Err(format!("{target} already carries a working arm"));
                }
                m.vessel_hp.insert(target.to_string(), WEAPON_VESSEL_HP);
                m.spec.weapons[slot] = Some(kind);
                // a looted gun holds only what its last owner left in it
                m.ammo[slot] = part.ammo.or_else(|| kind.ammo_max().map(|_| 0));
                m.charge_ms[slot] = 0.0;
            }
            PartKind::AmmoCrate => {
                let mut restored = false;
                for slot in 0..2 {
                    if let (Some(kind), Some(ammo)) = (m.spec.weapons[slot], m.ammo[slot].as_mut()) {
                        if let Some(max) = kind.ammo_max() {
                            *ammo = (*ammo + (max as f64 * AMMO_CRATE_REFILL) as i64).min(max);
                            restored = true;
                        }
                    }
                }
                if !restored {
                    return Err("no ballistic weapons to feed".into());
                }
            }
            PartKind::Battery => {
                if m.energy_max >= ENERGY_CAP {
                    return Err("battery already at capacity".into());
                }
                m.energy_max = (m.energy_max + ENERGY_PER_MODULE).min(ENERGY_CAP);
                m.energy = m.energy_max;
                // batteries are heavy: same speed penalty as a power module
                m.battery_modules += 1;
            }
            PartKind::Plate => {
                let Some(hp) = m.vessel_hp.get_mut(target) else {
                    return Err(format!("no living vessel {target}"));
                };
                let plates = m.armor.entry(target.to_string()).or_insert(0);
                if *plates as usize >= ARMOR_MAX_PER_VESSEL {
                    return Err(format!("{target} is already fully plated"));
                }
                *plates += 1;
                *hp += ARMOR_PLATE_HP;
            }
        }
        self.dropped.remove(pi);
        Ok(Fact::Salvaged {
            event_id: 0,
            player: player.to_string(),
            part_id,
            kind: part.kind.as_str().to_string(),
            vessel: target.to_string(),
            at_ms: self.now_ms,
        })
    }

    /// Depot hull repair: give `amount` HP back to a living vessel, capped
    /// at the vessel's garage-spec base (armor bonus included; plates bolted
    /// on mid-match can leave the vessel above cap — then nothing heals but
    /// the retraction still stands: the log is corrected truth). Returns the
    /// HP actually applied, or None when the mech/vessel doesn't qualify.
    pub fn repair_vessel(&mut self, id: &str, vessel: &str, amount: i64) -> Option<i64> {
        let m = self.mechs.get_mut(id)?;
        if !m.alive {
            return None;
        }
        let cap = *m.spec.vessel_hp.get(vessel)?;
        let hp = m.vessel_hp.get_mut(vessel)?;
        let healed = (cap - *hp).clamp(0, amount);
        *hp += healed;
        Some(healed)
    }

    /// Depot limb regrowth: bring a severed vessel back at its garage-spec
    /// base HP. A regrown arm returns with its ORIGINAL weapon (shed took it
    /// out of `spec.weapons` when the arm came off) and a quarter magazine.
    /// Returns false when the mech is dead/missing or the vessel is not a
    /// severed spec vessel.
    pub fn restore_vessel(&mut self, id: &str, vessel: &str) -> bool {
        let Some(m) = self.mechs.get_mut(id) else { return false };
        if !m.alive || m.vessel_hp.contains_key(vessel) {
            return false;
        }
        let Some(&base) = m.spec.vessel_hp.get(vessel) else { return false };
        m.vessel_hp.insert(vessel.to_string(), base);
        if let Some(slot) = ARM_SLOTS.iter().position(|a| *a == vessel) {
            if m.spec.weapons[slot].is_none() {
                m.spec.weapons[slot] = m.original_weapons[slot];
            }
            m.ammo[slot] = m.spec.weapons[slot].and_then(|w| {
                w.ammo_max().map(|max| (max as f64 * crate::model::REGROW_AMMO_FRAC) as i64)
            });
            m.charge_ms[slot] = 0.0;
        }
        true
    }

    pub fn spawn_mech(&mut self, id: &str, name: &str, spec: MechSpec, x: f64, z: f64, yaw: f64) {
        self.pilots.remove(id); // re-mech: the fresh body carries a fresh pilot
        let vessel_hp = spec.vessel_hp.clone();
        let has_shield_gen = vessel_hp.contains_key("shield-gen");
        let armor = spec.armor.clone();
        let energy_max = spec.energy_max;
        let ammo = [
            spec.weapons[0].and_then(|w| w.ammo_max()),
            spec.weapons[1].and_then(|w| w.ammo_max()),
        ];
        let original_weapons = spec.weapons;
        self.mechs.insert(
            id.to_string(),
            Mech {
                id: id.to_string(),
                name: name.to_string(),
                spec,
                vessel_hp,
                pos: Vec3::new(x, 0.0, z),
                yaw,
                pitch: 0.0,
                vel: Vec3::default(),
                alive: true,
                armor,
                vy: 0.0,
                pilot_out: false,
                energy: energy_max,
                energy_max,
                ammo,
                shield_until_ms: 0,
                overshield: if has_shield_gen { OVERSHIELD_MAX } else { 0.0 },
                last_damaged_ms: 0,
                jet_locked: false,
                charge_ms: [0.0, 0.0],
                input: InputState::default(),
                input_at_ms: u64::MAX, // fresh spawn: nothing stale yet
                jump_latch: false,
                burst_latch: false,
                dash_vel: Vec3::default(),
                burst_vel: Vec3::default(),
                next_dash_ms: 0,
                next_burst_ms: 0,
                next_fire_ms: [0, 0],
                battery_modules: 0,
                original_weapons,
            },
        );
    }

    pub fn remove_mech(&mut self, id: &str) {
        self.mechs.remove(id);
    }

    pub fn pilot(&self, id: &str) -> Option<&Pilot> {
        self.pilots.get(id)
    }

    pub fn pilots(&self) -> impl Iterator<Item = &Pilot> {
        self.pilots.values()
    }

    pub fn remove_pilot(&mut self, id: &str) {
        self.pilots.remove(id);
    }

    /// Punch out: the mech becomes a husk (keeps its hitboxes and HP, stops
    /// accepting input) and an on-foot pilot appears just behind it.
    pub fn eject(&mut self, id: &str) -> Result<(), String> {
        let Some(m) = self.mechs.get_mut(id) else { return Err("no mech to eject from".into()) };
        if !m.alive {
            return Err("dead mechs have no pilot to eject".into());
        }
        if m.pilot_out {
            return Err("already ejected".into());
        }
        m.pilot_out = true;
        m.input = InputState::default();
        // pop out 2u behind the husk so it never pins its own pilot
        let pos = Vec3::new(
            (m.pos.x - m.yaw.sin() * 2.0).clamp(-ARENA_HALF, ARENA_HALF),
            m.pos.y,
            (m.pos.z - m.yaw.cos() * 2.0).clamp(-ARENA_HALF, ARENA_HALF),
        );
        let yaw = m.yaw;
        self.pilots.insert(
            id.to_string(),
            Pilot {
                player_id: id.to_string(),
                pos,
                yaw,
                vy: 0.0,
                docked: false,
                input: InputState::default(),
                input_at_ms: u64::MAX,
                jump_latch: false,
            },
        );
        Ok(())
    }

    /// Mark pilots standing within `radius` (horizontal) of a pad as docked.
    /// Returns (player, pad index) for each NEWLY docked pilot.
    pub fn dock_pilots(&mut self, pads: &[(f64, f64)], radius: f64) -> Vec<(String, usize)> {
        let mut out = Vec::new();
        for p in self.pilots.values_mut() {
            if p.docked {
                continue;
            }
            let hit = pads
                .iter()
                .position(|&(x, z)| (p.pos.x - x).hypot(p.pos.z - z) <= radius && p.pos.y < 2.0);
            if let Some(i) = hit {
                p.docked = true;
                out.push((p.player_id.clone(), i));
            }
        }
        out
    }

    pub fn set_input(&mut self, id: &str, input: InputState) {
        if let Some(p) = self.pilots.get_mut(id) {
            // on foot: movement + jump only (fire/jets/dash/burst are dead metal)
            p.input_at_ms = self.now_ms;
            if input.jump {
                p.jump_latch = true;
            }
            p.input = InputState {
                throttle: input.throttle.clamp(-1.0, 1.0),
                strafe: input.strafe.clamp(-1.0, 1.0),
                turn: input.turn.clamp(-0.5, 0.5),
                pitch: input.pitch.clamp(-1.4, 1.4),
                jump: input.jump,
                ..InputState::default()
            };
            return;
        }
        if let Some(m) = self.mechs.get_mut(id) {
            if m.pilot_out {
                return; // husks do not accept input
            }
            m.input_at_ms = self.now_ms;
            if input.jump {
                m.jump_latch = true;
            }
            if input.burst {
                m.burst_latch = true;
            }
            m.input = InputState {
                throttle: input.throttle.clamp(-1.0, 1.0),
                strafe: input.strafe.clamp(-1.0, 1.0),
                turn: input.turn.clamp(-0.5, 0.5),
                pitch: input.pitch.clamp(-1.4, 1.4),
                dash: input.dash,
                jump: input.jump,
                jet: input.jet,
                burst: input.burst,
                fire: input.fire,
            };
        }
    }

    fn next_fact_id(&mut self) -> u64 {
        let id = self.next_event_id;
        self.next_event_id += 1;
        id
    }

    /// Hitscan lines fired during the last `step`, cleared on read.
    pub fn take_tracers(&mut self) -> Vec<TracerView> {
        std::mem::take(&mut self.tracers)
    }

    pub fn step(&mut self, now_ms: u64) -> Vec<Fact> {
        let dt = (now_ms.saturating_sub(self.now_ms)) as f64 / 1000.0;
        self.now_ms = now_ms;
        self.tracers.clear();
        self.dropped.retain(|p| p.expires_ms > now_ms);
        let mut facts = Vec::new();

        let stomps = self.step_movement(dt, now_ms);
        self.step_pilots(dt, now_ms);
        // (shooter, victim, vessel, amount) damage applications this tick
        let mut hits: Vec<(String, String, String, i64)> = Vec::new();
        // a live mech WALKING over an on-foot pilot crushes it
        for p in self.pilots.values() {
            for m in self.mechs.values() {
                if !m.alive || m.pilot_out {
                    continue; // husks and wrecks crush nobody
                }
                let close = (m.pos.x - p.pos.x).hypot(m.pos.z - p.pos.z) < PILOT_CRUSH_RADIUS
                    && (m.pos.y - p.pos.y).abs() < 1.0;
                if close {
                    hits.push((m.id.clone(), p.player_id.clone(), "pilot".to_string(), 1));
                    break;
                }
            }
        }
        // hard landings crush whoever is underneath
        for (stomper, impact, at) in stomps {
            let damage = (((impact - STOMP_MIN_SPEED) * STOMP_DMG_PER_SPEED) as i64).min(150);
            if damage <= 0 {
                continue;
            }
            for other in self.mechs.values() {
                if other.id == stomper || !other.alive {
                    continue;
                }
                let close = (other.pos.x - at.x).abs() < STOMP_RADIUS
                    && (other.pos.z - at.z).abs() < STOMP_RADIUS
                    && (other.pos.y - at.y).abs() < 3.0;
                if !close {
                    continue;
                }
                // the stomp lands on the victim's topmost vessel
                if let Some(vessel) = other
                    .vessel_hp
                    .keys()
                    .max_by(|a, b| {
                        let ya = other.vessel_aabb(a).max.y;
                        let yb = other.vessel_aabb(b).max.y;
                        ya.partial_cmp(&yb).unwrap()
                    })
                    .cloned()
                {
                    hits.push((stomper.clone(), other.id.clone(), vessel, damage));
                }
            }
            // stomp proximity is instantly lethal to an on-foot pilot
            for p in self.pilots.values() {
                let close = (p.pos.x - at.x).abs() < STOMP_RADIUS
                    && (p.pos.z - at.z).abs() < STOMP_RADIUS
                    && (p.pos.y - at.y).abs() < 3.0;
                if close {
                    hits.push((stomper.clone(), p.player_id.clone(), "pilot".to_string(), damage));
                }
            }
        }
        // (shooter, structure index, voxel coords, amount) terrain damage
        let mut terrain_hits: Vec<(String, usize, [usize; 3], i64)> = Vec::new();
        self.step_fire(now_ms, &mut hits, &mut terrain_hits);
        self.step_projectiles(dt, &mut hits, &mut terrain_hits);
        self.apply_damage(hits, now_ms, &mut facts);
        self.apply_terrain_damage(terrain_hits, now_ms, &mut facts);
        facts
    }

    /// Highest walkable surface under (x, z): the floor, a static obstacle
    /// top the mech is above, or the top of a live voxel (destroyed voxels
    /// carry nobody — a blown-out catwalk drops you through the hole).
    fn ground_y(obstacles: &[Aabb], structures: &[VoxelStructure], x: f64, z: f64, y: f64) -> f64 {
        let pad = MECH_RADIUS * 0.5;
        let stat = obstacles
            .iter()
            .filter(|o| o.contains_xz(x, z, pad) && o.max.y <= y + 0.2)
            .map(|o| o.max.y)
            .fold(0.0, f64::max);
        structures
            .iter()
            .filter(|s| s.bounds.contains_xz(x, z, pad))
            .map(|s| s.top_below(x, z, pad, y + 0.2))
            .fold(stat, f64::max)
    }

    fn step_movement(&mut self, dt: f64, now_ms: u64) -> Vec<(String, f64, Vec3)> {
        // (stomper, impact speed, landing spot) for hard landings this tick
        let mut stomps: Vec<(String, f64, Vec3)> = Vec::new();
        let obstacles = self.obstacles.clone();
        // borrow dance: mechs are mutated below, so lift the structures out
        let structures = std::mem::take(&mut self.structures);
        for m in self.mechs.values_mut() {
            if !m.alive || m.pilot_out {
                // wrecks and uncrewed husks: inert (no movement, no drains)
                m.energy = (m.energy + ENERGY_REGEN * dt).min(m.energy_max);
                continue;
            }
            // shared battery regenerates constantly; drains stack on top
            m.energy = (m.energy + ENERGY_REGEN * dt).min(m.energy_max);
            // a holed fuel tank bleeds the battery continuously
            if m.fuel_leaking() {
                m.energy = (m.energy - FUEL_LEAK_DRAIN * dt).max(0.0);
            }
            // overshield regenerates only after a quiet window with no damage
            if m.vessel_hp.contains_key("shield-gen")
                && now_ms >= m.last_damaged_ms + OVERSHIELD_DELAY_MS
            {
                m.overshield = (m.overshield + OVERSHIELD_REGEN * dt).min(OVERSHIELD_MAX);
            }
            // a client that stopped talking stops acting: zombie connections
            // must not keep firing or thrusting on their last packet
            if m.input_at_ms != u64::MAX && now_ms > m.input_at_ms + INPUT_STALE_MS {
                m.input = InputState::default();
            }
            m.yaw += m.input.turn;
            m.pitch = m.input.pitch;
            // top speed includes module weight penalties (power + salvaged batteries)
            let speed = m.current_speed();
            let (fx, fz) = (m.yaw.sin(), m.yaw.cos());
            let (rx, rz) = (m.yaw.cos(), -m.yaw.sin());
            m.vel = Vec3::new(
                (fx * m.input.throttle + rx * m.input.strafe) * speed,
                0.0,
                (fz * m.input.throttle + rz * m.input.strafe) * speed,
            );
            let dash_ok = m.spec.chassis.dash_allowed(&m.vessel_hp.keys().cloned().collect());
            if m.input.dash && dash_ok && now_ms >= m.next_dash_ms {
                let dir = if m.vel.len() > 1e-9 { m.vel.scale(1.0 / m.vel.len()) } else { Vec3::new(fx, 0.0, fz) };
                m.dash_vel = dir.scale(m.spec.chassis.dash_impulse());
                m.next_dash_ms = now_ms + DASH_COOLDOWN_MS;
            }
            // hyper-burst: double-tap edge (latched like jump), any chassis,
            // horizontal only, works airborne, drains the shared battery
            if (m.input.burst || m.burst_latch)
                && now_ms >= m.next_burst_ms
                && m.energy >= HYPER_BURST_COST
            {
                let dir = if m.vel.len() > 1e-9 {
                    m.vel.scale(1.0 / m.vel.len())
                } else {
                    Vec3::new(fx, 0.0, fz)
                };
                m.energy -= HYPER_BURST_COST;
                m.burst_vel = dir.scale(speed * HYPER_BURST_MULT);
                m.next_burst_ms = now_ms + HYPER_BURST_COOLDOWN_MS;
            }
            m.burst_latch = false; // one tick's consideration per double-tap
            // vertical: jump from the ground, jets anywhere (fuel = battery)
            let ground = Self::ground_y(&obstacles, &structures, m.pos.x, m.pos.z, m.pos.y);
            let grounded = m.pos.y <= ground + 1e-6;
            let can_jump = !matches!(m.spec.chassis, crate::parts::Chassis::Tracked);
            if (m.input.jump || m.jump_latch) && grounded && can_jump {
                m.vy = JUMP_IMPULSE;
            }
            m.jump_latch = false; // one tick's consideration per press
            // relighting demands recovery AND a released trigger — no
            // pulse-hovering by just holding space through burn-out
            if m.jet_locked && m.energy >= JET_RECOVER && !m.input.jet {
                m.jet_locked = false;
            }
            // no thrusters left on the frame, no flight — dismemberment
            // with mobility consequences (spec knows if a pack was built)
            let pack_ok = !m.spec.vessel_hp.contains_key("pack") || m.vessel_hp.contains_key("pack");
            if m.input.jet && pack_ok && !m.jet_locked && m.energy > 0.0 {
                m.vy = (m.vy + JET_ACCEL * dt).min(JET_MAX_RISE);
                // an intact fuel tank feeds the jets: cheaper thrust
                let drain = if m.vessel_hp.contains_key("fuel-tank") {
                    JET_DRAIN * FUEL_JET_FACTOR
                } else {
                    JET_DRAIN
                };
                m.energy = (m.energy - drain * dt).max(0.0);
                // burning to zero cuts the jets until the battery recovers —
                // otherwise the regen trickle would let you hover forever at 0
                if m.energy <= 0.0 {
                    m.jet_locked = true;
                }
            } else if !grounded {
                m.vy -= GRAVITY * dt;
            }
            m.pos.y = (m.pos.y + m.vy * dt).min(CEILING);

            let total = m.vel.add(m.dash_vel).add(m.burst_vel);
            let mut nx = m.pos.x + total.x * dt;
            let mut nz = m.pos.z + total.z * dt;
            nx = nx.clamp(-ARENA_HALF, ARENA_HALF);
            nz = nz.clamp(-ARENA_HALF, ARENA_HALF);
            // per-axis obstacle rejection — but only obstacles taller than
            // the mech's feet block it; airborne mechs clear low cover.
            // Destructible structures consult live voxels: a hole shot
            // through a wall is genuinely walkable.
            let blocks = |x: f64, z: f64, y: f64| {
                obstacles.iter().any(|o| {
                    o.contains_xz(x, z, MECH_RADIUS)
                        && o.max.y > y + 0.3   // tall enough to matter
                        && o.min.y < y + 3.5   // low enough to hit the hull
                }) || structures.iter().any(|s| s.blocks(x, z, y, MECH_RADIUS))
            };
            if blocks(nx, m.pos.z, m.pos.y) {
                nx = m.pos.x;
            }
            if blocks(nx, nz, m.pos.y) {
                nz = m.pos.z;
            }
            m.pos.x = nx;
            m.pos.z = nz;
            // land on whatever is now underneath
            let ground = Self::ground_y(&obstacles, &structures, m.pos.x, m.pos.z, m.pos.y.max(ground));
            if m.pos.y <= ground {
                let impact = -m.vy;
                m.pos.y = ground;
                m.vy = 0.0;
                if impact > STOMP_MIN_SPEED {
                    stomps.push((m.id.clone(), impact, m.pos));
                }
            }
            m.dash_vel = m.dash_vel.scale(DASH_DECAY);
            if m.dash_vel.len() < 0.1 {
                m.dash_vel = Vec3::default();
            }
            m.burst_vel = m.burst_vel.scale(HYPER_BURST_DECAY);
            if m.burst_vel.len() < 0.1 {
                m.burst_vel = Vec3::default();
            }
        }
        self.structures = structures;
        stomps
    }

    /// On-foot pilot kinematics: walk at PILOT_SPEED, jump, gravity. No
    /// jets, no dash, no burst, no fire — the eject seat carried nothing.
    fn step_pilots(&mut self, dt: f64, now_ms: u64) {
        let obstacles = &self.obstacles;
        let structures = &self.structures;
        for p in self.pilots.values_mut() {
            if p.input_at_ms != u64::MAX && now_ms > p.input_at_ms + INPUT_STALE_MS {
                p.input = InputState::default();
            }
            p.yaw += p.input.turn;
            let (fx, fz) = (p.yaw.sin(), p.yaw.cos());
            let (rx, rz) = (p.yaw.cos(), -p.yaw.sin());
            let vx = (fx * p.input.throttle + rx * p.input.strafe) * PILOT_SPEED;
            let vz = (fz * p.input.throttle + rz * p.input.strafe) * PILOT_SPEED;
            let ground = Self::ground_y(obstacles, structures, p.pos.x, p.pos.z, p.pos.y);
            let grounded = p.pos.y <= ground + 1e-6;
            if (p.input.jump || p.jump_latch) && grounded {
                p.vy = PILOT_JUMP_IMPULSE;
            }
            p.jump_latch = false;
            if !grounded {
                p.vy -= GRAVITY * dt;
            }
            p.pos.y = (p.pos.y + p.vy * dt).min(CEILING);
            let mut nx = (p.pos.x + vx * dt).clamp(-ARENA_HALF, ARENA_HALF);
            let mut nz = (p.pos.z + vz * dt).clamp(-ARENA_HALF, ARENA_HALF);
            // human-sized blocking window (a pilot is 1.2u tall, not 3.5)
            let blocks = |x: f64, z: f64, y: f64| {
                obstacles.iter().any(|o| {
                    o.contains_xz(x, z, 0.4) && o.max.y > y + 0.1 && o.min.y < y + 1.2
                }) || structures.iter().any(|s| s.blocks(x, z, y, 0.4))
            };
            if blocks(nx, p.pos.z, p.pos.y) {
                nx = p.pos.x;
            }
            if blocks(nx, nz, p.pos.y) {
                nz = p.pos.z;
            }
            p.pos.x = nx;
            p.pos.z = nz;
            let ground = Self::ground_y(obstacles, structures, p.pos.x, p.pos.z, p.pos.y.max(ground));
            if p.pos.y <= ground {
                p.pos.y = ground;
                p.vy = 0.0;
            }
        }
    }

    fn aim_dir(yaw: f64, pitch: f64) -> Vec3 {
        Vec3::new(yaw.sin() * pitch.cos(), pitch.sin(), yaw.cos() * pitch.cos())
    }

    /// Nearest solid surface along a ray: static obstacles and live voxels
    /// of destructible structures (each behind a cheap bounds reject).
    /// Returns the distance plus which voxel was struck, if any.
    fn solid_ray(&self, origin: Vec3, dir: Vec3, tmax: f64) -> Option<(f64, Option<(usize, [usize; 3])>)> {
        let mut best: Option<(f64, Option<(usize, [usize; 3])>)> = None;
        for o in &self.obstacles {
            if let Some(t) = o.ray_hit(origin, dir, tmax) {
                if best.is_none_or(|(bt, _)| t < bt) {
                    best = Some((t, None));
                }
            }
        }
        for (si, s) in self.structures.iter().enumerate() {
            if let Some((t, v)) = s.ray_hit(origin, dir, tmax) {
                if best.is_none_or(|(bt, _)| t < bt) {
                    best = Some((t, Some((si, v))));
                }
            }
        }
        best
    }

    /// Nearest vessel hit by a ray across all alive mechs except `exclude`,
    /// unless an obstacle is closer.
    fn raycast(&self, origin: Vec3, dir: Vec3, tmax: f64, exclude: &str) -> Option<(f64, String, String)> {
        let obstacle_t = self.solid_ray(origin, dir, tmax).map(|(t, _)| t).unwrap_or(f64::INFINITY);
        let mut best: Option<(f64, String, String)> = None;
        for m in self.mechs.values() {
            if m.id == exclude || !m.alive {
                continue;
            }
            for vessel in m.vessel_hp.keys() {
                if let Some(t) = m.vessel_aabb(vessel).ray_hit(origin, dir, tmax) {
                    if t < obstacle_t && best.as_ref().is_none_or(|(bt, _, _)| t < *bt) {
                        best = Some((t, m.id.clone(), vessel.clone()));
                    }
                }
            }
        }
        // on-foot pilots are a single tiny vessel named "pilot"
        for p in self.pilots.values() {
            if p.player_id == exclude {
                continue;
            }
            if let Some(t) = p.aabb().ray_hit(origin, dir, tmax) {
                if t < obstacle_t && best.as_ref().is_none_or(|(bt, _, _)| t < *bt) {
                    best = Some((t, p.player_id.clone(), "pilot".to_string()));
                }
            }
        }
        best
    }

    fn step_fire(
        &mut self,
        now_ms: u64,
        hits: &mut Vec<(String, String, String, i64)>,
        terrain_hits: &mut Vec<(String, usize, [usize; 3], i64)>,
    ) {
        let shooter_ids: Vec<String> = self.mechs.keys().cloned().collect();
        for id in shooter_ids {
            let (fire, eye, dir, weapons, alive) = {
                let m = &self.mechs[&id];
                // a blinded mech (sensor head shot off) fires with sway —
                // deterministic (no RNG in the sim), but ruinous at range
                let blinded =
                    m.spec.vessel_hp.contains_key("head") && !m.vessel_hp.contains_key("head");
                let (sy, sp) = if blinded {
                    let t = now_ms as f64;
                    (0.06 * (t / 90.0).sin(), 0.05 * (t / 70.0).cos())
                } else {
                    (0.0, 0.0)
                };
                (m.input.fire, m.eye(), Self::aim_dir(m.yaw + sy, m.pitch + sp), m.spec.weapons, m.alive && !m.pilot_out)
            };
            if !alive {
                continue;
            }
            for (slot, vessel) in ARM_SLOTS.iter().enumerate() {
                let Some(kind) = weapons[slot] else { continue };
                let stats = kind.stats();
                let arm_alive = self.mechs[&id].vessel_hp.contains_key(*vessel);
                if !arm_alive {
                    continue; // severed arm can't shoot (or charge)
                }
                let muzzle = self.mechs[&id].vessel_aabb(vessel).center().add(dir.scale(1.2));

                // ---- laser: hold to charge, release (or cap) to fire ----
                if kind == WeaponKind::Laser {
                    let (charging, charge) = {
                        let m = self.mechs.get_mut(&id).unwrap();
                        if fire[slot] && now_ms >= m.next_fire_ms[slot] && m.energy > 0.0 {
                            let dt_ms = crate::model::TICK_MS as f64;
                            let drain = LASER_DRAIN * dt_ms / 1000.0;
                            m.energy = (m.energy - drain).max(0.0);
                            m.charge_ms[slot] = (m.charge_ms[slot] + dt_ms).min(LASER_CHARGE_MAX_MS);
                            (true, m.charge_ms[slot])
                        } else {
                            (false, m.charge_ms[slot])
                        }
                    };
                    let release = !charging && charge > 0.0;
                    let capped = charging && charge >= LASER_CHARGE_MAX_MS;
                    if release || capped {
                        let m = self.mechs.get_mut(&id).unwrap();
                        m.charge_ms[slot] = 0.0;
                        m.next_fire_ms[slot] = now_ms + stats.refire_ms;
                        let damage = stats.damage + (charge / LASER_CHARGE_MAX_MS * 100.0) as i64;
                        let hit = self.raycast(eye, dir, 500.0, &id);
                        let solid = self.solid_ray(eye, dir, 500.0);
                        let solid_t = solid.map(|(t, _)| t).unwrap_or(f64::INFINITY);
                        let end_t = hit.as_ref().map(|(t, _, _)| *t).unwrap_or(solid_t.min(500.0));
                        self.tracers.push(TracerView {
                            from: muzzle,
                            to: eye.add(dir.scale(end_t)),
                            hit: hit.is_some(),
                            kind: "laser".to_string(),
                        });
                        if let Some((_, victim, vessel_hit)) = hit {
                            hits.push((id.clone(), victim, vessel_hit, damage));
                        } else if let Some((_, Some((si, v)))) = solid {
                            terrain_hits.push((id.clone(), si, v, damage));
                        }
                    }
                    continue;
                }

                let gated = !fire[slot] || now_ms < self.mechs[&id].next_fire_ms[slot];
                if gated {
                    continue;
                }

                // ---- energy weapons pay the battery, ballistic pay ammo ----
                match kind.class() {
                    WeaponClass::Energy => {
                        let need = match kind {
                            WeaponKind::Blade => BLADE_COST,
                            WeaponKind::Aegis => AEGIS_COST,
                            _ => 0.0,
                        };
                        let m = self.mechs.get_mut(&id).unwrap();
                        if m.energy < need {
                            continue; // battery too low
                        }
                        m.energy -= need;
                    }
                    WeaponClass::Ballistic => {
                        let shots: i64 = if kind == WeaponKind::Burst { 3 } else { 1 };
                        let m = self.mechs.get_mut(&id).unwrap();
                        let Some(ammo) = m.ammo[slot].as_mut() else { continue };
                        if *ammo < shots {
                            continue; // dry click
                        }
                        *ammo -= shots;
                    }
                }
                self.mechs.get_mut(&id).unwrap().next_fire_ms[slot] = now_ms + stats.refire_ms;

                match kind {
                    // ---- melee arc: hits every mech in range within the cone ----
                    WeaponKind::Blade => {
                        let (my_pos, yaw) = {
                            let m = &self.mechs[&id];
                            (m.pos, m.yaw)
                        };
                        let mut slashes: Vec<(String, String)> = Vec::new();
                        for other in self.mechs.values() {
                            if other.id == id || !other.alive {
                                continue;
                            }
                            let dx = other.pos.x - my_pos.x;
                            let dz = other.pos.z - my_pos.z;
                            let dist = (dx * dx + dz * dz).sqrt();
                            if dist > BLADE_RANGE || (other.pos.y - my_pos.y).abs() > 4.0 {
                                continue;
                            }
                            let bearing = dx.atan2(dz);
                            let off = (bearing - yaw).sin().atan2((bearing - yaw).cos()).abs();
                            if off > BLADE_ARC_DEG.to_radians() {
                                continue;
                            }
                            // strike the nearest vessel to the blade
                            if let Some(vessel_hit) = other
                                .vessel_hp
                                .keys()
                                .min_by(|a, b| {
                                    let da = other.vessel_aabb(a).center().dist(eye);
                                    let db = other.vessel_aabb(b).center().dist(eye);
                                    da.partial_cmp(&db).unwrap()
                                })
                                .cloned()
                            {
                                slashes.push((other.id.clone(), vessel_hit));
                            }
                        }
                        // a blade arc catches on-foot pilots too
                        for p in self.pilots.values() {
                            if p.player_id == id {
                                continue;
                            }
                            let dx = p.pos.x - my_pos.x;
                            let dz = p.pos.z - my_pos.z;
                            if (dx * dx + dz * dz).sqrt() > BLADE_RANGE || (p.pos.y - my_pos.y).abs() > 4.0 {
                                continue;
                            }
                            let bearing = dx.atan2(dz);
                            let off = (bearing - yaw).sin().atan2((bearing - yaw).cos()).abs();
                            if off <= BLADE_ARC_DEG.to_radians() {
                                slashes.push((p.player_id.clone(), "pilot".to_string()));
                            }
                        }
                        // the swing itself is always visible
                        self.tracers.push(TracerView {
                            from: muzzle,
                            to: eye.add(Self::aim_dir(yaw, 0.0).scale(BLADE_RANGE)),
                            hit: !slashes.is_empty(),
                            kind: "blade".to_string(),
                        });
                        for (victim, vessel_hit) in slashes {
                            hits.push((id.clone(), victim, vessel_hit, stats.damage));
                        }
                    }
                    // ---- personal bubble: no damage, just immunity ----
                    WeaponKind::Aegis => {
                        self.mechs.get_mut(&id).unwrap().shield_until_ms = now_ms + AEGIS_MS;
                    }
                    // ---- 3-slug burst with deterministic spread ----
                    WeaponKind::Burst => {
                        let p = stats.projectile.unwrap();
                        for i in 0..3 {
                            let spread = (i as f64 - 1.0) * 0.05;
                            let sdir = Self::aim_dir(
                                self.mechs[&id].yaw + spread,
                                self.mechs[&id].pitch,
                            );
                            self.projectiles.push(Projectile {
                                owner: id.clone(),
                                pos: eye.add(sdir.scale(1.5)),
                                vel: sdir.scale(p.speed),
                                damage: stats.damage,
                                splash_radius: p.splash_radius,
                                splash_damage: p.splash_damage,
                            });
                        }
                    }
                    _ => match stats.projectile {
                        None => {
                            let hit = self.raycast(eye, dir, 500.0, &id);
                            let solid = self.solid_ray(eye, dir, 500.0);
                            let solid_t = solid.map(|(t, _)| t).unwrap_or(f64::INFINITY);
                            let end_t =
                                hit.as_ref().map(|(t, _, _)| *t).unwrap_or(solid_t.min(500.0));
                            self.tracers.push(TracerView {
                                from: muzzle,
                                to: eye.add(dir.scale(end_t)),
                                hit: hit.is_some(),
                                kind: "shot".to_string(),
                            });
                            if let Some((_, victim, vessel_hit)) = hit {
                                hits.push((id.clone(), victim, vessel_hit, stats.damage));
                            } else if let Some((_, Some((si, v)))) = solid {
                                terrain_hits.push((id.clone(), si, v, stats.damage));
                            }
                        }
                        Some(p) => {
                            self.projectiles.push(Projectile {
                                owner: id.clone(),
                                pos: eye.add(dir.scale(1.5)),
                                vel: dir.scale(p.speed),
                                damage: stats.damage,
                                splash_radius: p.splash_radius,
                                splash_damage: p.splash_damage,
                            });
                        }
                    },
                }
            }
        }
    }

    fn step_projectiles(
        &mut self,
        dt: f64,
        hits: &mut Vec<(String, String, String, i64)>,
        terrain_hits: &mut Vec<(String, usize, [usize; 3], i64)>,
    ) {
        let mut kept = Vec::new();
        let projectiles = std::mem::take(&mut self.projectiles);
        for mut p in projectiles {
            let travel = p.vel.len() * dt;
            let dir = p.vel.scale(1.0 / p.vel.len());
            let mech_hit = self.raycast(p.pos, dir, travel, &p.owner);
            let solid = self.solid_ray(p.pos, dir, travel);
            let wall_or_ground = {
                let next = p.pos.add(dir.scale(travel));
                next.x.abs() > ARENA_HALF || next.z.abs() > ARENA_HALF || next.y < 0.0
            };
            match mech_hit {
                Some((t, victim, vessel)) => {
                    let at = p.pos.add(dir.scale(t));
                    hits.push((p.owner.clone(), victim.clone(), vessel.clone(), p.damage));
                    self.splash(&p, at, &victim, &vessel, hits);
                    self.splash_terrain(&p, at, None, terrain_hits);
                }
                None if solid.is_some() => {
                    let (t, voxel) = solid.unwrap();
                    let at = p.pos.add(dir.scale(t));
                    // direct hit on a destructible voxel takes full damage
                    if let Some((si, v)) = voxel {
                        terrain_hits.push((p.owner.clone(), si, v, p.damage));
                    }
                    self.splash(&p, at, "", "", hits);
                    self.splash_terrain(&p, at, voxel, terrain_hits);
                }
                None if wall_or_ground => {
                    let at = p.pos.add(dir.scale(travel));
                    self.splash(&p, at, "", "", hits);
                    self.splash_terrain(&p, at, None, terrain_hits);
                }
                None => {
                    p.pos = p.pos.add(dir.scale(travel));
                    kept.push(p);
                }
            }
        }
        self.projectiles = kept;
    }

    /// Splash damage to every vessel near the explosion, except the directly
    /// struck one (it already took full damage).
    fn splash(
        &self,
        p: &Projectile,
        at: Vec3,
        direct_victim: &str,
        direct_vessel: &str,
        hits: &mut Vec<(String, String, String, i64)>,
    ) {
        if p.splash_damage <= 0 || p.splash_radius <= 0.0 {
            return;
        }
        for m in self.mechs.values() {
            if !m.alive {
                continue;
            }
            for vessel in m.vessel_hp.keys() {
                if m.id == direct_victim && vessel == direct_vessel {
                    continue;
                }
                if m.vessel_aabb(vessel).center().dist(at) <= p.splash_radius {
                    hits.push((p.owner.clone(), m.id.clone(), vessel.clone(), p.splash_damage));
                }
            }
        }
        // any splash reaching an on-foot pilot is lethal
        for pilot in self.pilots.values() {
            if pilot.player_id == direct_victim && direct_vessel == "pilot" {
                continue;
            }
            if pilot.aabb().center().dist(at) <= p.splash_radius {
                hits.push((p.owner.clone(), pilot.player_id.clone(), "pilot".to_string(), p.splash_damage));
            }
        }
    }

    /// Splash damage to every live voxel near the explosion, except the
    /// directly struck one (it already took full damage). Structures are
    /// rejected wholesale when the blast cannot reach their bounds.
    fn splash_terrain(
        &self,
        p: &Projectile,
        at: Vec3,
        direct: Option<(usize, [usize; 3])>,
        terrain_hits: &mut Vec<(String, usize, [usize; 3], i64)>,
    ) {
        if p.splash_damage <= 0 || p.splash_radius <= 0.0 {
            return;
        }
        for (si, s) in self.structures.iter().enumerate() {
            // cheap reject: blast sphere vs structure bounds
            let clamp = |v: f64, lo: f64, hi: f64| v.max(lo).min(hi);
            let nearest = Vec3::new(
                clamp(at.x, s.bounds.min.x, s.bounds.max.x),
                clamp(at.y, s.bounds.min.y, s.bounds.max.y),
                clamp(at.z, s.bounds.min.z, s.bounds.max.z),
            );
            if nearest.dist(at) > p.splash_radius {
                continue;
            }
            for k in 0..s.dims[2] {
                for j in 0..s.dims[1] {
                    for i in 0..s.dims[0] {
                        if !s.live(i, j, k) || direct == Some((si, [i, j, k])) {
                            continue;
                        }
                        if s.voxel_aabb(i, j, k).center().dist(at) <= p.splash_radius {
                            terrain_hits.push((p.owner.clone(), si, [i, j, k], p.splash_damage));
                        }
                    }
                }
            }
        }
    }

    /// Decrement voxel HP; a voxel crossing zero is removed from the world
    /// (movement, ground and rays all consult live voxels only) and emits a
    /// TerrainDestroyed fact for the client-side paperfold relay.
    fn apply_terrain_damage(
        &mut self,
        terrain_hits: Vec<(String, usize, [usize; 3], i64)>,
        now_ms: u64,
        facts: &mut Vec<Fact>,
    ) {
        // structures that lost a voxel this pass -> the player whose shot
        // most recently triggered it (attribution for the collapse cascade)
        let mut touched: BTreeMap<usize, String> = BTreeMap::new();
        let mut salvage: Vec<(u64, Vec3)> = Vec::new(); // (cadence count, spot)
        for (shooter, si, [i, j, k], amount) in terrain_hits {
            let idx = self.structures[si].idx(i, j, k);
            let hp = &mut self.structures[si].hp[idx];
            if *hp <= 0 {
                continue; // already rubble (e.g. double splash this tick)
            }
            *hp -= amount;
            if *hp <= 0 {
                *hp = 0;
                let event_id = self.next_fact_id();
                facts.push(Fact::TerrainDestroyed {
                    event_id,
                    structure: self.structures[si].id.clone(),
                    voxel: VoxelStructure::voxel_id([i, j, k]),
                    by: shooter.clone(),
                    at_ms: now_ms,
                });
                Self::note_voxel_destroyed(&mut self.structures[si], [i, j, k], &mut salvage);
                touched.insert(si, shooter);
            }
        }

        // ---- support collapse: unsupported voxels fall (per touched structure)
        let mut crush: Vec<(String, String, String, i64)> = Vec::new();
        for (si, shooter) in touched {
            let mut fallen = self.structures[si].unsupported();
            // largest-first by height: if more than the cap would fall,
            // collapse the highest COLLAPSE_CAP (demo cap; see README)
            fallen.sort_by(|a, b| b[1].cmp(&a[1]).then(a[2].cmp(&b[2])).then(a[0].cmp(&b[0])));
            fallen.truncate(COLLAPSE_CAP);
            // falling-debris crush: 25 per voxel passing through a mech
            // below it, capped per mech per cascade, on its topmost vessel
            let mut crushed: BTreeMap<String, i64> = BTreeMap::new();
            for &v in &fallen {
                let [i, j, k] = v;
                let idx = self.structures[si].idx(i, j, k);
                self.structures[si].hp[idx] = 0;
                let event_id = self.next_fact_id();
                facts.push(Fact::TerrainDestroyed {
                    event_id,
                    structure: self.structures[si].id.clone(),
                    voxel: VoxelStructure::voxel_id(v),
                    by: shooter.clone(),
                    at_ms: now_ms,
                });
                Self::note_voxel_destroyed(&mut self.structures[si], v, &mut salvage);
                let vb = self.structures[si].voxel_aabb(i, j, k);
                let c = vb.center();
                for m in self.mechs.values() {
                    if !m.alive {
                        continue;
                    }
                    let under = (m.pos.x - c.x).abs() <= CRUSH_RADIUS
                        && (m.pos.z - c.z).abs() <= CRUSH_RADIUS
                        && m.pos.y < vb.min.y;
                    if under {
                        *crushed.entry(m.id.clone()).or_insert(0) += CRUSH_DMG_PER_VOXEL;
                    }
                }
            }
            for (victim, dmg) in crushed {
                let dmg = dmg.min(CRUSH_CAP_PER_CASCADE);
                // the debris lands on the victim's topmost vessel (stomp rule)
                let m = &self.mechs[&victim];
                if let Some(vessel) = m
                    .vessel_hp
                    .keys()
                    .max_by(|a, b| {
                        let ya = m.vessel_aabb(a).max.y;
                        let yb = m.vessel_aabb(b).max.y;
                        ya.partial_cmp(&yb).unwrap()
                    })
                    .cloned()
                {
                    crush.push((shooter.clone(), victim, vessel, dmg));
                }
            }
        }
        self.apply_damage(crush, now_ms, facts);

        // ---- rubble sheds salvage on a fixed, deterministic cadence
        for (count, spot) in salvage {
            let n = count / TERRAIN_SALVAGE_EVERY; // 1st, 2nd, ... drop
            let kind = match (n - 1) % 4 {
                0 | 2 => PartKind::Plate,
                1 => PartKind::AmmoCrate,
                _ => PartKind::Battery,
            };
            let idx = self.next_part_id as usize;
            self.drop_part(kind, spot, idx);
        }
    }

    /// Bump a structure's destroyed-voxel count; every TERRAIN_SALVAGE_EVERY-th
    /// loss queues a salvage drop at the voxel's ground position.
    fn note_voxel_destroyed(
        s: &mut VoxelStructure,
        v: [usize; 3],
        salvage: &mut Vec<(u64, Vec3)>,
    ) {
        s.destroyed += 1;
        if s.destroyed % TERRAIN_SALVAGE_EVERY == 0 {
            let c = s.voxel_aabb(v[0], v[1], v[2]).center();
            salvage.push((s.destroyed, Vec3::new(c.x, 0.0, c.z)));
        }
    }

    fn apply_damage(
        &mut self,
        hits: Vec<(String, String, String, i64)>,
        now_ms: u64,
        facts: &mut Vec<Fact>,
    ) {
        // A queue, not a plain loop: fuel-tank detonations enqueue bonus hits
        // that run through the exact same pipeline (deterministic, no RNG).
        let mut queue: std::collections::VecDeque<(String, String, String, i64)> = hits.into();
        while let Some((shooter, victim, vessel, amount)) = queue.pop_front() {
            // on-foot pilots: ANY damage kills instantly — a real Kill for
            // the shooter and a real death for the victim
            if vessel == "pilot" {
                if amount > 0 && self.pilots.remove(&victim).is_some() {
                    let event_id = self.next_fact_id();
                    facts.push(Fact::Kill { event_id, killer: shooter, victim, at_ms: now_ms });
                }
                continue;
            }
            let Some(m) = self.mechs.get_mut(&victim) else { continue };
            if !m.alive || m.shielded(now_ms) {
                // aegis full-invuln trumps everything; the overshield does
                // not tick down while the bubble is up
                continue;
            }
            if !m.vessel_hp.contains_key(&vessel) {
                continue;
            }
            // any damage reaching the mech restarts the overshield quiet window
            m.last_damaged_ms = now_ms;
            // overshield absorbs before hull; the leftover passes through
            let amount = if m.overshield > 0.0 {
                let pass = ((amount as f64) - m.overshield).ceil().max(0.0) as i64;
                m.overshield = (m.overshield - amount as f64).max(0.0);
                if pass == 0 {
                    continue; // fully absorbed: no hull damage, no fact
                }
                pass
            } else {
                amount
            };
            // a LEAKING tank hit again detonates: the tank dies outright and
            // the blast savages the mech's own core and pack
            let ignited = vessel == "fuel-tank"
                && m.vessel_hp.get("fuel-tank").is_some_and(|hp| *hp < FUEL_LEAK_HP);
            let hp = m.vessel_hp.get_mut(&vessel).unwrap();
            *hp -= amount;
            if ignited {
                *hp = 0;
                queue.push_back((shooter.clone(), victim.clone(), "core".into(), FUEL_IGNITE_CORE));
                queue.push_back((shooter.clone(), victim.clone(), "pack".into(), FUEL_IGNITE_PACK));
            }
            let destroyed = *hp <= 0;
            let event_id = self.next_fact_id();
            facts.push(Fact::Damage {
                event_id,
                shooter: shooter.clone(),
                victim: victim.clone(),
                vessel: vessel.clone(),
                amount,
                at_ms: now_ms,
            });
            if destroyed {
                let m = self.mechs.get_mut(&victim).unwrap();
                m.vessel_hp.remove(&vessel);
                if vessel == "shield-gen" {
                    m.overshield = 0.0; // generator down: the pool dies with it
                }
                let mut drop_idx = self.next_part_id as usize;
                if vessel == "core" {
                    let husk = self.mechs[&victim].pilot_out;
                    self.mechs.get_mut(&victim).unwrap().alive = false;
                    // the wreck sheds everything still attached
                    self.shed_vessel(&victim, "core", &mut drop_idx);
                    let remaining: Vec<String> =
                        self.mechs[&victim].vessel_hp.keys().cloned().collect();
                    for v in remaining {
                        self.shed_vessel(&victim, &v, &mut drop_idx);
                    }
                    if husk {
                        // killing an uncrewed husk is demolition, not a kill:
                        // shed everything, log the core loss, remove the hulk
                        let event_id = self.next_fact_id();
                        facts.push(Fact::PartDestroyed {
                            event_id,
                            victim: victim.clone(),
                            vessel: "core".to_string(),
                            by: shooter,
                            at_ms: now_ms,
                        });
                        self.mechs.remove(&victim);
                    } else {
                        let event_id = self.next_fact_id();
                        facts.push(Fact::Kill { event_id, killer: shooter, victim, at_ms: now_ms });
                    }
                } else {
                    self.shed_vessel(&victim, &vessel, &mut drop_idx);
                    let event_id = self.next_fact_id();
                    facts.push(Fact::PartDestroyed { event_id, victim, vessel, by: shooter, at_ms: now_ms });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::InputState;
    use crate::parts::tests::body;

    fn world() -> World {
        World::new(vec![]) // no obstacles for most tests
    }

    fn spawn(w: &mut World, id: &str, chassis: &str, weapons: &[&str], pos: (f64, f64)) {
        let b = body(chassis, weapons, &[]);
        let spec = crate::parts::derive_spec(&b).unwrap();
        w.spawn_mech(id, id, spec, pos.0, pos.1, 0.0);
    }

    fn input(throttle: f64, strafe: f64) -> InputState {
        InputState { throttle, strafe, ..Default::default() }
    }

    fn tick(w: &mut World, id: &str, inp: InputState) -> Vec<crate::model::Fact> {
        w.set_input(id, inp);
        let now = w.now_ms + 50;
        w.step(now)
    }

    #[test]
    fn throttle_moves_forward_at_top_speed() {
        let mut w = world();
        spawn(&mut w, "a", "biped", &[], (0.0, 0.0));
        tick(&mut w, "a", input(1.0, 0.0));
        let m = w.mech("a").unwrap();
        // yaw 0 faces +z, biped speed 14, dt 0.05 -> z advanced 0.7
        assert!((m.pos.z - 0.7).abs() < 1e-9, "z = {}", m.pos.z);
        assert_eq!(m.pos.x, 0.0);
    }

    #[test]
    fn turn_integrates_yaw_and_walls_clamp() {
        let mut w = world();
        spawn(&mut w, "a", "biped", &[], (0.0, 59.9));
        // driving forward into the +z wall clamps inside the arena
        for _ in 0..10 {
            tick(&mut w, "a", input(1.0, 0.0));
        }
        assert!(w.mech("a").unwrap().pos.z <= 60.0);
        // turn changes yaw
        let mut inp = input(0.0, 0.0);
        inp.turn = 0.1;
        tick(&mut w, "a", inp);
        assert!((w.mech("a").unwrap().yaw - 0.1).abs() < 1e-9);
    }

    #[test]
    fn dash_impulse_only_for_intact_biped_with_cooldown() {
        let mut w = world();
        spawn(&mut w, "a", "biped", &[], (0.0, 0.0));
        let mut inp = input(1.0, 0.0);
        inp.dash = true;
        tick(&mut w, "a", inp);
        let z1 = w.mech("a").unwrap().pos.z;
        assert!(z1 > 0.7, "dash should exceed plain top speed, z = {z1}");
        // immediately dashing again inside cooldown adds no new impulse:
        // dash velocity decays every tick from here on
        let before = w.mech("a").unwrap().dash_vel_magnitude();
        tick(&mut w, "a", inp);
        let after = w.mech("a").unwrap().dash_vel_magnitude();
        assert!(after < before, "dash decays during cooldown");
    }

    #[test]
    fn obstacles_block_movement() {
        let mut w = World::new(vec![Aabb {
            min: Vec3 { x: -2.0, y: 0.0, z: 2.0 },
            max: Vec3 { x: 2.0, y: 10.0, z: 4.0 },
        }]);
        spawn(&mut w, "a", "biped", &[], (0.0, 0.0));
        for _ in 0..20 {
            tick(&mut w, "a", input(1.0, 0.0));
        }
        // blocked before the obstacle face at z=2 (mech radius 1)
        assert!(w.mech("a").unwrap().pos.z < 2.0);
    }

    /// Shooter facing -z from in FRONT of b (bodies now always carry a pack,
    /// which juts toward -z and would eclipse the core when shot from behind).
    fn spawn_facing_neg_z(w: &mut World, id: &str, weapons: &[&str], z: f64) {
        let spec = crate::parts::derive_spec(&body("biped", weapons, &[])).unwrap();
        w.spawn_mech(id, id, spec, 0.0, z, std::f64::consts::PI);
    }

    #[test]
    fn hitscan_hits_core_and_applies_damage() {
        let mut w = world();
        spawn_facing_neg_z(&mut w, "a", &["cannon"], 40.0);
        spawn(&mut w, "b", "biped", &[], (0.0, 20.0)); // straight ahead of a, -z
        let hp_before = w.mech("b").unwrap().vessel_hp["core"];
        let mut inp = input(0.0, 0.0);
        inp.fire = [true, false];
        let facts = tick(&mut w, "a", inp);
        let hp_after = w.mech("b").unwrap().vessel_hp["core"];
        assert_eq!(hp_before - hp_after, 60);
        assert!(facts.iter().any(|f| matches!(f, crate::model::Fact::Damage { vessel, victim, amount: 60, .. } if vessel == "core" && victim == "b")));
    }

    #[test]
    fn aiming_down_hits_legs() {
        let mut w = world();
        spawn(&mut w, "a", "biped", &["cannon"], (0.6, 0.0));
        spawn(&mut w, "b", "biped", &[], (0.0, 20.0));
        // aim from a's eye (y=3) down toward b's leg-r center (x=0.6, y=1.5, z=20)
        let mut inp = input(0.0, 0.0);
        inp.pitch = (-(3.0 - 1.5) / 20.0f64).atan();
        inp.fire = [true, false];
        let facts = tick(&mut w, "a", inp);
        assert!(
            facts.iter().any(|f| matches!(f, crate::model::Fact::Damage { vessel, .. } if vessel.starts_with("leg"))),
            "expected a leg hit, got {facts:?}"
        );
    }

    #[test]
    fn refire_gate_blocks_rapid_cannon() {
        let mut w = world();
        spawn(&mut w, "a", "biped", &["cannon"], (0.0, 0.0));
        spawn(&mut w, "b", "tracked", &[], (0.0, 20.0));
        let mut inp = input(0.0, 0.0);
        inp.fire = [true, false];
        tick(&mut w, "a", inp); // fires
        let hp1 = w.mech("b").unwrap().vessel_hp["core"];
        tick(&mut w, "a", inp); // 50ms later: gated (refire 1200ms)
        let hp2 = w.mech("b").unwrap().vessel_hp["core"];
        assert_eq!(hp1, hp2);
    }

    #[test]
    fn part_destroyed_removes_vessel_and_slows_biped() {
        let mut w = world();
        spawn(&mut w, "a", "biped", &["cannon"], (0.6, 0.0));
        spawn(&mut w, "b", "biped", &[], (0.0, 20.0));
        // pound the right leg (150 HP / 60 dmg = 3 shots)
        let mut destroyed = false;
        for i in 0..12 {
            let mut inp = input(0.0, 0.0);
            inp.pitch = (-(3.0 - 1.5) / 20.0f64).atan();
            inp.fire = [true, false];
            w.set_input("a", inp);
            let facts = w.step(w.now_ms + 1300); // past refire every step
            if facts.iter().any(|f| matches!(f, crate::model::Fact::PartDestroyed { .. })) {
                destroyed = true;
                break;
            }
            assert!(i < 11, "never destroyed a leg");
        }
        assert!(destroyed);
        let b = w.mech("b").unwrap();
        assert_eq!(b.spec.chassis.leg_vessels().iter().filter(|v| b.vessel_hp.contains_key(**v)).count(), 1);
        assert_eq!(b.current_speed(), 7.0); // biped with 1 leg
    }

    #[test]
    fn core_destruction_kills() {
        let mut w = world();
        spawn(&mut w, "a", "biped", &["cannon"], (0.0, 0.0));
        spawn(&mut w, "b", "biped", &[], (0.0, 20.0));
        let mut killed = false;
        for _ in 0..10 {
            // core 300 / 60 = 5 shots
            let mut inp = input(0.0, 0.0);
            inp.fire = [true, false];
            w.set_input("a", inp);
            let facts = w.step(w.now_ms + 1300);
            if facts.iter().any(|f| matches!(f, crate::model::Fact::Kill { killer, victim, .. } if killer == "a" && victim == "b")) {
                killed = true;
                break;
            }
        }
        assert!(killed);
        assert!(!w.mech("b").unwrap().alive);
        // dead mechs are not hit targets and don't move
        let pos = w.mech("b").unwrap().pos;
        w.set_input("b", input(1.0, 0.0));
        w.step(w.now_ms + 50);
        assert_eq!(w.mech("b").unwrap().pos, pos);
        
    }

    #[test]
    fn hitscan_emits_a_tracer_ending_at_the_hit() {
        let mut w = world();
        spawn_facing_neg_z(&mut w, "a", &["cannon"], 40.0);
        spawn(&mut w, "b", "biped", &[], (0.0, 20.0));
        let mut inp = input(0.0, 0.0);
        inp.fire = [true, false];
        tick(&mut w, "a", inp);
        let tracers = w.take_tracers();
        assert_eq!(tracers.len(), 1);
        let t = &tracers[0];
        assert!(t.hit);
        // arm-l muzzle: arm center (1.5, 3, 40) nudged 1.2 along the -z aim dir
        assert!((t.from.x - 1.5).abs() < 1e-9 && (t.from.y - 3.0).abs() < 1e-9);
        assert!((t.from.z - 38.8).abs() < 1e-9, "from.z = {}", t.from.z);
        // b's core box starts at z = 21 from this side
        assert!((t.to.z - 21.0).abs() < 1e-9, "to.z = {}", t.to.z);
        // second read is empty (cleared)
        assert!(w.take_tracers().is_empty());
    }

    #[test]
    fn missed_shot_tracer_runs_to_max_range_and_misses() {
        let mut w = world();
        spawn(&mut w, "a", "biped", &["cannon"], (0.0, 0.0));
        let mut inp = input(0.0, 0.0);
        inp.fire = [true, false];
        tick(&mut w, "a", inp);
        let tracers = w.take_tracers();
        assert_eq!(tracers.len(), 1);
        assert!(!tracers[0].hit);
        assert_eq!(tracers[0].to.z, 500.0);
    }

    fn destroy_leg(w: &mut World, shooter: &str) {
        // pound b's right leg until a PartDestroyed lands
        for _ in 0..12 {
            let mut inp = input(0.0, 0.0);
            inp.pitch = (-(3.0 - 1.5) / 20.0f64).atan();
            inp.fire = [true, false];
            w.set_input(shooter, inp);
            let facts = w.step(w.now_ms + 1300);
            if facts.iter().any(|f| matches!(f, crate::model::Fact::PartDestroyed { .. })) {
                return;
            }
        }
        panic!("never destroyed the leg");
    }

    #[test]
    fn destroyed_armored_leg_drops_plates() {
        let mut w = world();
        spawn(&mut w, "a", "biped", &["cannon"], (0.6, 0.0));
        // b with 2 plates on leg-r
        let b = crate::parts::tests::body("biped", &[], &[("leg-r", 2), ("leg-l", 2)]);
        let spec = crate::parts::derive_spec(&b).unwrap();
        w.spawn_mech("b", "b", spec, 0.0, 20.0, 0.0);
        destroy_leg(&mut w, "a");
        let plates = w.dropped_parts().filter(|p| p.kind == PartKind::Plate).count();
        assert_eq!(plates, 2); // only the destroyed leg's plates
    }

    #[test]
    fn kill_sheds_the_whole_wreck() {
        let mut w = world();
        spawn(&mut w, "a", "biped", &["cannon"], (0.0, 0.0));
        spawn(&mut w, "b", "biped", &["mg", "rocket"], (0.0, 20.0));
        for _ in 0..10 {
            let mut inp = input(0.0, 0.0);
            inp.fire = [true, false];
            w.set_input("a", inp);
            let facts = w.step(w.now_ms + 1300);
            if facts.iter().any(|f| matches!(f, crate::model::Fact::Kill { .. })) {
                break;
            }
        }
        let weapons: Vec<_> = w.dropped_parts().filter(|p| matches!(p.kind, PartKind::Weapon(_))).collect();
        assert_eq!(weapons.len(), 2, "wreck should shed both weapons");
    }

    #[test]
    fn salvage_regrows_a_severed_arm_and_it_fires_again() {
        let mut w = world();
        spawn(&mut w, "a", "biped", &["cannon"], (0.0, 0.0));
        // drop a loaded cannon next to a by hand (10 shells left in it)
        w.drop_part_with_ammo(PartKind::Weapon(WeaponKind::Cannon), Some(10), Vec3::new(1.0, 0.0, 1.0), 0);
        let part_id = w.dropped_parts().next().unwrap().id;
        // arm-r is empty (never built): salvage onto it
        let fact = w.salvage("a", part_id, "arm-r").unwrap();
        assert!(matches!(fact, crate::model::Fact::Salvaged { ref vessel, .. } if vessel == "arm-r"));
        let m = w.mech("a").unwrap();
        assert_eq!(m.spec.weapons[1], Some(WeaponKind::Cannon));
        assert_eq!(m.ammo[1], Some(10), "looted gun keeps its previous ammo");
        assert!(m.vessel_hp.contains_key("arm-r"));
        assert_eq!(w.dropped_parts().count(), 0);
        // and it actually fires from slot 1
        spawn(&mut w, "b", "tracked", &[], (0.0, 20.0));
        let mut inp = input(0.0, 0.0);
        inp.fire = [false, true];
        w.set_input("a", inp);
        let facts = w.step(w.now_ms + 1300);
        assert!(facts.iter().any(|f| matches!(f, crate::model::Fact::Damage { .. })), "{facts:?}");
    }

    #[test]
    fn salvage_rejections() {
        let mut w = world();
        spawn(&mut w, "a", "biped", &["cannon"], (0.0, 0.0));
        w.drop_part(PartKind::Weapon(WeaponKind::Mg), Vec3::new(30.0, 0.0, 30.0), 0);
        w.drop_part(PartKind::Plate, Vec3::new(1.0, 0.0, 1.0), 1);
        let far = w.dropped_parts().next().unwrap().id;
        let plate = w.dropped_parts().nth(1).unwrap().id;
        assert!(w.salvage("a", far, "arm-r").unwrap_err().contains("range"));
        assert!(w.salvage("a", plate, "arm-x").unwrap_err().contains("no living vessel"));
        // occupied arm rejected for weapons
        w.drop_part(PartKind::Weapon(WeaponKind::Mg), Vec3::new(1.0, 0.0, 1.0), 2);
        let near_gun = w.dropped_parts().nth(2).unwrap().id;
        assert!(w.salvage("a", near_gun, "arm-l").unwrap_err().contains("already"));
        // plate onto core works and adds HP
        let hp_before = w.mech("a").unwrap().vessel_hp["core"];
        w.salvage("a", plate, "core").unwrap();
        assert_eq!(w.mech("a").unwrap().vessel_hp["core"], hp_before + 50);
    }

    #[test]
    fn depot_restore_regrows_arm_with_original_weapon_and_quarter_mag() {
        let mut w = world();
        // shooter lined up with b's LEFT arm (world x = +1.5 for b at x 0)
        spawn(&mut w, "a", "biped", &["cannon"], (1.5, 0.0));
        spawn(&mut w, "b", "biped", &["mg"], (1.5 - 1.5, 20.0));
        // pound the arm (100 HP / 60 dmg = 2 shots) until it comes off
        let mut severed = false;
        for _ in 0..6 {
            let mut inp = input(0.0, 0.0);
            inp.fire = [true, false];
            w.set_input("a", inp);
            let facts = w.step(w.now_ms + 1300);
            if facts.iter().any(|f| matches!(f, Fact::PartDestroyed { vessel, .. } if vessel == "arm-l")) {
                severed = true;
                break;
            }
        }
        assert!(severed, "never severed the arm");
        let b = w.mech("b").unwrap();
        assert!(!b.vessel_hp.contains_key("arm-l"));
        assert_eq!(b.spec.weapons[0], None, "shed took the gun");
        // depot regrowth: vessel back at spec base, original gun, 25% ammo
        assert!(w.restore_vessel("b", "arm-l"));
        let b = w.mech("b").unwrap();
        assert_eq!(b.vessel_hp["arm-l"], WEAPON_VESSEL_HP);
        assert_eq!(b.spec.weapons[0], Some(WeaponKind::Mg));
        assert_eq!(b.ammo[0], Some((300.0 * crate::model::REGROW_AMMO_FRAC) as i64));
        // and it fires again
        w.set_input("a", input(0.0, 0.0));
        let mut inp = input(0.0, 0.0);
        inp.fire = [true, false];
        w.set_input("b", inp);
        // b spawned yaw 0 facing +z away from a; the shot just needs ammo+arm
        let before = w.mech("b").unwrap().ammo[0].unwrap();
        w.step(w.now_ms + 1300);
        assert!(w.mech("b").unwrap().ammo[0].unwrap() < before, "regrown arm fires");
        // double-restore and unknown vessels are refused
        assert!(!w.restore_vessel("b", "arm-l"));
        assert!(!w.restore_vessel("b", "arm-x"));
    }

    #[test]
    fn depot_repair_caps_at_spec_base() {
        let mut w = world();
        spawn_facing_neg_z(&mut w, "a", &["cannon"], 40.0);
        spawn(&mut w, "b", "biped", &[], (0.0, 20.0));
        let mut inp = input(0.0, 0.0);
        inp.fire = [true, false];
        w.set_input("a", inp);
        w.step(w.now_ms + 1300); // one 60-damage core hit
        assert_eq!(w.mech("b").unwrap().vessel_hp["core"], 240);
        // over-repair clamps to the garage-spec base
        assert_eq!(w.repair_vessel("b", "core", 100), Some(60));
        assert_eq!(w.mech("b").unwrap().vessel_hp["core"], 300);
        assert_eq!(w.repair_vessel("b", "core", 60), Some(0), "already at cap");
        assert_eq!(w.repair_vessel("b", "arm-x", 10), None, "unknown vessels don't heal");
        assert_eq!(w.repair_vessel("nobody", "core", 10), None);
    }

    fn body_w(w0: &str) -> serde_json::Value {
        crate::parts::tests::body("biped", &[w0], &[])
    }

    fn spawn_w(w: &mut World, id: &str, w0: &str, pos: (f64, f64)) {
        let spec = crate::parts::derive_spec(&body_w(w0)).unwrap();
        w.spawn_mech(id, id, spec, pos.0, pos.1, 0.0);
    }

    #[test]
    fn jump_rises_and_gravity_lands() {
        let mut w = world();
        spawn(&mut w, "a", "biped", &[], (0.0, 0.0));
        let mut inp = input(0.0, 0.0);
        inp.jump = true;
        tick(&mut w, "a", inp);
        assert!(w.mech("a").unwrap().pos.y > 0.0);
        // release jump; fall back to the floor
        for _ in 0..40 {
            tick(&mut w, "a", input(0.0, 0.0));
        }
        assert_eq!(w.mech("a").unwrap().pos.y, 0.0);
    }

    #[test]
    fn jets_drain_the_shared_battery_and_lift() {
        let mut w = world();
        spawn(&mut w, "a", "biped", &[], (0.0, 0.0));
        let e0 = w.mech("a").unwrap().energy;
        let mut inp = input(0.0, 0.0);
        inp.jet = true;
        for _ in 0..20 {
            tick(&mut w, "a", inp);
        }
        let m = w.mech("a").unwrap();
        assert!(m.pos.y > 2.0, "jets should lift, y = {}", m.pos.y);
        assert!(m.energy < e0, "battery should drain");
        // grounded idle: battery regenerates
        let e1 = m.energy;
        for _ in 0..40 {
            tick(&mut w, "a", input(0.0, 0.0));
        }
        assert!(w.mech("a").unwrap().energy > e1);
    }

    #[test]
    fn airborne_mechs_clear_low_cover() {
        let mut w = World::new(vec![Aabb {
            min: Vec3 { x: -2.0, y: 0.0, z: 2.0 },
            max: Vec3 { x: 2.0, y: 2.0, z: 4.0 }, // low block
        }]);
        spawn(&mut w, "a", "biped", &[], (0.0, 0.0));
        let mut inp = input(1.0, 0.0);
        inp.jet = true;
        for _ in 0..30 {
            tick(&mut w, "a", inp);
        }
        assert!(w.mech("a").unwrap().pos.z > 4.0, "should fly over, z = {}", w.mech("a").unwrap().pos.z);
    }

    #[test]
    fn ammo_depletes_and_dry_guns_click() {
        let mut w = world();
        spawn_w(&mut w, "a", "cannon", (0.0, 0.0)); // firing into empty air
        // cannon: 30 rounds
        for _ in 0..40 {
            let mut inp = input(0.0, 0.0);
            inp.fire = [true, false];
            w.set_input("a", inp);
            w.step(w.now_ms + 1300);
        }
        assert_eq!(w.mech("a").unwrap().ammo[0], Some(0));
        // dry trigger pull: no tracer, ammo stays at zero
        let mut inp = input(0.0, 0.0);
        inp.fire = [true, false];
        w.set_input("a", inp);
        w.step(w.now_ms + 1300);
        assert!(w.take_tracers().is_empty(), "dry click must not fire");
        assert_eq!(w.mech("a").unwrap().ammo[0], Some(0));
    }

    #[test]
    fn burst_spawns_three_slugs_costing_three_ammo() {
        let mut w = world();
        spawn_w(&mut w, "a", "burst", (0.0, 0.0));
        let mut inp = input(0.0, 0.0);
        inp.fire = [true, false];
        tick(&mut w, "a", inp);
        assert_eq!(w.projectile_count(), 3);
        assert_eq!(w.mech("a").unwrap().ammo[0], Some(90 - 3));
    }

    #[test]
    fn blade_slashes_the_front_arc_only() {
        let mut w = world();
        spawn_w(&mut w, "a", "blade", (0.0, 0.0));
        spawn(&mut w, "b", "tracked", &[], (0.0, 3.0));  // in front (yaw 0 -> +z)
        spawn(&mut w, "c", "tracked", &[], (0.0, -3.0)); // behind
        let e0 = w.mech("a").unwrap().energy;
        let mut inp = input(0.0, 0.0);
        inp.fire = [true, false];
        let facts = tick(&mut w, "a", inp);
        assert!(
            facts.iter().any(|f| matches!(f, crate::model::Fact::Damage { victim, amount: 80, .. } if victim == "b")),
            "{facts:?}"
        );
        assert!(!facts.iter().any(|f| matches!(f, crate::model::Fact::Damage { victim, .. } if victim == "c")));
        assert!(w.mech("a").unwrap().energy < e0);
    }

    #[test]
    fn laser_charges_while_held_and_fires_on_release() {
        let mut w = world();
        spawn_w(&mut w, "a", "laser", (0.0, 0.0));
        spawn(&mut w, "b", "tracked", &[], (0.0, 20.0));
        // hold for 1s (20 ticks)
        let mut inp = input(0.0, 0.0);
        inp.fire = [true, false];
        for _ in 0..20 {
            w.set_input("a", inp);
            let f = w.step(w.now_ms + 50);
            assert!(f.is_empty(), "must not fire while charging");
        }
        assert!(w.mech("a").unwrap().charge_ms[0] >= 900.0);
        // release
        let facts = tick(&mut w, "a", input(0.0, 0.0));
        let dmg = facts.iter().find_map(|f| match f {
            crate::model::Fact::Damage { amount, .. } => Some(*amount),
            _ => None,
        });
        let dmg = dmg.expect("release fires");
        assert!(dmg > 70 && dmg <= 120, "charge-scaled damage, got {dmg}");
        assert_eq!(w.mech("a").unwrap().charge_ms[0], 0.0);
    }

    #[test]
    fn aegis_bubble_nullifies_damage() {
        let mut w = world();
        spawn_w(&mut w, "a", "cannon", (0.0, 0.0));
        spawn_w(&mut w, "b", "aegis", (0.0, 20.0));
        // b deploys the bubble
        let mut binp = input(0.0, 0.0);
        binp.fire = [true, false];
        w.set_input("b", binp);
        w.step(w.now_ms + 50);
        assert!(w.mech("b").unwrap().shielded(w.now_ms));
        // a shoots into the bubble: nothing lands
        let hp = w.mech("b").unwrap().vessel_hp["core"];
        let mut ainp = input(0.0, 0.0);
        ainp.fire = [true, false];
        w.set_input("a", ainp);
        let facts = w.step(w.now_ms + 50);
        assert_eq!(w.mech("b").unwrap().vessel_hp["core"], hp);
        assert!(!facts.iter().any(|f| matches!(f, crate::model::Fact::Damage { .. })));
    }

    #[test]
    fn wrecks_shed_supplies_and_crates_feed_guns() {
        let mut w = world();
        spawn_w(&mut w, "a", "cannon", (0.6, 0.0));
        spawn_w(&mut w, "b", "laser", (0.0, 20.0));
        // kill b
        for _ in 0..12 {
            let mut inp = input(0.0, 0.0);
            inp.fire = [true, false];
            w.set_input("a", inp);
            if w.step(w.now_ms + 1300).iter().any(|f| matches!(f, crate::model::Fact::Kill { .. })) {
                break;
            }
        }
        // b's wreck: laser (energy) -> weapon + battery pack
        assert!(w.dropped_parts().any(|p| p.kind == PartKind::Battery));
        // spend a's ammo, then feed it a crate
        w.drop_part(PartKind::AmmoCrate, Vec3::new(1.0, 0.0, 1.0), 9);
        let crate_id = w.dropped_parts().find(|p| p.kind == PartKind::AmmoCrate && p.pos.x.abs() < 5.0).unwrap().id;
        {
            let m = w.mechs.get_mut("a").unwrap();
            *m.ammo[0].as_mut().unwrap() = 1;
        }
        w.salvage("a", crate_id, "use").unwrap();
        assert_eq!(w.mech("a").unwrap().ammo[0], Some(1 + (30.0f64 * 0.4) as i64));
    }

    #[test]
    fn battery_pack_extends_max_energy() {
        let mut w = world();
        spawn_w(&mut w, "a", "cannon", (0.0, 0.0));
        w.drop_part(PartKind::Battery, Vec3::new(1.0, 0.0, 1.0), 0);
        let id = w.dropped_parts().next().unwrap().id;
        w.salvage("a", id, "core").unwrap();
        let m = w.mech("a").unwrap();
        assert_eq!(m.energy_max, 150.0);
        assert_eq!(m.energy, 150.0);
        // batteries are heavy: -0.5 top speed each, like a power module
        assert_eq!(m.current_speed(), 14.0 - 0.5);
    }

    #[test]
    fn destroyed_treads_crawl_instead_of_freezing() {
        let mut w = world();
        spawn(&mut w, "a", "tracked", &[], (0.0, 0.0));
        w.mechs.get_mut("a").unwrap().vessel_hp.remove("treads");
        assert_eq!(w.mech("a").unwrap().current_speed(), 1.0);
        tick(&mut w, "a", input(1.0, 0.0));
        let z = w.mech("a").unwrap().pos.z;
        assert!((z - 1.0 * 0.05).abs() < 1e-9, "treadless crawl, z = {z}");
    }

    #[test]
    fn quads_dash_with_a_softer_impulse() {
        let mut w = world();
        spawn(&mut w, "q", "quad", &[], (0.0, 0.0));
        let mut inp = input(1.0, 0.0);
        inp.dash = true;
        tick(&mut w, "q", inp);
        let m = w.mech("q").unwrap();
        assert!(m.pos.z > 10.0 * 0.05, "dash should exceed quad top speed, z = {}", m.pos.z);
        // impulse 22, one decay applied: 22 * 0.85
        assert!((m.dash_vel_magnitude() - 22.0 * 0.85).abs() < 1e-9);
        // quads missing a leg lose the dash
        w.mechs.get_mut("q").unwrap().vessel_hp.remove("leg-bl");
        w.mechs.get_mut("q").unwrap().dash_vel = Vec3::default();
        w.mechs.get_mut("q").unwrap().next_dash_ms = 0;
        tick(&mut w, "q", inp);
        assert_eq!(w.mech("q").unwrap().dash_vel_magnitude(), 0.0);
    }

    #[test]
    fn hyper_burst_impulse_energy_and_cooldown() {
        let mut w = world();
        spawn(&mut w, "a", "biped", &[], (0.0, 0.0));
        let e0 = w.mech("a").unwrap().energy;
        let mut inp = input(1.0, 0.0);
        inp.burst = true;
        tick(&mut w, "a", inp);
        let m = w.mech("a").unwrap();
        // impulse = 4.2x top speed (14), one decay of 0.8 already applied
        assert!((m.burst_vel_magnitude() - 14.0 * 4.2 * 0.8).abs() < 1e-9);
        // z advanced by (speed + burst) * dt = (14 + 58.8) * 0.05
        assert!((m.pos.z - (14.0 + 58.8) * 0.05).abs() < 1e-9, "z = {}", m.pos.z);
        // 25 energy paid (regen trickles a little back per tick)
        assert!(m.energy < e0 - 20.0, "energy = {}", m.energy);
        let e1 = m.energy;
        // inside the 900ms cooldown: no second impulse, no second drain
        let mut inp2 = input(1.0, 0.0);
        inp2.burst = true;
        tick(&mut w, "a", inp2);
        let m = w.mech("a").unwrap();
        assert!(m.burst_vel_magnitude() < 58.8 * 0.8, "burst decays during cooldown");
        assert!(m.energy > e1, "no new drain during cooldown");
        // past the cooldown it fires again
        w.set_input("a", inp2);
        let now = w.now_ms + 1000;
        w.step(now);
        assert!((w.mech("a").unwrap().burst_vel_magnitude() - 58.8 * 0.8).abs() < 1e-9);
    }

    #[test]
    fn hyper_burst_latch_survives_input_overwrite() {
        let mut w = world();
        spawn(&mut w, "a", "biped", &[], (0.0, 0.0));
        // 60Hz input stream: one packet carries the burst edge, the next
        // (before any sim tick) overwrites it with burst=false
        let mut edge = input(1.0, 0.0);
        edge.burst = true;
        w.set_input("a", edge);
        w.set_input("a", input(1.0, 0.0)); // overwrite, still pre-tick
        w.step(w.now_ms + 50);
        assert!(w.mech("a").unwrap().burst_vel_magnitude() > 0.0, "latched burst must fire");
        // consumed: the next tick does not re-fire it
        let mag = w.mech("a").unwrap().burst_vel_magnitude();
        w.set_input("a", input(1.0, 0.0));
        w.step(w.now_ms + 1000); // past cooldown, but no new edge
        assert!(w.mech("a").unwrap().burst_vel_magnitude() < mag);
    }

    #[test]
    fn hyper_burst_requires_energy() {
        let mut w = world();
        spawn(&mut w, "a", "biped", &[], (0.0, 0.0));
        w.mechs.get_mut("a").unwrap().energy = 10.0; // below the 25 cost
        let mut inp = input(1.0, 0.0);
        inp.burst = true;
        tick(&mut w, "a", inp);
        assert_eq!(w.mech("a").unwrap().burst_vel_magnitude(), 0.0);
    }

    #[test]
    fn hyper_burst_stops_at_walls() {
        let mut w = World::new(vec![Aabb {
            min: Vec3 { x: -2.0, y: 0.0, z: 2.0 },
            max: Vec3 { x: 2.0, y: 10.0, z: 4.0 },
        }]);
        spawn(&mut w, "a", "biped", &[], (0.0, 0.0));
        let mut inp = input(1.0, 0.0);
        inp.burst = true;
        for _ in 0..10 {
            tick(&mut w, "a", inp);
        }
        assert!(w.mech("a").unwrap().pos.z < 2.0, "burst must not tunnel walls");
    }

    #[test]
    fn burned_out_jets_cut_and_you_fall_even_holding_the_trigger() {
        let mut w = world();
        spawn(&mut w, "a", "biped", &[], (0.0, 0.0));
        let mut inp = input(0.0, 0.0);
        inp.jet = true;
        // hold the trigger well past burn-out (100 energy / 20 net drain = 5s)
        let mut max_y = 0.0f64;
        let mut burned_out = false;
        let mut fell_to_floor_after_burnout = false;
        for _ in 0..400 {
            tick(&mut w, "a", inp);
            let m = w.mech("a").unwrap();
            max_y = max_y.max(m.pos.y);
            if m.jet_locked {
                burned_out = true;
            }
            if burned_out && m.pos.y <= 0.0 {
                fell_to_floor_after_burnout = true;
                break;
            }
        }
        assert!(max_y > 5.0, "jets lifted first, max_y = {max_y}");
        assert!(burned_out, "battery must burn out under continuous thrust");
        assert!(fell_to_floor_after_burnout, "must fall while still holding jet");
    }

    #[test]
    fn jets_relight_after_recovery() {
        let mut w = world();
        spawn(&mut w, "a", "biped", &[], (0.0, 0.0));
        let mut jet = input(0.0, 0.0);
        jet.jet = true;
        for _ in 0..400 {
            tick(&mut w, "a", jet);
            if w.mech("a").unwrap().jet_locked {
                break; // burned out
            }
        }
        assert!(w.mech("a").unwrap().jet_locked);
        // idle until the battery recovers past the relight threshold
        for _ in 0..80 {
            tick(&mut w, "a", input(0.0, 0.0));
        }
        assert!(!w.mech("a").unwrap().jet_locked);
        tick(&mut w, "a", jet);
        assert!(w.mech("a").unwrap().pos.y > 0.0, "jets fire again after recovery");
    }

    #[test]
    fn hard_landing_stomps_the_mech_underneath() {
        let mut w = world();
        spawn(&mut w, "a", "biped", &[], (0.0, 0.0));
        spawn(&mut w, "b", "tracked", &[], (0.0, 0.0)); // same spot, underneath
        // ride the jets up, then cut them and drop
        let mut jet = input(0.0, 0.0);
        jet.jet = true;
        for _ in 0..40 {
            tick(&mut w, "a", jet);
        }
        assert!(w.mech("a").unwrap().pos.y > 8.0);
        let mut stomped = false;
        for _ in 0..60 {
            let facts = tick(&mut w, "a", input(0.0, 0.0));
            if facts.iter().any(|f| matches!(f, crate::model::Fact::Damage { shooter, victim, .. } if shooter == "a" && victim == "b")) {
                stomped = true;
                break;
            }
        }
        assert!(stomped, "falling onto b must damage it");
        assert_eq!(w.mech("a").unwrap().pos.y, 0.0);
    }

    #[test]
    fn soft_landings_do_not_stomp() {
        let mut w = world();
        spawn(&mut w, "a", "biped", &[], (0.0, 0.0));
        spawn(&mut w, "b", "tracked", &[], (0.0, 0.0));
        let mut jump = input(0.0, 0.0);
        jump.jump = true;
        let mut any_damage = false;
        tick(&mut w, "a", jump);
        for _ in 0..30 {
            let facts = tick(&mut w, "a", input(0.0, 0.0));
            any_damage |= facts.iter().any(|f| matches!(f, crate::model::Fact::Damage { .. }));
        }
        assert_eq!(w.mech("a").unwrap().pos.y, 0.0);
        assert!(!any_damage, "a plain jump landing must not stomp");
    }

    #[test]
    fn catwalks_allow_underpass_and_carry_rooftop_traffic() {
        // elevated deck: top at 21, underside at 20
        let deck = Aabb::centered(Vec3::new(0.0, 20.5, 10.0), Vec3::new(2.0, 0.5, 10.0));
        let mut w = World::new(vec![deck]);
        spawn(&mut w, "a", "biped", &[], (0.0, 0.0));
        // walk straight under it at street level
        for _ in 0..40 {
            tick(&mut w, "a", input(1.0, 0.0));
        }
        assert!(w.mech("a").unwrap().pos.z > 12.0, "must walk under the deck, z = {}", w.mech("a").unwrap().pos.z);
        // drop a mech onto the deck: it should land on top, not fall through
        let mut w2 = World::new(vec![deck]);
        spawn(&mut w2, "b", "biped", &[], (0.0, 10.0));
        let mut jet = input(0.0, 0.0);
        jet.jet = true;
        for _ in 0..60 {
            tick(&mut w2, "b", jet); // climb above deck height
        }
        assert!(w2.mech("b").unwrap().pos.y > 21.0);
        for _ in 0..80 {
            tick(&mut w2, "b", input(0.0, 0.0)); // cut jets, fall
        }
        assert_eq!(w2.mech("b").unwrap().pos.y, 21.0, "must land on the catwalk");
    }

    fn body_with_head_pack(weapons: &[&str]) -> serde_json::Value {
        let mut b = crate::parts::tests::body("biped", weapons, &[]);
        b["vessels"]["head"] = serde_json::json!({});
        b["vessels"]["pack"] = serde_json::json!({});
        b
    }

    #[test]
    fn destroying_the_pack_grounds_the_mech() {
        let mut w = world();
        let spec = crate::parts::derive_spec(&body_with_head_pack(&[])).unwrap();
        w.spawn_mech("a", "a", spec, 0.0, 0.0, 0.0);
        // jets work with the pack intact
        let mut jet = input(0.0, 0.0);
        jet.jet = true;
        tick(&mut w, "a", jet);
        assert!(w.mech("a").unwrap().pos.y > 0.0);
        // wait to land, blow the pack off, jets are dead metal
        for _ in 0..40 { tick(&mut w, "a", input(0.0, 0.0)); }
        w.mechs.get_mut("a").unwrap().vessel_hp.remove("pack");
        for _ in 0..10 { tick(&mut w, "a", jet); }
        assert_eq!(w.mech("a").unwrap().pos.y, 0.0, "no pack, no flight");
        // jumping still works: legs are legs
        let mut jump = input(0.0, 0.0);
        jump.jump = true;
        tick(&mut w, "a", jump);
        assert!(w.mech("a").unwrap().pos.y > 0.0);
    }

    #[test]
    fn headless_mechs_fire_with_sway() {
        let mut w = world();
        let spec = crate::parts::derive_spec(&body_with_head_pack(&["cannon"])).unwrap();
        w.spawn_mech("a", "a", spec, 0.0, 0.0, 0.0);
        w.mechs.get_mut("a").unwrap().vessel_hp.remove("head");
        let mut inp = input(0.0, 0.0);
        inp.fire = [true, false];
        w.set_input("a", inp);
        w.step(w.now_ms + 1300);
        let t = w.take_tracers();
        assert_eq!(t.len(), 1);
        // the shot no longer runs true down +z: sway bent it
        let dx = (t[0].to.x - t[0].from.x).abs();
        assert!(dx > 1.0, "expected sway, tracer dx = {dx}");
    }

    #[test]
    fn pack_wreckage_drops_a_battery() {
        let mut w = world();
        let spec = crate::parts::derive_spec(&body_with_head_pack(&[])).unwrap();
        w.spawn_mech("b", "b", spec, 0.0, 20.0, 0.0);
        spawn(&mut w, "a", "biped", &["cannon"], (0.0, 0.0));
        // aim at the pack? easier: destroy via test access + shed
        let mut idx = 0;
        w.mechs.get_mut("b").unwrap().vessel_hp.remove("pack");
        w.shed_vessel("b", "pack", &mut idx);
        assert!(w.dropped_parts().any(|p| p.kind == PartKind::Battery));
    }

    #[test]
    fn stale_inputs_expire() {
        let mut w = world();
        spawn(&mut w, "a", "biped", &["mg"], (0.0, 0.0));
        let mut inp = input(1.0, 0.0);
        inp.fire = [true, false];
        w.set_input("a", inp); // one packet, then silence
        w.step(w.now_ms + 50);
        let moved_z = w.mech("a").unwrap().pos.z;
        assert!(moved_z > 0.0);
        // 3s of silence: input expires, mech coasts to a stop and stops firing
        for _ in 0..60 {
            w.step(w.now_ms + 50);
        }
        let z1 = w.mech("a").unwrap().pos.z;
        w.step(w.now_ms + 50);
        assert_eq!(w.mech("a").unwrap().pos.z, z1, "stale throttle must expire");
        w.step(w.now_ms + 150);
        assert!(w.take_tracers().is_empty(), "stale fire must expire");
    }

    // ---- destructible terrain ----------------------------------------------

    /// One-column wall dead ahead of the origin: x in [-1,1], z in [2,4],
    /// two 2u voxel layers tall (y 0..4). Ids: vx-0-{j}-0.
    fn wall() -> VoxelStructure {
        VoxelStructure::from_city_tuple("wall-0".into(), (0.0, 2.0, 3.0, 1.0, 2.0, 1.0))
    }

    fn fire_once(w: &mut World, id: &str, pitch: f64) -> Vec<crate::model::Fact> {
        let mut inp = input(0.0, 0.0);
        inp.pitch = pitch;
        inp.fire = [true, false];
        w.set_input(id, inp);
        w.step(w.now_ms + 1300) // past refire every step
    }

    #[test]
    fn voxel_grid_derives_from_the_city_tuple() {
        let s = wall();
        assert_eq!(s.dims, [1, 2, 1]);
        let v = s.voxel_aabb(0, 1, 0);
        assert_eq!((v.min.y, v.max.y), (2.0, 4.0));
        assert_eq!(VoxelStructure::voxel_id([0, 1, 0]), "vx-0-1-0");
        // arena split: catwalks + lower buildings voxelize, towers stay static
        let (stat, structs) = split_city();
        assert_eq!(stat.len() + structs.len(), CITY.len());
        assert!(structs.iter().any(|s| s.id == "bldg-28"), "catwalks are destructible");
        // DESTRUCTIBLE_MAX_HY = 14: mid-tier buildings (up to 28u tall) voxelize too
        assert!(structs.len() >= 20 && structs.len() <= 26, "got {}", structs.len());
        assert!(structs.iter().any(|s| s.id == "bldg-1"), "hy=14 building voxelizes");
        // voxel budgets stay sane at 2u cells (largest is 5x14x5 = 350)
        for s in &structs {
            let n = s.dims[0] * s.dims[1] * s.dims[2];
            assert!(n <= 900, "{} has {n} voxels — needs coarser cells", s.id);
        }
    }

    #[test]
    fn shooting_a_voxel_emits_terrain_destroyed_and_opens_a_walkable_hole() {
        let mut w = World::with_structures(vec![], vec![wall()]);
        spawn(&mut w, "a", "biped", &["cannon"], (0.0, 0.0));
        // eye at y=3 firing flat: strikes the upper voxel (y 2..4); cannon 60 = one shot
        let facts = fire_once(&mut w, "a", 0.0);
        assert!(
            facts.iter().any(|f| matches!(f,
                crate::model::Fact::TerrainDestroyed { structure, voxel, by, .. }
                    if structure == "wall-0" && voxel == "vx-0-1-0" && by == "a")),
            "{facts:?}"
        );
        // still blocked: the lower voxel stands
        for _ in 0..20 {
            tick(&mut w, "a", input(1.0, 0.0));
        }
        assert!(w.mech("a").unwrap().pos.z < 2.0, "lower voxel must still block");
        // shoot out the lower voxel (aim down at its center from the eye)
        let m_z = w.mech("a").unwrap().pos.z;
        let pitch = (-(3.0 - 1.0) / (3.0 - m_z)).atan();
        let facts = fire_once(&mut w, "a", pitch);
        assert!(
            facts.iter().any(|f| matches!(f,
                crate::model::Fact::TerrainDestroyed { voxel, .. } if voxel == "vx-0-0-0")),
            "{facts:?}"
        );
        // the wall is gone: walk straight through the hole
        for _ in 0..30 {
            tick(&mut w, "a", input(1.0, 0.0));
        }
        assert!(w.mech("a").unwrap().pos.z > 4.0, "must walk through, z = {}", w.mech("a").unwrap().pos.z);
    }

    #[test]
    fn terrain_blocks_rays_until_destroyed() {
        let mut w = World::with_structures(vec![], vec![wall()]);
        spawn(&mut w, "a", "biped", &["cannon"], (0.0, 0.0));
        spawn(&mut w, "b", "biped", &[], (0.0, 20.0)); // behind the wall
        // first shot eats the wall voxel, not b
        let facts = fire_once(&mut w, "a", 0.0);
        assert!(!facts.iter().any(|f| matches!(f, crate::model::Fact::Damage { .. })));
        assert!(facts.iter().any(|f| matches!(f, crate::model::Fact::TerrainDestroyed { .. })));
        // with the voxel gone, the next shot reaches b's core
        let facts = fire_once(&mut w, "a", 0.0);
        assert!(
            facts.iter().any(|f| matches!(f, crate::model::Fact::Damage { victim, .. } if victim == "b")),
            "{facts:?}"
        );
    }

    #[test]
    fn rockets_blast_multiple_voxels() {
        // a fat destructible slab so the 6u splash covers several cells
        let slab = VoxelStructure::from_city_tuple("slab".into(), (0.0, 3.0, 22.0, 4.0, 3.0, 2.0));
        let mut w = World::with_structures(vec![], vec![slab]);
        spawn(&mut w, "a", "biped", &["rocket"], (0.0, 0.0));
        let mut destroyed = 0usize;
        for _ in 0..12 {
            let mut inp = input(0.0, 0.0);
            inp.fire = [true, false];
            w.set_input("a", inp);
            // fine-grained ticks so the rocket flies and detonates
            for _ in 0..30 {
                let f = w.step(w.now_ms + 50);
                destroyed += f.iter().filter(|f| matches!(f, crate::model::Fact::TerrainDestroyed { .. })).count();
            }
            if destroyed >= 2 {
                break;
            }
        }
        assert!(destroyed >= 2, "rockets should carve out multiple voxels, got {destroyed}");
    }

    #[test]
    fn indestructible_towers_shrug_off_fire() {
        // a static AABB wall: same geometry, zero facts, still blocks after shots
        let tower = Aabb::centered(Vec3::new(0.0, 2.0, 3.0), Vec3::new(1.0, 2.0, 1.0));
        let mut w = World::new(vec![tower]);
        spawn(&mut w, "a", "biped", &["cannon"], (0.0, 0.0));
        for _ in 0..3 {
            let facts = fire_once(&mut w, "a", 0.0);
            assert!(facts.is_empty(), "static terrain emits nothing: {facts:?}");
        }
        for _ in 0..20 {
            tick(&mut w, "a", input(1.0, 0.0));
        }
        assert!(w.mech("a").unwrap().pos.z < 2.0, "tower must still block");
    }

    #[test]
    fn ground_respects_removed_voxels_falling_through_a_destroyed_catwalk() {
        // catwalk deck: top at 21 (y 20..21), one voxel layer
        let deck = VoxelStructure::from_city_tuple("deck".into(), (0.0, 20.5, 0.0, 2.0, 0.5, 2.0));
        let mut w = World::with_structures(vec![], vec![deck]);
        spawn(&mut w, "a", "biped", &[], (0.0, 0.0));
        w.mechs.get_mut("a").unwrap().pos.y = 21.0;
        // standing on the deck: gravity holds them at 21
        for _ in 0..10 {
            tick(&mut w, "a", input(0.0, 0.0));
        }
        assert_eq!(w.mech("a").unwrap().pos.y, 21.0, "deck carries the mech");
        // blow out every deck voxel under them
        for i in 0..2 {
            for k in 0..2 {
                let idx = w.structures[0].idx(i, 0, k);
                w.structures[0].hp[idx] = 0;
            }
        }
        for _ in 0..60 {
            tick(&mut w, "a", input(0.0, 0.0));
        }
        assert_eq!(w.mech("a").unwrap().pos.y, 0.0, "must fall through the hole");
    }

    // ---- support collapse, crush, terrain salvage ----------------------------

    /// Ground-standing 1x4x1 column ahead of the origin: x,z single cell,
    /// four 2u layers (y 0..8). Ids vx-0-{0..3}-0.
    fn column() -> VoxelStructure {
        VoxelStructure::from_city_tuple("col".into(), (0.0, 4.0, 3.0, 1.0, 4.0, 1.0))
    }

    fn count_terrain(facts: &[crate::model::Fact]) -> usize {
        facts.iter().filter(|f| matches!(f, crate::model::Fact::TerrainDestroyed { .. })).count()
    }

    #[test]
    fn shooting_out_the_base_collapses_the_column_above() {
        let mut w = World::with_structures(vec![], vec![column()]);
        spawn(&mut w, "a", "biped", &["cannon"], (0.0, 0.0));
        // aim down at the base voxel center (y=1) from the eye (y=3)
        let pitch = (-(3.0 - 1.0) / 3.0f64).atan();
        let facts = fire_once(&mut w, "a", pitch);
        // base destroyed + 3 unsupported voxels above collapse, all credited to a
        assert_eq!(count_terrain(&facts), 4, "{facts:?}");
        assert!(facts.iter().all(|f| match f {
            crate::model::Fact::TerrainDestroyed { by, structure, .. } => by == "a" && structure == "col",
            _ => true,
        }));
        for j in 0..4 {
            assert!(!w.structures[0].live(0, j, 0), "vx-0-{j}-0 must be gone");
        }
        // nothing blocks any more: walk straight through
        for _ in 0..30 {
            tick(&mut w, "a", input(1.0, 0.0));
        }
        assert!(w.mech("a").unwrap().pos.z > 4.0, "z = {}", w.mech("a").unwrap().pos.z);
    }

    #[test]
    fn collapse_cascade_caps_at_forty_highest_first() {
        // 5x5x5 slab; keep exactly one ground voxel, then blow it out:
        // 100 elevated voxels lose support but only the highest 40 fall.
        let slab = VoxelStructure::from_city_tuple("slab".into(), (0.0, 5.0, 10.0, 5.0, 5.0, 5.0));
        let mut w = World::with_structures(vec![], vec![slab]);
        for k in 0..5 {
            for i in 0..5 {
                if (i, k) != (2, 2) {
                    let idx = w.structures[0].idx(i, 0, k);
                    w.structures[0].hp[idx] = 0; // silent pre-carving, no facts
                }
            }
        }
        spawn(&mut w, "a", "biped", &[], (0.0, 0.0));
        let mut facts = Vec::new();
        w.apply_terrain_damage(vec![("a".into(), 0, [2, 0, 2], 999)], 0, &mut facts);
        // 1 direct + 40 capped collapse
        assert_eq!(count_terrain(&facts), 1 + COLLAPSE_CAP, "{}", facts.len());
        // highest-first: both top layers (j=4, j=3: 50 voxels) supply the 40;
        // nothing at j <= 2 collapsed beyond the direct hit
        let live_j = |w: &World, j: usize| (0..5).flat_map(|k| (0..5).map(move |i| (i, k)))
            .filter(|&(i, k)| w.structures[0].live(i, j, k)).count();
        assert_eq!(live_j(&w, 4) + live_j(&w, 3), 50 - COLLAPSE_CAP);
        assert_eq!(live_j(&w, 2), 25, "j=2 layer untouched by the capped cascade");
    }

    #[test]
    fn falling_debris_crushes_the_mech_underneath_not_beside() {
        // 6-layer column: base shot out -> 5 voxels fall through the mech below
        let tall = VoxelStructure::from_city_tuple("tall".into(), (0.0, 6.0, 3.0, 1.0, 6.0, 1.0));
        let mut w = World::with_structures(vec![], vec![tall]);
        spawn(&mut w, "a", "biped", &["cannon"], (10.0, 0.0));
        spawn(&mut w, "b", "biped", &[], (0.0, 3.0)); // under the column
        spawn(&mut w, "c", "biped", &[], (5.0, 3.0)); // beside it
        let head_before: i64 = w.mech("b").unwrap().vessel_hp.values().sum();
        let mut facts = Vec::new();
        w.apply_terrain_damage(vec![("a".into(), 0, [0, 0, 0], 999)], 0, &mut facts);
        assert_eq!(count_terrain(&facts), 6);
        // 5 falling voxels x 25 = 125, capped at 100, attributed to a
        let crush: i64 = facts.iter().filter_map(|f| match f {
            crate::model::Fact::Damage { shooter, victim, amount, .. }
                if shooter == "a" && victim == "b" => Some(*amount),
            _ => None,
        }).sum();
        assert_eq!(crush, CRUSH_CAP_PER_CASCADE);
        // post-merge bodies carry a head: the debris lands on it (topmost),
        // destroys it (80 HP < the 100 cap), and the overkill vanishes with
        // the vessel — so assert the decapitation, not an exact HP delta
        let _ = head_before;
        assert!(!w.mech("b").unwrap().vessel_hp.contains_key("head"));
        assert!(facts.iter().any(|f| matches!(f, crate::model::Fact::PartDestroyed { victim, vessel, .. } if victim == "b" && vessel == "head")));
        assert!(
            !facts.iter().any(|f| matches!(f, crate::model::Fact::Damage { victim, .. } if victim == "c")),
            "mech beside the fall must be untouched: {facts:?}"
        );
    }

    #[test]
    fn terrain_sheds_salvage_every_sixth_voxel_in_a_fixed_cycle() {
        // 5x2x5 slab; peel voxels off the TOP layer one at a time so no
        // collapse interferes with the cadence count
        let slab = VoxelStructure::from_city_tuple("slab".into(), (0.0, 2.0, 10.0, 5.0, 2.0, 5.0));
        let mut w = World::with_structures(vec![], vec![slab]);
        spawn(&mut w, "a", "biped", &[], (0.0, 0.0));
        let mut destroyed = 0;
        'outer: for k in 0..5 {
            for i in 0..5 {
                let mut facts = Vec::new();
                w.apply_terrain_damage(vec![("a".into(), 0, [i, 1, k], 999)], 0, &mut facts);
                destroyed += 1;
                if destroyed == 12 {
                    break 'outer;
                }
            }
        }
        let kinds: Vec<PartKind> = w.dropped_parts().map(|p| p.kind).collect();
        assert_eq!(kinds, vec![PartKind::Plate, PartKind::AmmoCrate], "6th -> plate, 12th -> ammo");
        // deterministic cycle continues: 18th -> plate, 24th -> battery
        for n in 12..24 {
            let (i, k) = ((n - 10) % 5, (n - 10) / 5 + 2);
            let mut facts = Vec::new();
            w.apply_terrain_damage(vec![("a".into(), 0, [i, 1, k], 999)], 0, &mut facts);
        }
        let kinds: Vec<PartKind> = w.dropped_parts().map(|p| p.kind).collect();
        assert_eq!(kinds, vec![PartKind::Plate, PartKind::AmmoCrate, PartKind::Plate, PartKind::Battery]);
    }

    #[test]
    fn elevated_catwalk_decks_never_collapse() {
        // one-layer deck at y 20..21: blow out a middle voxel; neighbors stand
        let deck = VoxelStructure::from_city_tuple("deck".into(), (0.0, 20.5, 0.0, 2.0, 0.5, 2.0));
        let mut w = World::with_structures(vec![], vec![deck]);
        spawn(&mut w, "a", "biped", &[], (30.0, 30.0));
        let mut facts = Vec::new();
        w.apply_terrain_damage(vec![("a".into(), 0, [0, 0, 0], 999)], 0, &mut facts);
        assert_eq!(count_terrain(&facts), 1, "no cascade on an elevated deck: {facts:?}");
        assert!(w.structures[0].live(1, 0, 0) && w.structures[0].live(0, 0, 1) && w.structures[0].live(1, 0, 1));
    }

    // ---- pilot ejection -------------------------------------------------------

    #[test]
    fn eject_turns_the_mech_into_a_husk() {
        let mut w = world();
        spawn(&mut w, "a", "biped", &["cannon"], (0.0, 0.0));
        w.eject("a").unwrap();
        let m = w.mech("a").unwrap();
        assert!(m.pilot_out && m.alive);
        assert!(w.pilot("a").is_some(), "pilot must be on foot");
        // double-eject rejected; dead mechs too
        assert!(w.eject("a").unwrap_err().contains("already"));
        // husk ignores input even with no pilot to swallow it:
        // full throttle moves nothing (and fires nothing)
        w.remove_pilot("a");
        let pos = w.mech("a").unwrap().pos;
        let mut inp = input(1.0, 0.0);
        inp.fire = [true, false];
        tick(&mut w, "a", inp);
        assert_eq!(w.mech("a").unwrap().pos, pos);
        assert!(w.take_tracers().is_empty(), "husk must not fire");
    }

    #[test]
    fn husk_is_still_shootable_and_sheds_without_a_kill() {
        let mut w = world();
        spawn_facing_neg_z(&mut w, "a", &["cannon"], 40.0);
        spawn(&mut w, "b", "biped", &["mg"], (0.0, 20.0));
        w.eject("b").unwrap();
        w.remove_pilot("b"); // pilot walks away; the husk stays a target
        // hitscan still lands on the husk's core
        let mut inp = input(0.0, 0.0);
        inp.fire = [true, false];
        let facts = tick(&mut w, "a", inp);
        assert!(
            facts.iter().any(|f| matches!(f, crate::model::Fact::Damage { victim, vessel, .. } if victim == "b" && vessel == "core")),
            "{facts:?}"
        );
        // demolish the core outright: sheds + PartDestroyed(core), NO Kill
        let mut facts = Vec::new();
        w.apply_damage(vec![("a".into(), "b".into(), "core".into(), 999)], w.now_ms, &mut facts);
        assert!(
            facts.iter().any(|f| matches!(f, crate::model::Fact::PartDestroyed { victim, vessel, by, .. } if victim == "b" && vessel == "core" && by == "a")),
            "{facts:?}"
        );
        assert!(
            !facts.iter().any(|f| matches!(f, crate::model::Fact::Kill { .. })),
            "husk demolition must NOT count as killing the pilot: {facts:?}"
        );
        assert!(w.mech("b").is_none(), "demolished husk is removed");
        assert!(w.dropped_parts().any(|p| matches!(p.kind, PartKind::Weapon(_))), "husk sheds its salvage");
    }

    #[test]
    fn pilot_walks_and_jumps_but_slowly() {
        let mut w = world();
        spawn(&mut w, "a", "biped", &[], (0.0, 0.0));
        w.eject("a").unwrap();
        let z0 = w.pilot("a").unwrap().pos.z;
        tick(&mut w, "a", input(1.0, 0.0)); // input routes to the pilot now
        let p = w.pilot("a").unwrap();
        assert!((p.pos.z - z0 - 9.0 * 0.05).abs() < 1e-9, "pilot speed 9, got dz = {}", p.pos.z - z0);
        // jump: impulse 8 from the ground
        let mut jump = input(0.0, 0.0);
        jump.jump = true;
        tick(&mut w, "a", jump);
        assert!(w.pilot("a").unwrap().pos.y > 0.0, "pilot must jump");
        // gravity brings them back down
        for _ in 0..40 {
            tick(&mut w, "a", input(0.0, 0.0));
        }
        assert_eq!(w.pilot("a").unwrap().pos.y, 0.0);
        // jets do nothing on foot
        let mut jet = input(0.0, 0.0);
        jet.jet = true;
        tick(&mut w, "a", jet);
        assert_eq!(w.pilot("a").unwrap().pos.y, 0.0, "no jets on foot");
    }

    #[test]
    fn any_damage_kills_the_pilot_with_shooter_credit() {
        let mut w = world();
        spawn(&mut w, "a", "biped", &[], (0.0, 0.0));
        w.eject("a").unwrap();
        let mut facts = Vec::new();
        w.apply_damage(vec![("b".into(), "a".into(), "pilot".into(), 1)], w.now_ms, &mut facts);
        assert!(
            facts.iter().any(|f| matches!(f, crate::model::Fact::Kill { killer, victim, .. } if killer == "b" && victim == "a")),
            "one point of damage must kill the pilot: {facts:?}"
        );
        assert!(w.pilot("a").is_none(), "dead pilots leave the field");
    }

    #[test]
    fn hitscan_finds_the_tiny_pilot_hitbox() {
        let mut w = world();
        spawn_facing_neg_z(&mut w, "a", &["cannon"], 10.0);
        spawn(&mut w, "b", "biped", &[], (0.0, 2.0));
        w.eject("b").unwrap();
        w.remove_mech("b"); // clear the husk so only the pilot can be hit
        // pilot popped 2u behind the mech (yaw 0 -> -z): at z = 0, x = 0
        let p = w.pilot("b").unwrap().pos;
        // aim from a's eye (0, 3, 10) down at the pilot's center (y 0.6)
        let dz = p.z - 10.0;
        let mut inp = input(0.0, 0.0);
        inp.pitch = ((0.6 - 3.0) / dz.abs()).atan();
        inp.fire = [true, false];
        let facts = tick(&mut w, "a", inp);
        assert!(
            facts.iter().any(|f| matches!(f, crate::model::Fact::Kill { killer, victim, .. } if killer == "a" && victim == "b")),
            "hitscan must kill the on-foot pilot: {facts:?}"
        );
    }

    #[test]
    fn a_mech_walking_over_a_pilot_crushes_it() {
        let mut w = world();
        spawn(&mut w, "a", "biped", &[], (0.0, 0.0));
        w.eject("a").unwrap();
        // the pilot pops 2u behind — outside the 1.5u crush ring of its own
        // husk (which could not crush anyway); a live enemy strolls over it
        let at = w.pilot("a").unwrap().pos;
        spawn(&mut w, "b", "biped", &[], (at.x + 0.5, at.z));
        let facts = w.step(w.now_ms + 50);
        assert!(
            facts.iter().any(|f| matches!(f, crate::model::Fact::Kill { killer, victim, .. } if killer == "b" && victim == "a")),
            "walkover must crush the pilot: {facts:?}"
        );
        assert!(w.pilot("a").is_none());
    }

    #[test]
    fn husks_do_not_crush_their_own_pilot() {
        let mut w = world();
        spawn(&mut w, "a", "biped", &[], (0.0, 0.0));
        w.eject("a").unwrap();
        // walk the pilot right up against the husk: still alive
        for _ in 0..10 {
            tick(&mut w, "a", input(1.0, 0.0));
        }
        assert!(w.pilot("a").is_some(), "an uncrewed husk crushes nobody");
    }

    #[test]
    fn pad_docking_flags_the_pilot_once() {
        let mut w = world();
        spawn(&mut w, "a", "biped", &[], (-48.0, -48.0));
        w.eject("a").unwrap();
        let pads = [(-48.0, -48.0), (48.0, 48.0)];
        let newly = w.dock_pilots(&pads, 4.0);
        assert_eq!(newly, vec![("a".to_string(), 0)]);
        assert!(w.pilot("a").unwrap().docked);
        assert!(w.dock_pilots(&pads, 4.0).is_empty(), "docking reported once");
    }

    #[test]
    fn rocket_travels_and_splashes() {
        let mut w = world();
        spawn(&mut w, "a", "biped", &["rocket"], (0.0, 0.0));
        spawn(&mut w, "b", "tracked", &[], (0.0, 20.0));
        let mut inp = input(0.0, 0.0);
        inp.fire = [true, false];
        let facts = tick(&mut w, "a", inp);
        // rocket at 30 u/s hasn't arrived after one tick
        assert!(facts.iter().all(|f| !matches!(f, crate::model::Fact::Damage { .. })));
        assert_eq!(w.projectile_count(), 1);
        // run ticks until impact
        let mut hit_facts = vec![];
        for _ in 0..40 {
            w.set_input("a", input(0.0, 0.0));
            let f = w.step(w.now_ms + 50);
            if !f.is_empty() {
                hit_facts = f;
                break;
            }
        }
        // direct hit on one vessel (50) + splash (25) to other vessels in radius
        assert!(hit_facts.iter().any(|f| matches!(f, crate::model::Fact::Damage { amount: 50, .. })), "{hit_facts:?}");
        assert!(hit_facts.iter().any(|f| matches!(f, crate::model::Fact::Damage { amount: 25, .. })), "{hit_facts:?}");
        assert_eq!(w.projectile_count(), 0);
    }

    // ---- body-depth subsystems: shield generator + fuel tank -----------------

    fn body_with_subsystems(weapons: &[&str], shield: bool, fuel: bool) -> serde_json::Value {
        let mut b = body_with_head_pack(weapons);
        if shield {
            b["vessels"]["shield-gen"] = serde_json::json!({});
        }
        if fuel {
            b["vessels"]["fuel-tank"] = serde_json::json!({});
        }
        b
    }

    fn spawn_sub(w: &mut World, id: &str, shield: bool, fuel: bool, pos: (f64, f64)) {
        let spec = crate::parts::derive_spec(&body_with_subsystems(&[], shield, fuel)).unwrap();
        w.spawn_mech(id, id, spec, pos.0, pos.1, 0.0);
    }

    fn hit(w: &mut World, victim: &str, vessel: &str, amount: i64) -> Vec<crate::model::Fact> {
        let mut facts = Vec::new();
        let now = w.now_ms;
        w.apply_damage(vec![("x".into(), victim.into(), vessel.into(), amount)], now, &mut facts);
        facts
    }

    #[test]
    fn overshield_absorbs_fully_then_leftover_passes_through() {
        let mut w = world();
        spawn_sub(&mut w, "b", true, false, (0.0, 0.0));
        assert_eq!(w.mech("b").unwrap().overshield, 100.0);
        let core0 = w.mech("b").unwrap().vessel_hp["core"];
        // 60 into a 100 pool: fully absorbed — no fact, no hull damage
        let facts = hit(&mut w, "b", "core", 60);
        assert!(facts.is_empty(), "{facts:?}");
        let m = w.mech("b").unwrap();
        assert_eq!(m.vessel_hp["core"], core0);
        assert_eq!(m.overshield, 40.0);
        // 60 into a 40 pool: 20 passes through to the hull
        let facts = hit(&mut w, "b", "core", 60);
        assert!(
            facts.iter().any(|f| matches!(f, crate::model::Fact::Damage { amount: 20, vessel, .. } if vessel == "core")),
            "{facts:?}"
        );
        let m = w.mech("b").unwrap();
        assert_eq!(m.overshield, 0.0);
        assert_eq!(m.vessel_hp["core"], core0 - 20);
    }

    #[test]
    fn overshield_regenerates_only_after_a_quiet_window() {
        let mut w = world();
        spawn_sub(&mut w, "b", true, false, (0.0, 0.0));
        w.step(1000);
        hit(&mut w, "b", "core", 60); // pool 100 -> 40, quiet window restarts at 1000
        // 3s later: still inside the 4s window, no regen
        for t in [1050u64, 2000, 3000, 4000, 4950] {
            w.step(t);
        }
        assert_eq!(w.mech("b").unwrap().overshield, 40.0, "no regen inside the window");
        // past the window: 20/s
        w.step(6000); // gate at 5000; this tick spans 4950..6000
        let os = w.mech("b").unwrap().overshield;
        assert!(os > 40.0 && os <= 100.0, "regen after quiet, got {os}");
        // eventually refills to exactly the cap
        for t in 0..20u64 {
            w.step(6000 + (t + 1) * 1000);
        }
        assert_eq!(w.mech("b").unwrap().overshield, 100.0);
    }

    #[test]
    fn destroying_the_generator_removes_the_pool_for_good() {
        let mut w = world();
        spawn_sub(&mut w, "b", true, false, (0.0, 0.0));
        // burn the pool down first (the gen is protected by its own shield)
        hit(&mut w, "b", "core", 60);
        hit(&mut w, "b", "core", 60);
        assert_eq!(w.mech("b").unwrap().overshield, 0.0);
        // now kill the generator vessel itself (80 HP)
        let facts = hit(&mut w, "b", "shield-gen", 80);
        assert!(
            facts.iter().any(|f| matches!(f, crate::model::Fact::PartDestroyed { vessel, .. } if vessel == "shield-gen")),
            "{facts:?}"
        );
        let m = w.mech("b").unwrap();
        assert!(!m.vessel_hp.contains_key("shield-gen"));
        assert_eq!(m.overshield_max(), 0.0);
        // a long quiet spell must NOT resurrect the pool
        for t in 1..30u64 {
            w.step(t * 1000);
        }
        assert_eq!(w.mech("b").unwrap().overshield, 0.0);
        // and the wreckage shed a battery
        assert!(w.dropped_parts().any(|p| p.kind == PartKind::Battery));
    }

    #[test]
    fn aegis_trumps_and_the_overshield_does_not_tick() {
        let mut w = world();
        spawn_sub(&mut w, "b", true, false, (0.0, 0.0));
        w.mechs.get_mut("b").unwrap().shield_until_ms = 10_000;
        let facts = hit(&mut w, "b", "core", 60);
        assert!(facts.is_empty());
        assert_eq!(w.mech("b").unwrap().overshield, 100.0, "aegis absorbs nothing from the pool");
    }

    #[test]
    fn fuel_tank_makes_jets_cheaper() {
        let drained = |fuel: bool| -> f64 {
            let mut w = world();
            spawn_sub(&mut w, "a", false, fuel, (0.0, 0.0));
            let e0 = w.mech("a").unwrap().energy;
            let mut jet = input(0.0, 0.0);
            jet.jet = true;
            for _ in 0..20 {
                tick(&mut w, "a", jet);
            }
            e0 - w.mech("a").unwrap().energy
        };
        let with_tank = drained(true);
        let without = drained(false);
        assert!(with_tank < without, "tank must cut jet drain: {with_tank} vs {without}");
        // net drain ratio: (32*0.6-12)/(32-12) = 7.2/20
        assert!((with_tank / without - 7.2 / 20.0).abs() < 0.05, "{with_tank} / {without}");
    }

    #[test]
    fn holed_tank_leaks_the_battery() {
        let mut w = world();
        spawn_sub(&mut w, "a", false, true, (0.0, 0.0));
        spawn_sub(&mut w, "c", false, true, (10.0, 0.0)); // control: intact tank
        w.mechs.get_mut("a").unwrap().vessel_hp.insert("fuel-tank".into(), 50); // holed
        for m in ["a", "c"] {
            w.mechs.get_mut(m).unwrap().energy = 50.0;
        }
        for t in 1..=20u64 {
            w.step(t * 50); // 1 second total
        }
        let ea = w.mech("a").unwrap().energy;
        let ec = w.mech("c").unwrap().energy;
        // both regen 12/s; the leaker also loses 4/s
        assert!((ec - ea - 4.0).abs() < 0.2, "leak must cost ~4/s: a={ea} c={ec}");
    }

    #[test]
    fn damaging_a_leaking_tank_detonates_it_deterministically() {
        let mut w = world();
        spawn_sub(&mut w, "b", false, true, (0.0, 0.0));
        // first hit: 70 into 120 leaves 50 (< 60: leaking, but no detonation)
        let facts = hit(&mut w, "b", "fuel-tank", 70);
        assert!(!facts.iter().any(|f| matches!(f, crate::model::Fact::PartDestroyed { .. })), "{facts:?}");
        assert_eq!(w.mech("b").unwrap().vessel_hp["fuel-tank"], 50);
        let core0 = w.mech("b").unwrap().vessel_hp["core"];
        let pack0 = w.mech("b").unwrap().vessel_hp["pack"];
        // second hit while leaking: detonation
        let facts = hit(&mut w, "b", "fuel-tank", 10);
        assert!(
            facts.iter().any(|f| matches!(f, crate::model::Fact::PartDestroyed { vessel, .. } if vessel == "fuel-tank")),
            "{facts:?}"
        );
        assert!(
            facts.iter().any(|f| matches!(f, crate::model::Fact::Damage { vessel, amount: 60, shooter, .. } if vessel == "core" && shooter == "x")),
            "core takes 60 bonus: {facts:?}"
        );
        assert!(
            facts.iter().any(|f| matches!(f, crate::model::Fact::Damage { vessel, amount: 30, .. } if vessel == "pack")),
            "pack takes 30 bonus: {facts:?}"
        );
        let m = w.mech("b").unwrap();
        assert!(!m.vessel_hp.contains_key("fuel-tank"));
        assert_eq!(m.vessel_hp["core"], core0 - 60);
        assert_eq!(m.vessel_hp["pack"], pack0 - 30);
        // the tank vaporized: no salvage from it (pack still standing sheds nothing)
        assert_eq!(w.dropped_parts().count(), 0);
        // determinism: an identical world produces the identical outcome
        let mut w2 = world();
        spawn_sub(&mut w2, "b", false, true, (0.0, 0.0));
        hit(&mut w2, "b", "fuel-tank", 70);
        hit(&mut w2, "b", "fuel-tank", 10);
        let m2 = w2.mech("b").unwrap();
        assert_eq!(m2.vessel_hp["core"], m.vessel_hp["core"]);
        assert_eq!(m2.vessel_hp["pack"], m.vessel_hp["pack"]);
    }
}
