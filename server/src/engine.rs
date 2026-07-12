//! Orchestration + the fold pipeline. Every combat fact flows into one fold
//! `Stream`; scoreboard, damage-dealt, part-loss and kill-feed views are
//! incrementally materialized — never recomputed. No I/O here; main.rs wires.
//!
//! The pipeline uses fn pointers (not closures) so its type is nameable and
//! `Engine` can own the `Stream` in an ordinary struct field.

use std::collections::BTreeMap;
use std::path::Path;

use fold::pipeline::{Aggregate, KeyBy, terminal};
use fold::stream::Stream;

use crate::model::*;
use crate::parts::derive_spec;
use crate::sensor::Sensor;
use crate::sim::{World, arena_obstacles};

// ---- fold pipeline ---------------------------------------------------------

fn key_killer(f: &Fact) -> String {
    match f {
        Fact::Kill { killer, .. } => killer.clone(),
        _ => String::new(),
    }
}
fn key_victim_kill(f: &Fact) -> String {
    match f {
        Fact::Kill { victim, .. } => victim.clone(),
        _ => String::new(),
    }
}
fn key_shooter_damage(f: &Fact) -> String {
    match f {
        Fact::Damage { shooter, .. } => shooter.clone(),
        _ => String::new(),
    }
}
fn key_victim_part(f: &Fact) -> String {
    match f {
        Fact::PartDestroyed { victim, .. } => victim.clone(),
        _ => String::new(),
    }
}
fn step_count_kill(acc: &mut i64, f: &Fact, delta: isize) {
    if matches!(f, Fact::Kill { .. }) {
        *acc += delta as i64;
    }
}
fn step_sum_damage(acc: &mut i64, f: &Fact, delta: isize) {
    if let Fact::Damage { amount, .. } = f {
        *acc += amount * delta as i64;
    }
}
fn step_count_part(acc: &mut i64, f: &Fact, delta: isize) {
    if matches!(f, Fact::PartDestroyed { .. }) {
        *acc += delta as i64;
    }
}

type KeyFn = fn(&Fact) -> String;
type StepFn = fn(&mut i64, &Fact, isize);
type Branch = KeyBy<KeyFn, Aggregate<String, Fact, i64, StepFn, terminal::Table<String, i64>>, String, Fact>;
type Pipeline = (terminal::Count, terminal::Bag<Fact>, Branch, Branch, Branch, Branch);

fn branch(agg_name: &str, table_name: &str, key: KeyFn, step: StepFn) -> Branch {
    KeyBy::new(key, Aggregate::new(agg_name, step, terminal::Table::new(table_name)))
}

fn pipeline() -> Pipeline {
    (
        terminal::Count::new("facts_total"),
        terminal::Bag::<Fact>::new("facts_log"),
        branch("agg_kills", "kills", key_killer, step_count_kill),
        branch("agg_deaths", "deaths", key_victim_kill, step_count_kill),
        branch("agg_damage", "damage_dealt", key_shooter_damage, step_sum_damage),
        branch("agg_parts", "parts_lost", key_victim_part, step_count_part),
    )
}

// ---- engine -----------------------------------------------------------------

#[derive(Debug, Clone)]
struct Player {
    conn_id: u64,
    player_id: String,
    name: String,
    body: serde_json::Value,
}

/// What the engine wants sent, produced by `apply`.
#[derive(Debug, Clone)]
pub enum Outbound {
    To(u64, ServerMsg),
    Broadcast(ServerMsg),
}

pub struct Engine {
    st: Stream<Fact, Pipeline>,
    sensor: Sensor,
    world: World,
    players: Vec<Player>,
    next_event_id: u64,
}

const SPAWN_POINTS: [(f64, f64, f64); 4] = [
    (-48.0, -48.0, std::f64::consts::FRAC_PI_4),
    (48.0, 48.0, std::f64::consts::PI + std::f64::consts::FRAC_PI_4),
    (-48.0, 48.0, std::f64::consts::PI - std::f64::consts::FRAC_PI_4),
    (48.0, -48.0, -std::f64::consts::FRAC_PI_4),
];

