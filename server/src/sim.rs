//! The 20 Hz world: kinematics, per-vessel hitboxes, hitscan and rockets,
//! part HP. Pure state machine — no I/O, no fold. Emits `Fact`s; structural
//! consequences (paperfold patches, papermold flips) happen client-side.

use std::collections::BTreeMap;

use crate::model::{ARENA_HALF, ARMOR_MAX_PER_VESSEL, ARMOR_PLATE_HP, DASH_COOLDOWN_MS, DASH_IMPULSE, Fact, InputState, PART_TTL_MS, SALVAGE_RANGE, TracerView, Vec3, WEAPON_VESSEL_HP};
use crate::parts::{ARM_SLOTS, WeaponKind};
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
    input: InputState,
    dash_vel: Vec3,
    next_dash_ms: u64,
    next_fire_ms: [u64; 2],
}

impl Mech {
    fn alive_vessels(&self) -> std::collections::BTreeSet<String> {
        self.vessel_hp.keys().cloned().collect()
    }

    pub fn current_speed(&self) -> f64 {
        self.spec.chassis.speed(&self.alive_vessels())
    }

    pub fn dash_vel_magnitude(&self) -> f64 {
        self.dash_vel.len()
    }

    fn core_height(&self) -> f64 {
        match self.spec.chassis {
            crate::parts::Chassis::Biped => 3.0,
            crate::parts::Chassis::Quad => 2.5,
            crate::parts::Chassis::Tracked => 2.0,
        }
    }

    pub fn eye(&self) -> Vec3 {
        Vec3::new(self.pos.x, self.core_height(), self.pos.z)
    }

    /// World-space AABB for a vessel (axis-aligned; yaw is cosmetic — PS1 rules).
    fn vessel_aabb(&self, vessel: &str) -> Aabb {
        let h = self.core_height();
        let p = self.pos;
        let at = |dx: f64, y: f64, dz: f64, hx: f64, hy: f64, hz: f64| {
            Aabb::centered(Vec3::new(p.x + dx, y, p.z + dz), Vec3::new(hx, hy, hz))
        };
        match vessel {
            "core" => at(0.0, h, 0.0, 1.0, 1.0, 1.0),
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
}

impl PartKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            PartKind::Weapon(WeaponKind::Mg) => "mg",
            PartKind::Weapon(WeaponKind::Cannon) => "cannon",
            PartKind::Weapon(WeaponKind::Rocket) => "rocket",
            PartKind::Plate => "plate",
        }
    }
}

/// One salvageable part lying in the arena.
#[derive(Debug, Clone)]
pub struct DroppedPart {
    pub id: u64,
    pub kind: PartKind,
    pub pos: Vec3,
    expires_ms: u64,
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
    projectiles: Vec<Projectile>,
    obstacles: Vec<Aabb>,
    tracers: Vec<TracerView>,
    dropped: Vec<DroppedPart>,
    next_part_id: u64,
    pub now_ms: u64,
    next_event_id: u64,
}

/// The fixed arena obstacle set: a few boxes and a central block.
pub fn arena_obstacles() -> Vec<Aabb> {
    let block = |x: f64, z: f64, hx: f64, hy: f64, hz: f64| {
        Aabb::centered(Vec3::new(x, hy, z), Vec3::new(hx, hy, hz))
    };
    vec![
        block(0.0, 0.0, 6.0, 4.0, 6.0),
        block(30.0, 30.0, 4.0, 3.0, 4.0),
        block(-30.0, 30.0, 4.0, 3.0, 4.0),
        block(30.0, -30.0, 4.0, 3.0, 4.0),
        block(-30.0, -30.0, 4.0, 3.0, 4.0),
        block(0.0, 45.0, 10.0, 2.5, 3.0),
        block(0.0, -45.0, 10.0, 2.5, 3.0),
        block(45.0, 0.0, 3.0, 2.5, 10.0),
        block(-45.0, 0.0, 3.0, 2.5, 10.0),
    ]
}

impl World {
    pub fn new(obstacles: Vec<Aabb>) -> World {
        World { mechs: BTreeMap::new(), projectiles: Vec::new(), obstacles, tracers: Vec::new(), dropped: Vec::new(), next_part_id: 0, now_ms: 0, next_event_id: 0 }
    }

    pub fn obstacles(&self) -> &[Aabb] {
        &self.obstacles
    }

    pub fn mech(&self, id: &str) -> Option<&Mech> {
        self.mechs.get(id)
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

    fn drop_part(&mut self, kind: PartKind, around: Vec3, idx: usize) {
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
            expires_ms: self.now_ms + PART_TTL_MS,
        });
        self.next_part_id += 1;
    }

    /// Everything a destroyed vessel sheds: its weapon (arms) and its plates.
    fn shed_vessel(&mut self, victim: &str, vessel: &str, base_idx: &mut usize) {
        let Some(m) = self.mechs.get_mut(victim) else { return };
        let pos = m.pos;
        let mut drops: Vec<PartKind> = Vec::new();
        if let Some(slot) = ARM_SLOTS.iter().position(|a| *a == vessel) {
            if let Some(kind) = m.spec.weapons[slot].take() {
                drops.push(PartKind::Weapon(kind));
            }
        }
        if let Some(plates) = m.armor.remove(vessel) {
            for _ in 0..plates {
                drops.push(PartKind::Plate);
            }
        }
        for kind in drops {
            self.drop_part(kind, pos, *base_idx);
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

    pub fn spawn_mech(&mut self, id: &str, name: &str, spec: MechSpec, x: f64, z: f64, yaw: f64) {
        let vessel_hp = spec.vessel_hp.clone();
        let armor = spec.armor.clone();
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
                input: InputState::default(),
                dash_vel: Vec3::default(),
                next_dash_ms: 0,
                next_fire_ms: [0, 0],
            },
        );
    }

    pub fn remove_mech(&mut self, id: &str) {
        self.mechs.remove(id);
    }

    pub fn set_input(&mut self, id: &str, input: InputState) {
        if let Some(m) = self.mechs.get_mut(id) {
            m.input = InputState {
                throttle: input.throttle.clamp(-1.0, 1.0),
                strafe: input.strafe.clamp(-1.0, 1.0),
                turn: input.turn.clamp(-0.5, 0.5),
                pitch: input.pitch.clamp(-1.4, 1.4),
                dash: input.dash,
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

        self.step_movement(dt, now_ms);
        // (shooter, victim, vessel, amount) damage applications this tick
        let mut hits: Vec<(String, String, String, i64)> = Vec::new();
        self.step_fire(now_ms, &mut hits);
        self.step_projectiles(dt, &mut hits);
        self.apply_damage(hits, now_ms, &mut facts);
        facts
    }

    fn step_movement(&mut self, dt: f64, now_ms: u64) {
        let obstacles = self.obstacles.clone();
        for m in self.mechs.values_mut() {
            if !m.alive {
                continue;
            }
            m.yaw += m.input.turn;
            m.pitch = m.input.pitch;
            let speed = m.spec.chassis.speed(&m.vessel_hp.keys().cloned().collect());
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
                m.dash_vel = dir.scale(DASH_IMPULSE);
                m.next_dash_ms = now_ms + DASH_COOLDOWN_MS;
            }
            let total = m.vel.add(m.dash_vel);
            let mut nx = m.pos.x + total.x * dt;
            let mut nz = m.pos.z + total.z * dt;
            nx = nx.clamp(-ARENA_HALF, ARENA_HALF);
            nz = nz.clamp(-ARENA_HALF, ARENA_HALF);
            // per-axis obstacle rejection (mech is a point with radius pad)
            if obstacles.iter().any(|o| o.contains_xz(nx, m.pos.z, MECH_RADIUS)) {
                nx = m.pos.x;
            }
            if obstacles.iter().any(|o| o.contains_xz(nx, nz, MECH_RADIUS)) {
                nz = m.pos.z;
            }
            m.pos.x = nx;
            m.pos.z = nz;
            m.dash_vel = m.dash_vel.scale(DASH_DECAY);
            if m.dash_vel.len() < 0.1 {
                m.dash_vel = Vec3::default();
            }
        }
    }

    fn aim_dir(yaw: f64, pitch: f64) -> Vec3 {
        Vec3::new(yaw.sin() * pitch.cos(), pitch.sin(), yaw.cos() * pitch.cos())
    }

    /// Nearest vessel hit by a ray across all alive mechs except `exclude`,
    /// unless an obstacle is closer.
    fn raycast(&self, origin: Vec3, dir: Vec3, tmax: f64, exclude: &str) -> Option<(f64, String, String)> {
        let obstacle_t = self
            .obstacles
            .iter()
            .filter_map(|o| o.ray_hit(origin, dir, tmax))
            .fold(f64::INFINITY, f64::min);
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
        best
    }

    fn step_fire(&mut self, now_ms: u64, hits: &mut Vec<(String, String, String, i64)>) {
        let shooter_ids: Vec<String> = self.mechs.keys().cloned().collect();
        for id in shooter_ids {
            let (fire, eye, dir, weapons, alive) = {
                let m = &self.mechs[&id];
                (m.input.fire, m.eye(), Self::aim_dir(m.yaw, m.pitch), m.spec.weapons, m.alive)
            };
            if !alive {
                continue;
            }
            for (slot, vessel) in ARM_SLOTS.iter().enumerate() {
                let Some(kind) = weapons[slot] else { continue };
                let stats = kind.stats();
                let can_fire = {
                    let m = &self.mechs[&id];
                    fire[slot]
                        && m.vessel_hp.contains_key(*vessel) // severed arm can't shoot
                        && now_ms >= m.next_fire_ms[slot]
                };
                if !can_fire {
                    continue;
                }
                self.mechs.get_mut(&id).unwrap().next_fire_ms[slot] = now_ms + stats.refire_ms;
                // gameplay ray casts from the eye; the tracer draws from the
                // weapon arm's muzzle so shots visibly come from the gun
                let muzzle = self.mechs[&id].vessel_aabb(vessel).center().add(dir.scale(1.2));
                match stats.projectile {
                    None => {
                        let hit = self.raycast(eye, dir, 500.0, &id);
                        let obstacle_t = self
                            .obstacles
                            .iter()
                            .filter_map(|o| o.ray_hit(eye, dir, 500.0))
                            .fold(f64::INFINITY, f64::min);
                        let end_t = hit.as_ref().map(|(t, _, _)| *t).unwrap_or(obstacle_t.min(500.0));
                        self.tracers.push(TracerView {
                            from: muzzle,
                            to: eye.add(dir.scale(end_t)),
                            hit: hit.is_some(),
                        });
                        if let Some((_, victim, vessel_hit)) = hit {
                            hits.push((id.clone(), victim, vessel_hit, stats.damage));
                        }
                    }
                    Some(p) => {
                        // rockets fly true to the crosshair: spawn on the eye
                        // ray (nudged forward), not at the arm offset
                        self.projectiles.push(Projectile {
                            owner: id.clone(),
                            pos: eye.add(dir.scale(1.5)),
                            vel: dir.scale(p.speed),
                            damage: stats.damage,
                            splash_radius: p.splash_radius,
                            splash_damage: p.splash_damage,
                        });
                    }
                }
            }
        }
    }

    fn step_projectiles(&mut self, dt: f64, hits: &mut Vec<(String, String, String, i64)>) {
        let mut kept = Vec::new();
        let projectiles = std::mem::take(&mut self.projectiles);
        for mut p in projectiles {
            let travel = p.vel.len() * dt;
            let dir = p.vel.scale(1.0 / p.vel.len());
            let mech_hit = self.raycast(p.pos, dir, travel, &p.owner);
            let obstacle_t = self
                .obstacles
                .iter()
                .filter_map(|o| o.ray_hit(p.pos, dir, travel))
                .fold(f64::INFINITY, f64::min);
            let wall_or_ground = {
                let next = p.pos.add(dir.scale(travel));
                next.x.abs() > ARENA_HALF || next.z.abs() > ARENA_HALF || next.y < 0.0
            };
            match mech_hit {
                Some((t, victim, vessel)) => {
                    let at = p.pos.add(dir.scale(t));
                    hits.push((p.owner.clone(), victim.clone(), vessel.clone(), p.damage));
                    self.splash(&p, at, &victim, &vessel, hits);
                }
                None if obstacle_t.is_finite() => {
                    let at = p.pos.add(dir.scale(obstacle_t));
                    self.splash(&p, at, "", "", hits);
                }
                None if wall_or_ground => {
                    let at = p.pos.add(dir.scale(travel));
                    self.splash(&p, at, "", "", hits);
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
    }

    fn apply_damage(
        &mut self,
        hits: Vec<(String, String, String, i64)>,
        now_ms: u64,
        facts: &mut Vec<Fact>,
    ) {
        for (shooter, victim, vessel, amount) in hits {
            let Some(m) = self.mechs.get_mut(&victim) else { continue };
            if !m.alive {
                continue;
            }
            let Some(hp) = m.vessel_hp.get_mut(&vessel) else { continue };
            *hp -= amount;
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
                let mut drop_idx = self.next_part_id as usize;
                if vessel == "core" {
                    self.mechs.get_mut(&victim).unwrap().alive = false;
                    // the wreck sheds everything still attached
                    self.shed_vessel(&victim, "core", &mut drop_idx);
                    let remaining: Vec<String> =
                        self.mechs[&victim].vessel_hp.keys().cloned().collect();
                    for v in remaining {
                        self.shed_vessel(&victim, &v, &mut drop_idx);
                    }
                    let event_id = self.next_fact_id();
                    facts.push(Fact::Kill { event_id, killer: shooter, victim, at_ms: now_ms });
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
        // yaw 0 faces +z, biped speed 10, dt 0.05 -> z advanced 0.5
        assert!((m.pos.z - 0.5).abs() < 1e-9, "z = {}", m.pos.z);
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
        assert!(z1 > 0.5, "dash should exceed plain top speed, z = {z1}");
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

    #[test]
    fn hitscan_hits_core_and_applies_damage() {
        let mut w = world();
        spawn(&mut w, "a", "biped", &["cannon"], (0.0, 0.0));
        spawn(&mut w, "b", "biped", &[], (0.0, 20.0)); // straight ahead, +z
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
        assert_eq!(b.current_speed(), 5.0); // biped with 1 leg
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
        spawn(&mut w, "a", "biped", &["cannon"], (0.0, 0.0));
        spawn(&mut w, "b", "biped", &[], (0.0, 20.0));
        let mut inp = input(0.0, 0.0);
        inp.fire = [true, false];
        tick(&mut w, "a", inp);
        let tracers = w.take_tracers();
        assert_eq!(tracers.len(), 1);
        let t = &tracers[0];
        assert!(t.hit);
        // arm-l muzzle: arm center (1.5, 3, 0) nudged 1.2 along the aim dir
        assert_eq!((t.from.x, t.from.y, t.from.z), (1.5, 3.0, 1.2));
        // b's core box starts at z = 19
        assert!((t.to.z - 19.0).abs() < 1e-9, "to.z = {}", t.to.z);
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
        // drop a cannon next to a by hand
        w.drop_part(PartKind::Weapon(WeaponKind::Cannon), Vec3::new(1.0, 0.0, 1.0), 0);
        let part_id = w.dropped_parts().next().unwrap().id;
        // arm-r is empty (never built): salvage onto it
        let fact = w.salvage("a", part_id, "arm-r").unwrap();
        assert!(matches!(fact, crate::model::Fact::Salvaged { ref vessel, .. } if vessel == "arm-r"));
        let m = w.mech("a").unwrap();
        assert_eq!(m.spec.weapons[1], Some(WeaponKind::Cannon));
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
}