impl Engine {
    pub fn new(db_path: &Path) -> Engine {
        Engine::with_obstacles(db_path, arena_obstacles())
    }

    pub fn with_obstacles(db_path: &Path, obstacles: Vec<crate::sim::Aabb>) -> Engine {
        let st = Stream::new(db_path, pipeline());
        let next_event_id = st.rtx(|(total, ..)| total.get()) as u64 + 1_000_000;
        // The sensor index is in-memory only; re-seed it from the durable
        // fact log so a restarted server can still answer about the past.
        let mut sensor = Sensor::new();
        st.rtx(|(_, bag, ..)| {
            for (fact, _) in bag.iter() {
                sensor.observe(&fact);
            }
        });
        Engine { st, sensor, world: World::new(obstacles), players: Vec::new(), next_event_id }
    }

    fn fact_id(&mut self) -> u64 {
        let id = self.next_event_id;
        self.next_event_id += 1;
        id
    }

    fn player_by_conn(&self, conn_id: u64) -> Option<&Player> {
        self.players.iter().find(|p| p.conn_id == conn_id)
    }

    pub fn apply(&mut self, cmd: Cmd) -> Vec<Outbound> {
        match cmd {
            Cmd::Wire { conn_id, cmd } => match cmd {
                WireCmd::Join { name, body } => self.join(conn_id, name, body),
                WireCmd::Input { input, .. } => {
                    if let Some(p) = self.player_by_conn(conn_id) {
                        let id = p.player_id.clone();
                        self.world.set_input(&id, input);
                    }
                    vec![]
                }
                WireCmd::Respawn { body } => self.respawn(conn_id, body),
                WireCmd::Salvage { part_id, target } => self.salvage(conn_id, part_id, &target),
                WireCmd::Sensor { query } => {
                    vec![Outbound::To(conn_id, ServerMsg::Sensor { results: self.sensor.query(&query) })]
                }
            },
            Cmd::Disconnect { conn_id } => self.disconnect(conn_id),
            Cmd::Tick { now_ms } => self.tick(now_ms),
        }
    }

    fn join(&mut self, conn_id: u64, name: String, body: serde_json::Value) -> Vec<Outbound> {
        if self.player_by_conn(conn_id).is_some() {
            return vec![Outbound::To(conn_id, ServerMsg::Reject { reason: "already joined".into() })];
        }
        if self.players.len() >= MAX_PLAYERS {
            return vec![Outbound::To(conn_id, ServerMsg::Reject { reason: "arena full (4 players) — spectating".into() })];
        }
        let spec = match derive_spec(&body) {
            Ok(s) => s,
            Err(reason) => return vec![Outbound::To(conn_id, ServerMsg::Reject { reason })],
        };
        // lowest free slot
        let slot = (1..=MAX_PLAYERS)
            .map(|n| format!("p{n}"))
            .find(|id| self.players.iter().all(|p| p.player_id != *id))
            .unwrap();
        let (x, z, yaw) = SPAWN_POINTS[slot[1..].parse::<usize>().unwrap() - 1];
        self.world.spawn_mech(&slot, &name, spec, x, z, yaw);
        self.players.push(Player { conn_id, player_id: slot.clone(), name, body });
        let fact = Fact::Spawn { event_id: self.fact_id(), player: slot.clone(), at_ms: self.world.now_ms };
        self.st.wtx(|tx| tx.insert(&fact));
        self.sensor.observe(&fact);
        vec![
            Outbound::To(conn_id, ServerMsg::Welcome { player_id: slot }),
            Outbound::Broadcast(ServerMsg::Event { facts: vec![fact] }),
            Outbound::Broadcast(ServerMsg::Gamestate(self.gamestate())),
        ]
    }

    fn respawn(&mut self, conn_id: u64, body: serde_json::Value) -> Vec<Outbound> {
        let Some(p) = self.player_by_conn(conn_id).cloned() else {
            return vec![Outbound::To(conn_id, ServerMsg::Reject { reason: "join first".into() })];
        };
        if self.world.mech(&p.player_id).is_some_and(|m| m.alive) {
            return vec![Outbound::To(conn_id, ServerMsg::Reject { reason: "still alive".into() })];
        }
        let spec = match derive_spec(&body) {
            Ok(s) => s,
            Err(reason) => return vec![Outbound::To(conn_id, ServerMsg::Reject { reason })],
        };
        let idx = self.players.iter().position(|q| q.conn_id == conn_id).unwrap();
        self.players[idx].body = body;
        let (x, z, yaw) = SPAWN_POINTS[p.player_id[1..].parse::<usize>().unwrap() - 1];
        self.world.remove_mech(&p.player_id);
        self.world.spawn_mech(&p.player_id, &p.name, spec, x, z, yaw);
        let fact = Fact::Spawn { event_id: self.fact_id(), player: p.player_id.clone(), at_ms: self.world.now_ms };
        self.st.wtx(|tx| tx.insert(&fact));
        self.sensor.observe(&fact);
        vec![Outbound::Broadcast(ServerMsg::Event { facts: vec![fact] })]
    }

    fn salvage(&mut self, conn_id: u64, part_id: u64, target: &str) -> Vec<Outbound> {
        let Some(p) = self.player_by_conn(conn_id).cloned() else {
            return vec![Outbound::To(conn_id, ServerMsg::Reject { reason: "join first".into() })];
        };
        match self.world.salvage(&p.player_id, part_id, target) {
            Ok(mut fact) => {
                let id = self.fact_id();
                if let Fact::Salvaged { event_id, .. } = &mut fact {
                    *event_id = id;
                }
                self.st.wtx(|tx| tx.insert(&fact));
        self.sensor.observe(&fact);
                vec![
                    Outbound::Broadcast(ServerMsg::Event { facts: vec![fact] }),
                    Outbound::Broadcast(ServerMsg::Gamestate(self.gamestate())),
                ]
            }
            Err(reason) => vec![Outbound::To(conn_id, ServerMsg::Reject { reason })],
        }
    }

    fn disconnect(&mut self, conn_id: u64) -> Vec<Outbound> {
        let Some(idx) = self.players.iter().position(|p| p.conn_id == conn_id) else {
            return vec![];
        };
        let p = self.players.remove(idx);
        self.world.remove_mech(&p.player_id);
        let fact = Fact::Despawn { event_id: self.fact_id(), player: p.player_id, at_ms: self.world.now_ms };
        self.st.wtx(|tx| tx.insert(&fact));
        self.sensor.observe(&fact);
        vec![
            Outbound::Broadcast(ServerMsg::Event { facts: vec![fact] }),
            Outbound::Broadcast(ServerMsg::Gamestate(self.gamestate())),
        ]
    }

    fn tick(&mut self, now_ms: u64) -> Vec<Outbound> {
        let mut facts = self.world.step(now_ms);
        let tracers = self.world.take_tracers();
        // re-stamp sim event ids into the engine's id space so restarts never collide
        for f in &mut facts {
            let id = self.fact_id();
            match f {
                Fact::Damage { event_id, .. }
                | Fact::PartDestroyed { event_id, .. }
                | Fact::Kill { event_id, .. }
                | Fact::Spawn { event_id, .. }
                | Fact::Despawn { event_id, .. }
                | Fact::Salvaged { event_id, .. } => *event_id = id,
            }
        }
        let mut out = vec![Outbound::Broadcast(ServerMsg::Snapshot(self.snapshot_with(tracers)))];
        if !facts.is_empty() {
            self.st.wtx(|tx| {
                for f in &facts {
                    tx.insert(f);
                }
            });
            for f in &facts {
                self.sensor.observe(f);
            }
            out.push(Outbound::Broadcast(ServerMsg::Event { facts }));
            out.push(Outbound::Broadcast(ServerMsg::Gamestate(self.gamestate())));
        }
        out
    }

    pub fn snapshot(&self) -> Snapshot {
        self.snapshot_with(Vec::new())
    }

    pub fn snapshot_with(&self, tracers: Vec<TracerView>) -> Snapshot {
        Snapshot {
            tracers,
            now_ms: self.world.now_ms,
            mechs: self
                .world
                .mechs()
                .map(|m| MechView {
                    id: m.id.clone(),
                    name: m.name.clone(),
                    pos: m.pos,
                    yaw: m.yaw,
                    pitch: m.pitch,
                    vel: m.vel,
                    parts: m.vessel_hp.clone(),
                    alive: m.alive,
                    chassis: m.spec.chassis.name().to_string(),
                    energy: m.energy,
                    energy_max: m.energy_max,
                    ammo: m.ammo,
                    shielded: m.shielded(self.world.now_ms),
                    charge: (m.charge_ms[0].max(m.charge_ms[1]) / crate::model::LASER_CHARGE_MAX_MS)
                        .clamp(0.0, 1.0),
                    jet_locked: m.jet_locked,
                })
                .collect(),
            projectiles: self
                .world
                .projectiles()
                .map(|(pos, vel)| ProjectileView { pos, vel })
                .collect(),
            parts: self
                .world
                .dropped_parts()
                .map(|p| DroppedPartView { id: p.id, kind: p.kind.as_str().to_string(), pos: p.pos })
                .collect(),
        }
    }

    pub fn gamestate(&self) -> GameStateView {
        let (kills, deaths, damage, parts, kill_feed) =
            self.st.rtx(|(_, bag, kills, deaths, damage, parts)| {
                let to_map = |t: Vec<(String, i64)>| -> BTreeMap<String, i64> { t.into_iter().collect() };
                let mut feed: Vec<Fact> = bag
                    .iter()
                    .map(|(f, _)| f)
                    .filter(|f| matches!(f, Fact::Kill { .. }))
                    .collect();
                feed.sort_by_key(|f| std::cmp::Reverse(f.event_id()));
                feed.truncate(KILL_FEED_LEN);
                (
                    to_map(kills.iter().collect()),
                    to_map(deaths.iter().collect()),
                    to_map(damage.iter().collect()),
                    to_map(parts.iter().collect()),
                    feed,
                )
            });
        let get = |m: &BTreeMap<String, i64>, id: &str| m.get(id).copied().unwrap_or(0);
        GameStateView {
            scoreboard: self
                .players
                .iter()
                .map(|p| ScoreRow {
                    player: p.player_id.clone(),
                    kills: get(&kills, &p.player_id),
                    deaths: get(&deaths, &p.player_id),
                    damage_dealt: get(&damage, &p.player_id),
                    parts_lost: get(&parts, &p.player_id),
                })
                .collect(),
            kill_feed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parts::tests::body;

    fn fresh(name: &str) -> Engine {
        let path = std::env::temp_dir().join(format!("papermech-test-{name}.db"));
        let _ = std::fs::remove_dir_all(&path);
        Engine::with_obstacles(&path, vec![]) // clear firing lines for tests
    }

    fn join(e: &mut Engine, conn: u64, name: &str) -> Vec<Outbound> {
        e.apply(Cmd::Wire { conn_id: conn, cmd: WireCmd::Join { name: name.into(), body: body("biped", &["cannon"], &[]) } })
    }

    fn welcome_id(out: &[Outbound]) -> Option<String> {
        out.iter().find_map(|o| match o {
            Outbound::To(_, ServerMsg::Welcome { player_id }) => Some(player_id.clone()),
            _ => None,
        })
    }

    #[test]
    fn four_join_fifth_rejected() {
        let mut e = fresh("join");
        for conn in 1..=4 {
            let out = join(&mut e, conn, &format!("player{conn}"));
            assert_eq!(welcome_id(&out).unwrap(), format!("p{conn}"));
        }
        let out = join(&mut e, 5, "late");
        assert!(out.iter().any(|o| matches!(o, Outbound::To(5, ServerMsg::Reject { .. }))));
    }

    #[test]
    fn invalid_body_rejected() {
        let mut e = fresh("badbody");
        let out = e.apply(Cmd::Wire {
            conn_id: 1,
            cmd: WireCmd::Join { name: "x".into(), body: serde_json::json!({"root":"core","vessels":{"core":{}}}) },
        });
        assert!(matches!(&out[0], Outbound::To(1, ServerMsg::Reject { reason }) if reason.contains("locomotion")));
    }

    #[test]
    fn tick_broadcasts_snapshot_and_kill_updates_scoreboard() {
        let mut e = fresh("kill");
        join(&mut e, 1, "alice");
        join(&mut e, 2, "bob");
        // teleport-free approach: point p1 at p2 by driving inputs; instead we
        // cheat via direct world access being private — so shoot across spawn
        // distance is unreliable. Use respawn-at-corners geometry: aim p1 at p2.
        // p1 at (-48,-48) yaw pi/4 faces p2 at (48,48) exactly.
        let aim = InputState { fire: [true, false], ..Default::default() };
        e.apply(Cmd::Wire { conn_id: 1, cmd: WireCmd::Input { seq: 1, input: aim } });
        let mut killed = false;
        for i in 0..40u64 {
            let out = e.apply(Cmd::Tick { now_ms: (i + 1) * 1300 });
            assert!(out.iter().any(|o| matches!(o, Outbound::Broadcast(ServerMsg::Snapshot(_)))));
            let gs = e.gamestate();
            if gs.scoreboard.iter().any(|r| r.player == "p1" && r.kills == 1) {
                killed = true;
                assert!(gs.scoreboard.iter().any(|r| r.player == "p2" && r.deaths == 1));
                assert!(!gs.kill_feed.is_empty());
                assert!(gs.scoreboard.iter().any(|r| r.player == "p1" && r.damage_dealt >= 300));
                break;
            }
            e.apply(Cmd::Wire { conn_id: 1, cmd: WireCmd::Input { seq: i + 2, input: aim } });
        }
        assert!(killed, "p1 never killed p2: {:?}", e.gamestate());
    }

    #[test]
    fn sensor_query_returns_indexed_events_targeted() {
        let mut e = fresh("sensor");
        join(&mut e, 1, "alice");
        join(&mut e, 2, "bob");
        // empty-ish index still answers (spawn facts only), never errors
        let out = e.apply(Cmd::Wire { conn_id: 1, cmd: WireCmd::Sensor { query: "who deployed".into() } });
        assert!(matches!(&out[0], Outbound::To(1, ServerMsg::Sensor { results }) if !results.is_empty()));

        // drive p1's fire until p2 dies (same geometry as the kill test)
        let aim = InputState { fire: [true, false], ..Default::default() };
        e.apply(Cmd::Wire { conn_id: 1, cmd: WireCmd::Input { seq: 1, input: aim } });
        for i in 0..40u64 {
            e.apply(Cmd::Tick { now_ms: (i + 1) * 1300 });
            if e.gamestate().scoreboard.iter().any(|r| r.player == "p1" && r.kills == 1) {
                break;
            }
            e.apply(Cmd::Wire { conn_id: 1, cmd: WireCmd::Input { seq: i + 2, input: aim } });
        }
        let out = e.apply(Cmd::Wire { conn_id: 2, cmd: WireCmd::Sensor { query: "kill confirmed destroyed mech".into() } });
        let Outbound::To(2, ServerMsg::Sensor { results }) = &out[0] else {
            panic!("expected targeted sensor reply, got {out:?}");
        };
        assert!(
            results.iter().any(|h| h.line.contains("destroyed")),
            "no kill line in sensor results: {results:?}"
        );
    }

    #[test]
    fn respawn_only_when_dead() {
        let mut e = fresh("respawn");
        join(&mut e, 1, "alice");
        let out = e.apply(Cmd::Wire { conn_id: 1, cmd: WireCmd::Respawn { body: body("quad", &["mg"], &[]) } });
        assert!(matches!(&out[0], Outbound::To(1, ServerMsg::Reject { reason }) if reason.contains("alive")));
    }

    #[test]
    fn disconnect_frees_slot() {
        let mut e = fresh("dc");
        join(&mut e, 1, "alice");
        join(&mut e, 2, "bob");
        e.apply(Cmd::Disconnect { conn_id: 1 });
        assert_eq!(e.snapshot().mechs.len(), 1);
        // p1 slot is free again
        let out = join(&mut e, 3, "carol");
        assert_eq!(welcome_id(&out).unwrap(), "p1");
    }
}
