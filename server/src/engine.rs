//! Orchestration + the fold pipeline. Every combat fact flows into one fold
//! `Stream`; scoreboard, damage-dealt, part-loss and kill-feed views are
//! incrementally materialized — never recomputed. No I/O here; main.rs wires.
//!
//! The pipeline uses fn pointers (not closures) so its type is nameable and
//! `Engine` can own the `Stream` in an ordinary struct field.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use fold::pipeline::{Aggregate, Filter, KeyBy, Keyed, Map, Retain, ScoreBy, terminal};
use fold::stream::{KeyedStream, Stream};

use crate::model::*;
use crate::parts::derive_spec;
use crate::sensor::Sensor;
use crate::sim::{VoxelStructure, World, split_city};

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
fn is_kill(f: &Fact) -> bool {
    matches!(f, Fact::Kill { .. })
}
fn is_damage(f: &Fact) -> bool {
    matches!(f, Fact::Damage { .. })
}
fn score_event_id(f: &Fact) -> u64 {
    f.event_id()
}
fn score_damage_amount(f: &Fact) -> i64 {
    match f {
        Fact::Damage { amount, .. } => *amount,
        _ => 0,
    }
}
fn damage_amount_f64(f: &Fact) -> f64 {
    score_damage_amount(f) as f64
}
fn bucket_identity(amount: &i64) -> i64 {
    *amount
}
fn kill_pair(f: &Fact) -> Keyed<String, String> {
    match f {
        Fact::Kill { killer, victim, .. } => Keyed::new(killer.clone(), victim.clone()),
        _ => Keyed::new(String::new(), String::new()),
    }
}

thread_local! {
    /// The rampage window's clock: fold's `Retain` stamps records with a
    /// wall clock by default, but the game already has a clock — the sim's
    /// now_ms, fed to `tick`. Ticks publish it here (thread-local: the
    /// ingest thread is the single writer; tests each own their thread) so
    /// the window is deterministic under test and consistent with facts.
    static SIM_CLOCK: Cell<u64> = const { Cell::new(0) };
}
fn sim_clock() -> u64 {
    SIM_CLOCK.with(Cell::get)
}

type KeyFn = fn(&Fact) -> String;
type StepFn = fn(&mut i64, &Fact, isize);
type PredFn = fn(&Fact) -> bool;
type ClockFn = fn() -> u64;
type Branch = KeyBy<KeyFn, Aggregate<String, Fact, i64, StepFn, terminal::Table<String, i64>>, String, Fact>;
/// Kill feed: Filter(Kill) → ScoreBy(event_id) → Ranked. The feed is a
/// maintained ordered index; gamestate() reads `top(KILL_FEED_LEN)` instead
/// of rescanning and resorting the whole bag per broadcast.
type FeedBranch = Filter<Fact, PredFn, ScoreBy<fn(&Fact) -> u64, terminal::Ranked<u64, Fact>, u64, Fact>>;
/// Rampage: Filter(Kill) → Retain(30s sliding window) → per-killer count.
/// Retain retracts each kill once it ages past the horizon, so the table
/// always reads "kills in the last 30s" with no rescan.
type RampageBranch = Filter<Fact, PredFn, Retain<Fact, Branch, ClockFn>>;
/// Match analytics: Filter(Damage) → (Histogram over amount, Stats moments).
type DamageBranch = Filter<
    Fact,
    PredFn,
    (
        ScoreBy<fn(&Fact) -> i64, terminal::Histogram<i64, Fact, i64, fn(&i64) -> i64>, i64, Fact>,
        terminal::Stats<Fact, fn(&Fact) -> f64>,
    ),
>;
/// Nemesis raw relation: Filter(Kill) → Multimap<killer slot, victim slot>
/// ("who has this slot ever killed", set-semantic).
type NemesisBranch =
    Filter<Fact, PredFn, Map<fn(&Fact) -> Keyed<String, String>, terminal::Multimap<String, String>, Fact, Keyed<String, String>>>;
type Pipeline = (
    terminal::Count,
    terminal::Bag<Fact>,
    Branch,
    Branch,
    Branch,
    Branch,
    FeedBranch,
    RampageBranch,
    DamageBranch,
    NemesisBranch,
);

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
        Filter::new(
            is_kill as PredFn,
            ScoreBy::new(score_event_id as fn(&Fact) -> u64, terminal::Ranked::new("kill_feed")),
        ),
        Filter::new(
            is_kill as PredFn,
            Retain::with_clock(
                "rampage_window",
                Duration::from_millis(RAMPAGE_WINDOW_MS),
                sim_clock as ClockFn,
                branch("agg_rampage", "rampage", key_killer, step_count_kill),
            ),
        ),
        Filter::new(
            is_damage as PredFn,
            (
                ScoreBy::new(
                    score_damage_amount as fn(&Fact) -> i64,
                    terminal::Histogram::new("damage_hist", bucket_identity as fn(&i64) -> i64),
                ),
                terminal::Stats::new("damage_stats", damage_amount_f64 as fn(&Fact) -> f64),
            ),
        ),
        Filter::new(
            is_kill as PredFn,
            Map::new(kill_pair as fn(&Fact) -> Keyed<String, String>, terminal::Multimap::new("kills_by_killer")),
        ),
    )
}

/// The career profile store: a durable KeyedStream keyed by pilot NAME,
/// updated incrementally as facts apply (the engine resolves slot→name with
/// the live NameBound binding). Lives in its own sibling keyspace dir.
type CareerStore = KeyedStream<String, CareerProfile, terminal::Table<String, CareerProfile>>;

/// "<db>.suffix" — a sibling on-disk keyspace derived from the main db path.
fn sibling(db_path: &Path, suffix: &str) -> PathBuf {
    let mut s = db_path.as_os_str().to_os_string();
    s.push(suffix);
    PathBuf::from(s)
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
    career: CareerStore,
    /// Live slot → pilot name binding (mirror of the latest NameBound per
    /// slot), so career upserts never re-walk the log.
    slot_names: BTreeMap<String, String>,
    world: World,
    players: Vec<Player>,
    /// On-foot pilots who reached a garage pad: player slot -> pad index.
    /// Cleared on respawn/disconnect; respawn deploys at the docked pad.
    docked: BTreeMap<String, usize>,
    next_event_id: u64,
    /// Last sim time we forced a Retain expiry with an empty write tx.
    last_expiry_ms: u64,
    /// Repair depot pads (x, z). Constant DEPOTS in play; movable in tests.
    depots: Vec<(f64, f64)>,
    /// slot -> event_id of that slot's latest Spawn fact. Depot retraction
    /// only ever touches Damage facts from the CURRENT life: everything at
    /// or before this id is history and stays in the log.
    life_start: BTreeMap<String, u64>,
    /// slot -> earliest sim time the next hull retraction may run.
    next_repair_ms: BTreeMap<String, u64>,
    /// slot -> earliest sim time the next limb regrowth may run.
    next_regrow_ms: BTreeMap<String, u64>,
}

/// Pragmatic name hygiene: trim, collapse internal whitespace, strip
/// control characters, cap at 24 chars. Empty results become "pilot".
/// This is NOT identity — see README for the residual career-poisoning risk.
fn sanitize_name(raw: &str) -> String {
    let cleaned: String = raw.chars().filter(|c| !c.is_control()).collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let name: String = collapsed.chars().take(24).collect();
    let name = name.trim().to_string();
    if name.is_empty() { "pilot".to_string() } else { name }
}

const SPAWN_POINTS: [(f64, f64, f64); 4] = [
    (-48.0, -48.0, std::f64::consts::FRAC_PI_4),
    (48.0, 48.0, std::f64::consts::PI + std::f64::consts::FRAC_PI_4),
    (-48.0, 48.0, std::f64::consts::PI - std::f64::consts::FRAC_PI_4),
    (48.0, -48.0, -std::f64::consts::FRAC_PI_4),
];

impl Engine {
    pub fn new(db_path: &Path) -> Engine {
        let (obstacles, structures) = split_city();
        Engine::with_world(db_path, World::with_structures(obstacles, structures))
    }

    pub fn with_obstacles(db_path: &Path, obstacles: Vec<crate::sim::Aabb>) -> Engine {
        Engine::with_world(db_path, World::new(obstacles))
    }

    fn with_world(db_path: &Path, world: World) -> Engine {
        let st = Stream::new(db_path, pipeline());
        let next_event_id = st.rtx(|(total, ..)| total.get()) as u64 + 1_000_000;
        // Both side stores are durable: the sensor index reopens with its
        // vectors intact (no re-embedding), the career store with its rows.
        let sensor = Sensor::new(&sibling(db_path, ".sensor"));
        let career = KeyedStream::new(sibling(db_path, ".career"), terminal::Table::new("career_rows"));
        Engine {
            st,
            sensor,
            career,
            slot_names: BTreeMap::new(),
            world,
            players: Vec::new(),
            docked: BTreeMap::new(),
            next_event_id,
            last_expiry_ms: 0,
            depots: DEPOTS.to_vec(),
            life_start: BTreeMap::new(),
            next_repair_ms: BTreeMap::new(),
            next_regrow_ms: BTreeMap::new(),
        }
    }

    /// Tests park depots wherever the scripted mechs stand.
    #[cfg(test)]
    pub fn set_depots(&mut self, depots: Vec<(f64, f64)>) {
        self.depots = depots;
    }

    /// Apply a batch of freshly minted facts everywhere at once: the main
    /// fold stream, the sensor index, and the career profile store.
    fn record(&mut self, facts: &[Fact]) {
        if facts.is_empty() {
            return;
        }
        self.st.wtx(|tx| {
            for f in facts {
                tx.insert(f);
            }
        });
        for f in facts {
            self.sensor.observe(f);
        }
        let slot_names = &mut self.slot_names;
        self.career.wtx(|tx| {
            type Tx<'a, 'g, 'tx> =
                fold::stream::KeyedTx<'a, 'g, 'tx, String, CareerProfile, terminal::Table<String, CareerProfile>>;
            fn bump(tx: &mut Tx<'_, '_, '_>, name: &str, f: impl FnOnce(&mut CareerProfile)) {
                let key = name.to_string();
                let mut p = tx.get(&key).unwrap_or_default();
                f(&mut p);
                tx.upsert(&key, &p);
            }
            for fact in facts {
                match fact {
                    Fact::NameBound { player, name, .. } => {
                        slot_names.insert(player.clone(), name.clone());
                        bump(tx, name, |_| {}); // ensure the row exists
                    }
                    Fact::Kill { killer, victim, .. } => {
                        let killer_name = slot_names.get(killer).cloned();
                        if let Some(n) = &killer_name {
                            bump(tx, n, |p| p.kills += 1);
                        }
                        if let Some(n) = slot_names.get(victim).cloned() {
                            bump(tx, &n, |p| {
                                p.deaths += 1;
                                if let Some(k) = &killer_name {
                                    *p.killed_by.entry(k.clone()).or_default() += 1;
                                }
                            });
                        }
                    }
                    Fact::Damage { shooter, amount, .. } => {
                        if let Some(n) = slot_names.get(shooter).cloned() {
                            bump(tx, &n, |p| p.damage_dealt += amount);
                        }
                    }
                    Fact::PartDestroyed { victim, .. } => {
                        if let Some(n) = slot_names.get(victim).cloned() {
                            bump(tx, &n, |p| p.parts_lost += 1);
                        }
                    }
                    _ => {}
                }
            }
        });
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
                WireCmd::Eject => self.eject(conn_id),
                WireCmd::Sensor { query } => {
                    let degraded = self.sensor_degraded(conn_id);
                    vec![Outbound::To(conn_id, ServerMsg::Sensor { results: self.sensor.query(&query, degraded) })]
                }
            },
            Cmd::Disconnect { conn_id } => self.disconnect(conn_id),
            Cmd::Tick { now_ms } => self.tick(now_ms),
            Cmd::Query { q, reply } => {
                let json = match q {
                    Query::Career => serde_json::to_string(&self.career()).unwrap(),
                    Query::Replay { limit } => serde_json::to_string(&self.replay(limit)).unwrap(),
                    Query::Analytics => serde_json::to_string(&self.analytics()).unwrap(),
                };
                let _ = reply.send(json); // requester may have timed out; fine
                vec![]
            }
        }
    }

    /// Is `conn_id`'s mech flying blind — built with a head vessel that has
    /// since been shot off? (Mechs built headless were never sensor-capable
    /// in the first place and are not degraded.)
    fn sensor_degraded(&self, conn_id: u64) -> bool {
        self.player_by_conn(conn_id)
            .and_then(|p| self.world.mech(&p.player_id))
            .is_some_and(|m| m.spec.vessel_hp.contains_key("head") && !m.vessel_hp.contains_key("head"))
    }

    /// All-time career stats keyed by pilot NAME, read straight off the
    /// durable KeyedStream profile store — no log walk. Rows are updated
    /// incrementally as facts apply; `career_walk` remains as the test
    /// oracle proving both agree.
    pub fn career(&self) -> Vec<CareerRow> {
        let mut out: Vec<CareerRow> = self.career.rtx(|rows| {
            rows.iter()
                .map(|(name, p): (String, CareerProfile)| CareerRow {
                    name,
                    kills: p.kills,
                    deaths: p.deaths,
                    damage_dealt: p.damage_dealt,
                    parts_lost: p.parts_lost,
                    nemesis: p
                        .killed_by
                        .iter()
                        .max_by(|a, b| a.1.cmp(b.1).then_with(|| b.0.cmp(a.0)))
                        .map(|(k, _)| k.clone()),
                })
                .collect()
        });
        out.sort_by(|a, b| b.kills.cmp(&a.kills).then_with(|| a.name.cmp(&b.name)));
        out
    }

    /// Damage-per-shot distribution from the Histogram + Stats sinks.
    pub fn analytics(&self) -> AnalyticsView {
        self.st.rtx(|(_, _, _, _, _, _, _, _, (hist, stats), _)| AnalyticsView {
            shots: stats.count(),
            mean: stats.mean(),
            stddev: stats.stddev(),
            p50: hist.quantile(0.5),
            p90: hist.quantile(0.9),
            p99: hist.quantile(0.99),
        })
    }

    /// The old read-time walk of the durable bag: NameBound facts partition
    /// the log into slot→name time ranges; every combat fact is attributed
    /// to whichever name held the slot at that point. Kept as the oracle
    /// the incremental KeyedStream career is tested against.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn career_walk(&self) -> Vec<CareerRow> {
        let facts = self.replay(None);
        let mut bound: BTreeMap<String, String> = BTreeMap::new(); // slot -> name
        let mut rows: BTreeMap<String, CareerRow> = BTreeMap::new();
        let mut killed_by: BTreeMap<String, BTreeMap<String, i64>> = BTreeMap::new();
        for f in &facts {
            match f {
                Fact::NameBound { player, name, .. } => {
                    bound.insert(player.clone(), name.clone());
                    rows.entry(name.clone()).or_insert_with(|| CareerRow { name: name.clone(), ..Default::default() });
                }
                Fact::Kill { killer, victim, .. } => {
                    let killer_name = bound.get(killer).cloned();
                    if let Some(n) = killer_name.clone() {
                        rows.entry(n.clone()).or_insert_with(|| CareerRow { name: n, ..Default::default() }).kills += 1;
                    }
                    if let Some(n) = bound.get(victim).cloned() {
                        rows.entry(n.clone()).or_insert_with(|| CareerRow { name: n.clone(), ..Default::default() }).deaths += 1;
                        if let Some(k) = killer_name {
                            *killed_by.entry(n).or_default().entry(k).or_default() += 1;
                        }
                    }
                }
                Fact::Damage { shooter, amount, .. } => {
                    if let Some(n) = bound.get(shooter).cloned() {
                        rows.entry(n.clone()).or_insert_with(|| CareerRow { name: n, ..Default::default() }).damage_dealt += amount;
                    }
                }
                Fact::PartDestroyed { victim, .. } => {
                    if let Some(n) = bound.get(victim).cloned() {
                        rows.entry(n.clone()).or_insert_with(|| CareerRow { name: n, ..Default::default() }).parts_lost += 1;
                    }
                }
                _ => {}
            }
        }
        let mut out: Vec<CareerRow> = rows.into_values().collect();
        for row in &mut out {
            row.nemesis = killed_by.get(&row.name).and_then(|kb| {
                kb.iter().max_by(|a, b| a.1.cmp(b.1).then_with(|| b.0.cmp(a.0))).map(|(k, _)| k.clone())
            });
        }
        out.sort_by(|a, b| b.kills.cmp(&a.kills).then_with(|| a.name.cmp(&b.name)));
        out
    }

    /// The full ordered fact log (ascending event_id) — the demo file.
    pub fn replay(&self, limit: Option<usize>) -> Vec<Fact> {
        let mut facts: Vec<Fact> = self.st.rtx(|(_, bag, ..)| bag.iter().map(|(f, _)| f).collect());
        facts.sort_by_key(Fact::event_id);
        if let Some(n) = limit {
            facts.truncate(n);
        }
        facts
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
        // sanitize the client-chosen name, then dodge collisions with names
        // already in use by other live connections this session ("-2", "-3")
        let base = sanitize_name(&name);
        let mut name = base.clone();
        let mut n = 2;
        while self.players.iter().any(|p| p.name == name) {
            name = format!("{base}-{n}");
            n += 1;
        }
        // lowest free slot
        let slot = (1..=MAX_PLAYERS)
            .map(|n| format!("p{n}"))
            .find(|id| self.players.iter().all(|p| p.player_id != *id))
            .unwrap();
        let (x, z, yaw) = SPAWN_POINTS[slot[1..].parse::<usize>().unwrap() - 1];
        self.world.spawn_mech(&slot, &name, spec, x, z, yaw);
        self.players.push(Player { conn_id, player_id: slot.clone(), name: name.clone(), body });
        let bind = Fact::NameBound { event_id: self.fact_id(), player: slot.clone(), name, at_ms: self.world.now_ms };
        let fact = Fact::Spawn { event_id: self.fact_id(), player: slot.clone(), at_ms: self.world.now_ms };
        self.life_start.insert(slot.clone(), fact.event_id());
        self.record(&[bind.clone(), fact.clone()]);
        vec![
            Outbound::To(conn_id, ServerMsg::Welcome { player_id: slot }),
            Outbound::To(conn_id, self.terrain_msg()),
            Outbound::Broadcast(ServerMsg::Event { facts: vec![bind, fact] }),
            Outbound::Broadcast(ServerMsg::Gamestate(self.gamestate())),
        ]
    }

    /// Hold-to-eject arrived: turn the mech into a husk, put the pilot on
    /// foot, and reify the crew leaving the core as an Ejected fact.
    fn eject(&mut self, conn_id: u64) -> Vec<Outbound> {
        let Some(p) = self.player_by_conn(conn_id).cloned() else {
            return vec![Outbound::To(conn_id, ServerMsg::Reject { reason: "join first".into() })];
        };
        match self.world.eject(&p.player_id) {
            Ok(()) => {
                let fact = Fact::Ejected { event_id: self.fact_id(), player: p.player_id, at_ms: self.world.now_ms };
                self.record(std::slice::from_ref(&fact));
                vec![Outbound::Broadcast(ServerMsg::Event { facts: vec![fact] })]
            }
            Err(reason) => vec![Outbound::To(conn_id, ServerMsg::Reject { reason })],
        }
    }

    fn respawn(&mut self, conn_id: u64, body: serde_json::Value) -> Vec<Outbound> {
        let Some(p) = self.player_by_conn(conn_id).cloned() else {
            return vec![Outbound::To(conn_id, ServerMsg::Reject { reason: "join first".into() })];
        };
        // a husk (pilot_out) does not count as "alive" for the respawn gate
        if self.world.mech(&p.player_id).is_some_and(|m| m.alive && !m.pilot_out) {
            return vec![Outbound::To(conn_id, ServerMsg::Reject { reason: "still alive".into() })];
        }
        // a pilot on foot must reach a garage pad before re-meching
        if self.world.pilot(&p.player_id).is_some() && !self.docked.contains_key(&p.player_id) {
            return vec![Outbound::To(conn_id, ServerMsg::Reject { reason: "pilot on foot — reach a garage pad".into() })];
        }
        let spec = match derive_spec(&body) {
            Ok(s) => s,
            Err(reason) => return vec![Outbound::To(conn_id, ServerMsg::Reject { reason })],
        };
        let idx = self.players.iter().position(|q| q.conn_id == conn_id).unwrap();
        self.players[idx].body = body;
        // deploy at the docked pad's corner, else the slot's own corner
        let pad = self.docked.remove(&p.player_id);
        let (x, z, yaw) = SPAWN_POINTS[pad.unwrap_or(p.player_id[1..].parse::<usize>().unwrap() - 1)];
        self.world.remove_pilot(&p.player_id);
        self.world.remove_mech(&p.player_id);
        self.world.spawn_mech(&p.player_id, &p.name, spec, x, z, yaw);
        let bind = Fact::NameBound { event_id: self.fact_id(), player: p.player_id.clone(), name: p.name.clone(), at_ms: self.world.now_ms };
        let fact = Fact::Spawn { event_id: self.fact_id(), player: p.player_id.clone(), at_ms: self.world.now_ms };
        self.life_start.insert(p.player_id.clone(), fact.event_id());
        self.record(&[bind.clone(), fact.clone()]);
        vec![Outbound::Broadcast(ServerMsg::Event { facts: vec![bind, fact] })]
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
                self.record(std::slice::from_ref(&fact));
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
        self.world.remove_pilot(&p.player_id);
        self.docked.remove(&p.player_id);

        self.life_start.remove(&p.player_id);
        self.next_repair_ms.remove(&p.player_id);
        self.next_regrow_ms.remove(&p.player_id);
        let fact = Fact::Despawn { event_id: self.fact_id(), player: p.player_id, at_ms: self.world.now_ms };
        self.record(std::slice::from_ref(&fact));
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
                | Fact::Salvaged { event_id, .. }
                | Fact::TerrainDestroyed { event_id, .. }
                | Fact::NameBound { event_id, .. }
                | Fact::Ejected { event_id, .. }
                | Fact::PartRestored { event_id, .. } => *event_id = id,
            }
        }
        // garage pads: pilots reaching a spawn corner become re-mech ready
        let pads: Vec<(f64, f64)> = SPAWN_POINTS.iter().map(|&(x, z, _)| (x, z)).collect();
        let mut docked_msgs = Vec::new();
        for (player, pad) in self.world.dock_pilots(&pads, crate::model::PAD_RADIUS) {
            self.docked.insert(player.clone(), pad);
            if let Some(conn) = self.players.iter().find(|p| p.player_id == player).map(|p| p.conn_id) {
                docked_msgs.push(Outbound::To(conn, ServerMsg::PilotDocked));
            }
        }
        // Advance the rampage window's clock BEFORE any write: Retain
        // expires aged-out kills at commit time using this value.
        SIM_CLOCK.with(|c| c.set(now_ms));
        let mut tail = Vec::new();
        tail.extend(docked_msgs);
        if !facts.is_empty() {
            self.last_expiry_ms = now_ms;
            self.record(&facts);
            // targeted obituaries: who got you, and for the Nth time
            for f in &facts {
                if let Fact::Kill { killer, victim, .. } = f {
                    let Some(by_name) = self.slot_names.get(killer).cloned() else { continue };
                    let Some(victim_name) = self.slot_names.get(victim) else { continue };
                    let Some(conn) = self.players.iter().find(|p| &p.player_id == victim).map(|p| p.conn_id) else {
                        continue;
                    };
                    let times = self
                        .career
                        .get(victim_name)
                        .and_then(|p| p.killed_by.get(&by_name).copied())
                        .unwrap_or(1);
                    tail.push(Outbound::To(conn, ServerMsg::Obituary { by_name, times }));
                }
            }
            tail.push(Outbound::Broadcast(ServerMsg::Event { facts }));
            tail.push(Outbound::Broadcast(ServerMsg::Gamestate(self.gamestate())));
        } else if now_ms.saturating_sub(self.last_expiry_ms) >= 1000 {
            // Retain's expiry only advances on writes; on quiet stretches an
            // occasional empty transaction ticks the window forward so
            // rampage counts decay even when nothing is happening.
            self.last_expiry_ms = now_ms;
            self.st.wtx(|_| {});
            tail.push(Outbound::Broadcast(ServerMsg::Gamestate(self.gamestate())));
        }
        // repair depots run after combat facts land, before the snapshot is
        // cut, so restored HP is visible the same tick it un-happened
        tail.extend(self.depot_step(now_ms));
        let mut out = vec![Outbound::Broadcast(ServerMsg::Snapshot(self.snapshot_with(tracers)))];
        out.extend(tail);
        out
    }

    /// THE RETRACTION SHOWCASE. For every living mech parked on a depot pad
    /// that has taken no damage for [`REPAIR_QUIET_MS`]:
    ///
    /// 1. Hull repair: once per [`REPAIR_INTERVAL_MS`], the most recent
    ///    Damage fact from this mech's CURRENT life whose vessel still
    ///    exists is RETRACTED — `tx.remove` on the main fold stream. Every
    ///    downstream view (shooter's damage_dealt table, the analytics
    ///    Histogram/Stats, the scoreboard) repairs itself incrementally, and
    ///    the sim gives the HP back (capped at the garage-spec base). The
    ///    hand-maintained career KeyedStream is un-counted by hand.
    ///    /replay and the chronicle lose the event: the log is corrected
    ///    truth, not an append-only diary.
    /// 2. Limb regrowth: with no retractable damage left, one severed
    ///    vessel regrows per [`REGROW_INTERVAL_MS`] in [`REGROW_ORDER`],
    ///    emitting a NEW `PartRestored` fact — clients invert the recorded
    ///    destruction patch (paperfold `invertPatch`).
    ///
    /// Any damage taken resets the quiet window and both cadence timers.
    fn depot_step(&mut self, now_ms: u64) -> Vec<Outbound> {
        let mut out = Vec::new();
        let mut changed = false;
        let slots: Vec<String> = self.players.iter().map(|p| p.player_id.clone()).collect();
        for pid in slots {
            let Some((on_pad, quiet, vessels)) = self.world.mech(&pid).filter(|m| m.alive).map(|m| {
                (
                    self.depots.iter().any(|&(x, z)| {
                        let (dx, dz) = (m.pos.x - x, m.pos.z - z);
                        dx * dx + dz * dz <= DEPOT_RADIUS * DEPOT_RADIUS
                    }),
                    now_ms >= m.last_damaged_ms().saturating_add(REPAIR_QUIET_MS),
                    m.vessel_hp.keys().cloned().collect::<std::collections::BTreeSet<String>>(),
                )
            }) else {
                self.next_repair_ms.remove(&pid);
                self.next_regrow_ms.remove(&pid);
                continue;
            };
            if !on_pad || !quiet {
                // interruption: fresh damage (or stepping off) resets both
                // the 2s quiet wait and the regrowth cadence
                self.next_repair_ms.remove(&pid);
                self.next_regrow_ms.remove(&pid);
                continue;
            }
            let life = self.life_start.get(&pid).copied().unwrap_or(u64::MAX);
            // most recent current-life Damage fact whose vessel still lives
            // (a fact against a since-severed vessel is skipped — regrowth
            // has to bring the vessel back before it becomes retractable)
            let candidate = self.st.rtx(|(_, bag, ..)| {
                bag.iter()
                    .map(|(f, _)| f)
                    .filter(|f| {
                        matches!(f, Fact::Damage { victim, event_id, vessel, .. }
                            if victim == &pid && *event_id > life && vessels.contains(vessel))
                    })
                    .max_by_key(Fact::event_id)
            });
            if let Some(fact) = candidate {
                if now_ms < *self.next_repair_ms.entry(pid.clone()).or_insert(now_ms) {
                    continue;
                }
                let Fact::Damage { shooter, vessel, amount, .. } = fact.clone() else { unreachable!() };
                // the retraction: every fold view downstream repairs itself
                self.st.wtx(|tx| tx.remove(&fact));
                self.sensor.retract(fact.event_id());
                // the career KeyedStream is maintained by hand in record(),
                // so a retraction has to un-count it by hand too
                if let Some(name) = self.slot_names.get(&shooter).cloned() {
                    self.career.wtx(|tx| {
                        let mut p = tx.get(&name).unwrap_or_default();
                        p.damage_dealt -= amount;
                        tx.upsert(&name, &p);
                    });
                }
                self.world.repair_vessel(&pid, &vessel, amount);
                self.next_repair_ms.insert(pid.clone(), now_ms + REPAIR_INTERVAL_MS);
                self.next_regrow_ms.remove(&pid); // regrowth waits for a clean hull
                out.push(Outbound::Broadcast(ServerMsg::Repaired { player: pid.clone(), vessel, amount }));
                changed = true;
                continue;
            }
            // hull clean: regrow one severed spec vessel per interval
            let Some(m) = self.world.mech(&pid) else { continue };
            let mut severed: Vec<String> =
                m.spec.vessel_hp.keys().filter(|v| !vessels.contains(*v)).cloned().collect();
            if severed.is_empty() {
                self.next_regrow_ms.remove(&pid);
                continue;
            }
            if now_ms < *self.next_regrow_ms.entry(pid.clone()).or_insert(now_ms + REGROW_INTERVAL_MS) {
                continue;
            }
            severed.sort_by_key(|v| {
                REGROW_ORDER.iter().position(|o| o == v).unwrap_or(REGROW_ORDER.len())
            });
            let vessel = severed.remove(0);
            if self.world.restore_vessel(&pid, &vessel) {
                let fact =
                    Fact::PartRestored { event_id: self.fact_id(), player: pid.clone(), vessel, at_ms: now_ms };
                self.record(std::slice::from_ref(&fact));
                self.next_regrow_ms.insert(pid.clone(), now_ms + REGROW_INTERVAL_MS);
                out.push(Outbound::Broadcast(ServerMsg::Event { facts: vec![fact] }));
                changed = true;
            }
        }
        if changed {
            out.push(Outbound::Broadcast(ServerMsg::Gamestate(self.gamestate())));
        }
        out
    }

    /// Initial voxel state for a joining client: structure ids + dims +
    /// missing-voxel lists. TerrainDestroyed facts keep it in sync after.
    pub fn terrain_msg(&self) -> ServerMsg {
        ServerMsg::Terrain {
            structures: self
                .world
                .structures()
                .iter()
                .map(|s: &VoxelStructure| TerrainStructView {
                    id: s.id.clone(),
                    dims: s.dims,
                    missing: s.missing(),
                })
                .collect(),
        }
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
                    vel: m.total_vel(),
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
                    overshield: m.overshield,
                    overshield_max: m.overshield_max(),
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
                .map(|p| DroppedPartView { id: p.id, kind: p.kind.as_str().to_string(), pos: p.pos, ammo: p.ammo })
                .collect(),
            pilots: self
                .world
                .pilots()
                .map(|p| PilotView { player: p.player_id.clone(), pos: p.pos, yaw: p.yaw })
                .collect(),
        }
    }

    pub fn gamestate(&self) -> GameStateView {
        let (kills, deaths, damage, parts, kill_feed, rampage) =
            self.st.rtx(|(_, _, kills, deaths, damage, parts, feed, rampage, _, _)| {
                let to_map = |t: Vec<(String, i64)>| -> BTreeMap<String, i64> { t.into_iter().collect() };
                // maintained ordered index: read the top 8, no bag rescan
                let feed: Vec<Fact> = feed.top(KILL_FEED_LEN).into_iter().map(|s| s.val).collect();
                let mut windows: Vec<(String, i64)> =
                    rampage.iter().filter(|(_, c): &(String, i64)| *c > 0).collect();
                windows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                (
                    to_map(kills.iter().collect()),
                    to_map(deaths.iter().collect()),
                    to_map(damage.iter().collect()),
                    to_map(parts.iter().collect()),
                    feed,
                    windows,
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
            rampage,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parts::tests::body;

    fn test_db(name: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("papermech-test-{name}.db"));
        let _ = std::fs::remove_dir_all(&path);
        let _ = std::fs::remove_dir_all(sibling(&path, ".sensor"));
        let _ = std::fs::remove_dir_all(sibling(&path, ".career"));
        path
    }

    fn fresh(name: &str) -> Engine {
        Engine::with_obstacles(&test_db(name), vec![]) // clear firing lines for tests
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
    fn join_receives_terrain_summary_once() {
        let path = std::env::temp_dir().join("papermech-test-terrain.db");
        let _ = std::fs::remove_dir_all(&path);
        let mut e = Engine::new(&path); // full city: static towers + voxel structures
        let out = join(&mut e, 1, "alice");
        let terrain = out.iter().find_map(|o| match o {
            Outbound::To(1, ServerMsg::Terrain { structures }) => Some(structures),
            _ => None,
        });
        let structures = terrain.expect("welcome must carry the terrain summary");
        assert!(!structures.is_empty());
        assert!(structures.iter().all(|s| s.missing.is_empty()), "fresh arena has no holes");
        assert!(structures.iter().any(|s| s.id.starts_with("bldg-")));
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

    /// Tick with p1 firing weapon slot 0 until p1's kill count reaches `want`.
    fn fire_until_kills(e: &mut Engine, want: i64, mut now: u64) -> u64 {
        let aim = InputState { fire: [true, false], ..Default::default() };
        for _ in 0..80u64 {
            e.apply(Cmd::Wire { conn_id: e.players.iter().find(|p| p.player_id == "p1").unwrap().conn_id, cmd: WireCmd::Input { seq: now, input: aim } });
            now += 1300;
            e.apply(Cmd::Tick { now_ms: now });
            if e.replay(None).iter().filter(|f| matches!(f, Fact::Kill { .. })).count() as i64 >= want {
                return now;
            }
        }
        panic!("no kill happened: {:?}", e.gamestate());
    }

    #[test]
    fn facts_survive_reopen_and_event_ids_continue() {
        let path = test_db("persist");
        let max_before;
        {
            let mut e = Engine::with_obstacles(&path, vec![]);
            join(&mut e, 1, "alice");
            let facts = e.replay(None);
            assert!(facts.iter().any(|f| matches!(f, Fact::NameBound { name, .. } if name == "alice")));
            assert!(facts.iter().any(|f| matches!(f, Fact::Spawn { .. })));
            max_before = facts.iter().map(Fact::event_id).max().unwrap();
        } // drop: engine + fold stream closed
        let mut e = Engine::with_obstacles(&path, vec![]);
        let facts = e.replay(None);
        assert!(
            facts.iter().any(|f| matches!(f, Fact::NameBound { name, .. } if name == "alice")),
            "durable log lost alice across reopen"
        );
        // new facts land strictly after everything already stored
        join(&mut e, 2, "bob");
        let new_min = e
            .replay(None)
            .iter()
            .filter(|f| matches!(f, Fact::NameBound { name, .. } if name == "bob"))
            .map(Fact::event_id)
            .min()
            .unwrap();
        assert!(new_min > max_before, "event ids collided across restart: {new_min} <= {max_before}");
        // and career reads fine off the reopened log
        assert!(e.career().iter().any(|r| r.name == "alice"));
    }

    #[test]
    fn career_attributes_kills_by_name_across_slot_reuse() {
        let mut e = fresh("career");
        join(&mut e, 1, "alice"); // p1
        join(&mut e, 2, "bob"); // p2
        let now = fire_until_kills(&mut e, 1, 0);
        // alice leaves; carol takes the same p1 slot
        e.apply(Cmd::Disconnect { conn_id: 1 });
        let out = join(&mut e, 3, "carol");
        assert_eq!(welcome_id(&out).unwrap(), "p1");
        // bob rebuilds and dies again — this kill belongs to carol, not alice
        e.apply(Cmd::Wire { conn_id: 2, cmd: WireCmd::Respawn { body: body("biped", &["cannon"], &[]) } });
        fire_until_kills(&mut e, 2, now);
        let career = e.career();
        let get = |n: &str| career.iter().find(|r| r.name == n).cloned().unwrap_or_default();
        assert_eq!(get("alice").kills, 1, "alice keeps exactly her own kill: {career:?}");
        assert_eq!(get("carol").kills, 1, "carol's kill must not credit alice: {career:?}");
        assert_eq!(get("bob").deaths, 2);
        assert_eq!(get("bob").kills, 0);
        // sorted by kills desc
        assert!(career.windows(2).all(|w| w[0].kills >= w[1].kills));
    }

    #[test]
    fn replay_is_ordered_and_capped() {
        let mut e = fresh("replay");
        join(&mut e, 1, "alice");
        join(&mut e, 2, "bob");
        fire_until_kills(&mut e, 1, 0);
        let facts = e.replay(None);
        assert!(facts.len() > 4);
        assert!(facts.windows(2).all(|w| w[0].event_id() < w[1].event_id()), "replay not ordered");
        assert_eq!(e.replay(Some(3)).len(), 3);
        assert_eq!(e.replay(Some(3))[0].event_id(), facts[0].event_id());
    }

    #[test]
    fn query_cmd_answers_over_channel() {
        let mut e = fresh("query");
        join(&mut e, 1, "alice");
        let (tx, rx) = std::sync::mpsc::channel();
        let out = e.apply(Cmd::Query { q: Query::Career, reply: tx });
        assert!(out.is_empty());
        let json = rx.recv().unwrap();
        assert!(json.contains("alice"), "{json}");
    }

    #[test]
    fn names_are_sanitized() {
        let mut e = fresh("sanitize");
        join(&mut e, 1, "  al\u{7}ice   the\tqu ick brown fox jumped over  ");
        let bound = e
            .replay(None)
            .into_iter()
            .find_map(|f| match f {
                Fact::NameBound { name, .. } => Some(name),
                _ => None,
            })
            .unwrap();
        assert!(!bound.chars().any(|c| c.is_control()), "control chars stripped: {bound:?}");
        assert!(!bound.contains("  "), "whitespace collapsed: {bound:?}");
        assert!(bound.chars().count() <= 24, "capped at 24: {bound:?}");
        assert!(bound.starts_with("alice"), "{bound:?}");
        // fully-garbage names fall back to "pilot"
        let mut e2 = fresh("sanitize2");
        join(&mut e2, 1, " \u{1}\u{2}  ");
        assert!(e2.replay(None).iter().any(|f| matches!(f, Fact::NameBound { name, .. } if name == "pilot")));
    }

    #[test]
    fn duplicate_live_names_get_suffixed() {
        let mut e = fresh("dupname");
        join(&mut e, 1, "alice");
        join(&mut e, 2, "alice");
        join(&mut e, 3, "alice");
        let names: Vec<String> = e
            .replay(None)
            .into_iter()
            .filter_map(|f| match f {
                Fact::NameBound { name, .. } => Some(name),
                _ => None,
            })
            .collect();
        assert_eq!(names, vec!["alice", "alice-2", "alice-3"]);
        // once the original leaves, the base name is free again
        e.apply(Cmd::Disconnect { conn_id: 1 });
        join(&mut e, 4, "alice");
        let last = e
            .replay(None)
            .into_iter()
            .filter_map(|f| match f {
                Fact::NameBound { name, .. } => Some(name),
                _ => None,
            })
            .last()
            .unwrap();
        assert_eq!(last, "alice");
    }

    #[test]
    fn kill_feed_is_maintained_newest_first_and_capped() {
        let mut e = fresh("feed");
        join(&mut e, 1, "alice");
        join(&mut e, 2, "bob");
        let now = fire_until_kills(&mut e, 1, 0);
        e.apply(Cmd::Wire { conn_id: 2, cmd: WireCmd::Respawn { body: body("biped", &["cannon"], &[]) } });
        fire_until_kills(&mut e, 2, now);
        let feed = e.gamestate().kill_feed;
        assert_eq!(feed.len(), 2);
        assert!(feed.len() <= KILL_FEED_LEN);
        assert!(
            feed.windows(2).all(|w| w[0].event_id() > w[1].event_id()),
            "kill feed must be newest-first: {feed:?}"
        );
        assert!(feed.iter().all(|f| matches!(f, Fact::Kill { .. })));
    }

    #[test]
    fn rampage_window_counts_then_expires() {
        let mut e = fresh("rampage");
        join(&mut e, 1, "alice");
        join(&mut e, 2, "bob");
        let now = fire_until_kills(&mut e, 1, 0);
        let gs = e.gamestate();
        assert_eq!(gs.rampage, vec![("p1".to_string(), 1)], "kill must enter the 30s window: {gs:?}");
        // stop firing; let the window age out on quiet ticks (expiry runs on
        // the occasional empty write transaction the tick wires in)
        e.apply(Cmd::Wire { conn_id: 1, cmd: WireCmd::Input { seq: 9999, input: InputState::default() } });
        let mut t = now;
        for _ in 0..40 {
            t += 1100;
            e.apply(Cmd::Tick { now_ms: t });
        }
        assert!(t > now + RAMPAGE_WINDOW_MS);
        let gs = e.gamestate();
        assert!(gs.rampage.is_empty(), "window must decay after {RAMPAGE_WINDOW_MS}ms: {gs:?}");
    }

    #[test]
    fn analytics_reports_damage_distribution() {
        let mut e = fresh("analytics");
        join(&mut e, 1, "alice");
        join(&mut e, 2, "bob");
        fire_until_kills(&mut e, 1, 0);
        let a = e.analytics();
        assert!(a.shots > 0);
        let mean = a.mean.expect("mean after damage");
        assert!(mean > 0.0);
        assert!(a.stddev.is_some());
        let (p50, p90, p99) = (a.p50.unwrap(), a.p90.unwrap(), a.p99.unwrap());
        assert!(p50 <= p90 && p90 <= p99, "quantiles must be monotone: {a:?}");
        assert!(p50 > 0);
    }

    #[test]
    fn nemesis_and_obituary_track_killed_by_counts() {
        let mut e = fresh("nemesis");
        join(&mut e, 1, "alice");
        join(&mut e, 2, "bob");
        let now = fire_until_kills(&mut e, 1, 0);
        e.apply(Cmd::Wire { conn_id: 2, cmd: WireCmd::Respawn { body: body("biped", &["cannon"], &[]) } });
        let (_, obits) = fire_until_kills_collecting(&mut e, 2, now);
        // bob's nemesis is alice, by name
        let career = e.career();
        let bob = career.iter().find(|r| r.name == "bob").unwrap();
        assert_eq!(bob.nemesis.as_deref(), Some("alice"), "{career:?}");
        assert!(career.iter().find(|r| r.name == "alice").unwrap().nemesis.is_none());
        // the second kill's obituary is targeted at bob and counts to 2
        let last = obits.last().expect("obituary sent on kill");
        assert!(matches!(last, Outbound::To(2, ServerMsg::Obituary { by_name, times })
            if by_name == "alice" && *times == 2), "{last:?}");
        // the raw killer→victim relation is materialized in the Multimap
        e.st.rtx(|(.., kills_by)| {
            assert_eq!(kills_by.get(&"p1".to_string()), vec!["p2".to_string()]);
        });
    }

    /// Like fire_until_kills but returns any Obituary outbounds seen.
    fn fire_until_kills_collecting(e: &mut Engine, want: i64, mut now: u64) -> (u64, Vec<Outbound>) {
        let aim = InputState { fire: [true, false], ..Default::default() };
        let mut obits = Vec::new();
        for _ in 0..80u64 {
            e.apply(Cmd::Wire {
                conn_id: e.players.iter().find(|p| p.player_id == "p1").unwrap().conn_id,
                cmd: WireCmd::Input { seq: now, input: aim },
            });
            now += 1300;
            let out = e.apply(Cmd::Tick { now_ms: now });
            obits.extend(out.into_iter().filter(|o| matches!(o, Outbound::To(_, ServerMsg::Obituary { .. }))));
            if e.replay(None).iter().filter(|f| matches!(f, Fact::Kill { .. })).count() as i64 >= want {
                return (now, obits);
            }
        }
        panic!("no kill happened: {:?}", e.gamestate());
    }

    #[test]
    fn keyed_stream_career_matches_walk_oracle_across_slot_reuse() {
        let mut e = fresh("career-oracle");
        join(&mut e, 1, "alice");
        join(&mut e, 2, "bob");
        let now = fire_until_kills(&mut e, 1, 0);
        // alice leaves; carol reuses slot p1, then kills bob again
        e.apply(Cmd::Disconnect { conn_id: 1 });
        let out = join(&mut e, 3, "carol");
        assert_eq!(welcome_id(&out).unwrap(), "p1");
        e.apply(Cmd::Wire { conn_id: 2, cmd: WireCmd::Respawn { body: body("biped", &["cannon"], &[]) } });
        fire_until_kills(&mut e, 2, now);
        let incremental = e.career();
        let walk = e.career_walk();
        assert!(!incremental.is_empty());
        assert_eq!(
            format!("{incremental:?}"),
            format!("{walk:?}"),
            "KeyedStream career must equal the log-walk oracle"
        );
        // and it survives reopening the durable store
        let path = test_db_path_of("career-oracle");
        drop(e);
        let e = Engine::with_obstacles(&path, vec![]);
        assert_eq!(format!("{:?}", e.career()), format!("{walk:?}"));
    }

    fn test_db_path_of(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("papermech-test-{name}.db"))
    }

    #[test]
    fn blinded_mech_gets_degraded_sensor() {
        let mut e = fresh("blinded");
        // a body with a head vessel
        let mut b = body("biped", &["cannon"], &[]);
        b["vessels"]["head"] = serde_json::json!({});
        let out = e.apply(Cmd::Wire { conn_id: 1, cmd: WireCmd::Join { name: "alice".into(), body: b } });
        assert_eq!(welcome_id(&out).unwrap(), "p1");
        join(&mut e, 2, "bob");
        // intact head: full sensor suite
        let out = e.apply(Cmd::Wire { conn_id: 1, cmd: WireCmd::Sensor { query: "who deployed".into() } });
        let Outbound::To(1, ServerMsg::Sensor { results }) = &out[0] else { panic!("{out:?}") };
        assert!(!results.iter().any(|h| h.line == crate::sensor::DEGRADED_LINE));
        // head shot off: degraded
        e.world.strip_vessel("p1", "head");
        let out = e.apply(Cmd::Wire { conn_id: 1, cmd: WireCmd::Sensor { query: "who deployed".into() } });
        let Outbound::To(1, ServerMsg::Sensor { results }) = &out[0] else { panic!("{out:?}") };
        assert_eq!(results[0].line, crate::sensor::DEGRADED_LINE);
        assert!(results.len() <= 3, "degraded sensor must cap results: {results:?}");
        // headless-by-design bob is not degraded
        let out = e.apply(Cmd::Wire { conn_id: 2, cmd: WireCmd::Sensor { query: "who deployed".into() } });
        let Outbound::To(2, ServerMsg::Sensor { results }) = &out[0] else { panic!("{out:?}") };
        assert!(!results.iter().any(|h| h.line == crate::sensor::DEGRADED_LINE));
    }

    /// Two cannon shots from p1 into p2, then trigger fingers off.
    /// Returns (sim time after the second shot, damage facts so far).
    fn two_shots(e: &mut Engine) -> u64 {
        let aim = InputState { fire: [true, false], ..Default::default() };
        let mut now = 0;
        for seq in 0..2u64 {
            e.apply(Cmd::Wire { conn_id: 1, cmd: WireCmd::Input { seq, input: aim } });
            now += 1300;
            e.apply(Cmd::Tick { now_ms: now });
        }
        e.apply(Cmd::Wire { conn_id: 1, cmd: WireCmd::Input { seq: 99, input: InputState::default() } });
        now
    }

    fn damage_facts(e: &Engine) -> Vec<Fact> {
        e.replay(None).into_iter().filter(|f| matches!(f, Fact::Damage { .. })).collect()
    }

    fn p1_damage_dealt(e: &Engine) -> i64 {
        e.gamestate().scoreboard.iter().find(|r| r.player == "p1").map(|r| r.damage_dealt).unwrap_or(0)
    }

    /// THE MONEY SHOT: parking the victim on a depot retracts its attacker's
    /// Damage facts — hull HP comes back AND the shooter's damage_dealt
    /// fold view, the analytics distribution, and the career row all shrink.
    #[test]
    fn depot_retraction_restores_hull_and_shrinks_every_view() {
        let mut e = fresh("depot-retract");
        join(&mut e, 1, "alice");
        join(&mut e, 2, "bob");
        e.set_depots(vec![(48.0, 48.0)]); // p2's spawn corner is the pad
        let now = two_shots(&mut e);
        let dealt = p1_damage_dealt(&e);
        assert!(dealt >= 120, "two cannon shots should land: {dealt}");
        assert_eq!(e.analytics().shots, 2);
        let hp_before: i64 = e.world.mech("p2").unwrap().vessel_hp.values().sum();
        // quiet window passes, then one retraction per second
        let mut repaired_msgs = 0;
        let mut t = now;
        for _ in 0..8 {
            t += 1000;
            let out = e.apply(Cmd::Tick { now_ms: t });
            repaired_msgs += out
                .iter()
                .filter(|o| matches!(o, Outbound::Broadcast(ServerMsg::Repaired { player, .. }) if player == "p2"))
                .count();
        }
        assert_eq!(repaired_msgs, 2, "both shots un-happen, one per second");
        assert_eq!(p1_damage_dealt(&e), 0, "shooter's damage_dealt view repaired itself");
        assert_eq!(e.analytics().shots, 0, "analytics histogram/stats repaired themselves");
        assert!(damage_facts(&e).is_empty(), "the log is corrected truth: facts are gone");
        let hp_after: i64 = e.world.mech("p2").unwrap().vessel_hp.values().sum();
        assert_eq!(hp_after, hp_before + dealt, "hull restored to spec");
        let alice = e.career().into_iter().find(|r| r.name == "alice").unwrap();
        assert_eq!(alice.damage_dealt, 0, "career row un-counted by hand");
        assert_eq!(format!("{:?}", e.career()), format!("{:?}", e.career_walk()), "career oracle still agrees");
    }

    #[test]
    fn depot_waits_for_the_quiet_window() {
        let mut e = fresh("depot-quiet");
        join(&mut e, 1, "alice");
        join(&mut e, 2, "bob");
        e.set_depots(vec![(48.0, 48.0)]);
        let now = two_shots(&mut e); // last damage at `now`
        // 1.5s later: inside the 2s quiet window — nothing retracts
        let out = e.apply(Cmd::Tick { now_ms: now + 1500 });
        assert!(!out.iter().any(|o| matches!(o, Outbound::Broadcast(ServerMsg::Repaired { .. }))));
        assert_eq!(damage_facts(&e).len(), 2);
        // 2.1s later: quiet — the first retraction fires
        let out = e.apply(Cmd::Tick { now_ms: now + 2100 });
        assert!(out.iter().any(|o| matches!(o, Outbound::Broadcast(ServerMsg::Repaired { .. }))));
        assert_eq!(damage_facts(&e).len(), 1);
    }

    #[test]
    fn depot_never_touches_previous_lives() {
        let mut e = fresh("depot-life");
        join(&mut e, 1, "alice");
        join(&mut e, 2, "bob");
        let now = fire_until_kills(&mut e, 1, 0);
        e.apply(Cmd::Wire { conn_id: 1, cmd: WireCmd::Input { seq: 999, input: InputState::default() } });
        let old_damage = damage_facts(&e).len();
        let kills = e.gamestate().scoreboard.iter().find(|r| r.player == "p1").unwrap().kills;
        // bob rebuilds onto a depot pad and lingers, undamaged this life
        e.apply(Cmd::Wire { conn_id: 2, cmd: WireCmd::Respawn { body: body("biped", &["cannon"], &[]) } });
        e.set_depots(vec![(48.0, 48.0)]);
        let mut t = now;
        for _ in 0..10 {
            t += 1000;
            let out = e.apply(Cmd::Tick { now_ms: t });
            assert!(
                !out.iter().any(|o| matches!(
                    o,
                    Outbound::Broadcast(ServerMsg::Repaired { .. })
                        | Outbound::Broadcast(ServerMsg::Event { .. })
                )),
                "previous-life damage must stay in the log"
            );
        }
        assert_eq!(damage_facts(&e).len(), old_damage, "old facts untouched");
        assert_eq!(e.gamestate().scoreboard.iter().find(|r| r.player == "p1").unwrap().kills, kills);
    }

    #[test]
    fn depot_regrows_limbs_in_tactical_order() {
        let mut e = fresh("depot-regrow");
        // a body with head + pack (parts::tests::body always builds them)
        join(&mut e, 1, "alice");
        e.set_depots(vec![(-48.0, -48.0)]); // p1's spawn corner
        e.world.strip_vessel("p1", "head");
        e.world.strip_vessel("p1", "pack");
        e.world.strip_vessel("p1", "leg-l");
        let mut restored: Vec<(String, u64)> = Vec::new();
        let mut t = 2000; // past the never-damaged quiet floor
        for _ in 0..14 {
            t += 1000;
            e.apply(Cmd::Tick { now_ms: t });
        }
        for f in e.replay(None) {
            if let Fact::PartRestored { player, vessel, at_ms, .. } = f {
                assert_eq!(player, "p1");
                restored.push((vessel, at_ms));
            }
        }
        let order: Vec<&str> = restored.iter().map(|(v, _)| v.as_str()).collect();
        assert_eq!(order, vec!["head", "pack", "leg-l"], "most tactical first");
        assert!(restored.windows(2).all(|w| w[1].1 - w[0].1 >= REGROW_INTERVAL_MS), "3s cadence: {restored:?}");
        let m = e.world.mech("p1").unwrap();
        assert_eq!(m.vessel_hp["head"], HEAD_HP);
        assert_eq!(m.vessel_hp["pack"], PACK_HP);
        assert_eq!(m.vessel_hp["leg-l"], m.spec.vessel_hp["leg-l"]);
    }

    #[test]
    fn taking_damage_interrupts_repair_and_regrowth() {
        let mut e = fresh("depot-interrupt");
        join(&mut e, 1, "alice");
        join(&mut e, 2, "bob");
        e.set_depots(vec![(-48.0, -48.0)]); // p1 stands on the pad
        e.world.strip_vessel("p1", "head");
        // p1 waits; 1s before the head would regrow, bob opens fire
        e.apply(Cmd::Tick { now_ms: 2500 }); // arms the regrow timer (due 5500)
        let aim = InputState { fire: [true, false], ..Default::default() };
        e.apply(Cmd::Wire { conn_id: 2, cmd: WireCmd::Input { seq: 1, input: aim } });
        let out = e.apply(Cmd::Tick { now_ms: 4500 }); // bob's shot lands
        assert!(
            out.iter().any(|o| matches!(o, Outbound::Broadcast(ServerMsg::Event { facts })
                if facts.iter().any(|f| matches!(f, Fact::Damage { victim, .. } if victim == "p1")))),
            "the interruption shot must land: {out:?}"
        );
        e.apply(Cmd::Wire { conn_id: 2, cmd: WireCmd::Input { seq: 2, input: InputState::default() } });
        // 5500 passes with the timer reset: no regrowth, window not quiet yet
        let out = e.apply(Cmd::Tick { now_ms: 5600 });
        assert!(!out.iter().any(|o| matches!(o, Outbound::Broadcast(ServerMsg::Repaired { .. }))));
        assert!(!e.replay(None).iter().any(|f| matches!(f, Fact::PartRestored { .. })));
        // quiet again at 6500: hull repair runs FIRST (retract bob's shot),
        // and only then, 3s later, the head regrows
        let mut t = 5600;
        let mut first_repair = None;
        let mut regrow_at = None;
        for _ in 0..12 {
            t += 500;
            let out = e.apply(Cmd::Tick { now_ms: t });
            if first_repair.is_none()
                && out.iter().any(|o| matches!(o, Outbound::Broadcast(ServerMsg::Repaired { .. })))
            {
                first_repair = Some(t);
            }
        }
        for f in e.replay(None) {
            if let Fact::PartRestored { at_ms, .. } = f {
                regrow_at = Some(at_ms);
            }
        }
        let repair = first_repair.expect("hull repair after quiet returns");
        assert!(repair >= 4500 + REPAIR_QUIET_MS, "no repair inside the quiet window");
        let regrow = regrow_at.expect("head regrows once the hull is clean");
        assert!(regrow >= repair + REGROW_INTERVAL_MS, "regrowth waits behind hull repair: {repair} {regrow}");
    }

    #[test]
    fn depot_does_nothing_off_pad_or_dead() {
        let mut e = fresh("depot-null");
        join(&mut e, 1, "alice");
        join(&mut e, 2, "bob");
        // default depots are mid-arena; both mechs sit in spawn corners
        let now = two_shots(&mut e);
        let facts_before = damage_facts(&e).len();
        let mut t = now;
        for _ in 0..6 {
            t += 1000;
            let out = e.apply(Cmd::Tick { now_ms: t });
            assert!(!out.iter().any(|o| matches!(o, Outbound::Broadcast(ServerMsg::Repaired { .. }))));
        }
        assert_eq!(damage_facts(&e).len(), facts_before, "off-pad: nothing retracts");
        // dead mechs get nothing either, even on a pad
        let now = fire_until_kills(&mut e, 1, t);
        e.apply(Cmd::Wire { conn_id: 1, cmd: WireCmd::Input { seq: 777, input: InputState::default() } });
        e.set_depots(vec![(48.0, 48.0)]);
        let facts_before = damage_facts(&e).len();
        let mut t = now;
        for _ in 0..6 {
            t += 1000;
            let out = e.apply(Cmd::Tick { now_ms: t });
            assert!(!out.iter().any(|o| matches!(
                o,
                Outbound::Broadcast(ServerMsg::Repaired { .. }) | Outbound::Broadcast(ServerMsg::Event { .. })
            )));
        }
        assert_eq!(damage_facts(&e).len(), facts_before, "dead: nothing retracts or regrows");
    }

    #[test]
    fn eject_emits_the_fact_and_docking_enables_respawn_at_the_pad() {
        let mut e = fresh("eject");
        join(&mut e, 1, "alice"); // p1 spawns at (-48, -48) — which IS a pad
        // eject: broadcast Ejected fact, mech becomes a husk, pilot on foot
        let out = e.apply(Cmd::Wire { conn_id: 1, cmd: WireCmd::Eject });
        assert!(
            out.iter().any(|o| matches!(o, Outbound::Broadcast(ServerMsg::Event { facts })
                if facts.iter().any(|f| matches!(f, Fact::Ejected { player, .. } if player == "p1")))),
            "{out:?}"
        );
        assert!(e.world.mech("p1").unwrap().pilot_out);
        assert!(e.world.pilot("p1").is_some());
        // ejecting twice is rejected
        let out = e.apply(Cmd::Wire { conn_id: 1, cmd: WireCmd::Eject });
        assert!(matches!(&out[0], Outbound::To(1, ServerMsg::Reject { reason }) if reason.contains("already")));
        // before any tick marks the dock, respawn is gated on the pad
        let out = e.apply(Cmd::Wire { conn_id: 1, cmd: WireCmd::Respawn { body: body("biped", &["mg"], &[]) } });
        assert!(matches!(&out[0], Outbound::To(1, ServerMsg::Reject { reason }) if reason.contains("pad")), "{out:?}");
        // one tick: the pilot stands on their own spawn pad -> PilotDocked
        let out = e.apply(Cmd::Tick { now_ms: 50 });
        assert!(out.iter().any(|o| matches!(o, Outbound::To(1, ServerMsg::PilotDocked))), "{out:?}");
        // the snapshot carries the on-foot pilot for everyone to see
        assert_eq!(e.snapshot().pilots.len(), 1);
        assert_eq!(e.snapshot().pilots[0].player, "p1");
        // docked: respawn deploys a fresh mech at the pad's corner
        let out = e.apply(Cmd::Wire { conn_id: 1, cmd: WireCmd::Respawn { body: body("biped", &["mg"], &[]) } });
        assert!(out.iter().any(|o| matches!(o, Outbound::Broadcast(ServerMsg::Event { .. }))), "{out:?}");
        let m = e.world.mech("p1").unwrap();
        assert!(m.alive && !m.pilot_out);
        assert_eq!((m.pos.x, m.pos.z), (-48.0, -48.0), "deploys at the docked pad corner");
        assert!(e.world.pilot("p1").is_none(), "the fresh body carries a fresh pilot");
        assert!(e.snapshot().pilots.is_empty());
    }

    #[test]
    fn a_killed_pilot_flows_through_the_normal_kill_machinery() {
        let mut e = fresh("pilotkill");
        join(&mut e, 1, "alice"); // p1 at (-48,-48) aims at p2 at (48,48)
        join(&mut e, 2, "bob");
        e.apply(Cmd::Wire { conn_id: 2, cmd: WireCmd::Eject });
        // phase 1: alice pounds the HUSK flat-on until its core is demolished
        // — sheds and PartDestroyed, but NO Kill, no death for bob
        let aim = InputState { fire: [true, false], ..Default::default() };
        let mut now = 0;
        for i in 0..40u64 {
            e.apply(Cmd::Wire { conn_id: 1, cmd: WireCmd::Input { seq: i + 1, input: aim } });
            now = (i + 1) * 1300;
            e.apply(Cmd::Tick { now_ms: now });
            if e.world.mech("p2").is_none() {
                break;
            }
        }
        assert!(e.world.mech("p2").is_none(), "husk core never demolished");
        assert!(
            e.replay(None).iter().any(|f| matches!(f, Fact::PartDestroyed { victim, vessel, .. } if victim == "p2" && vessel == "core")),
            "husk demolition logs the core loss"
        );
        assert!(
            !e.replay(None).iter().any(|f| matches!(f, Fact::Kill { .. })),
            "demolishing a husk must never count as a kill"
        );
        // phase 2: park bob's pilot on alice's firing diagonal and aim down
        e.world.set_pilot_pos("p2", crate::model::Vec3 { x: 0.0, y: 0.0, z: 0.0 });
        let pitch = ((0.6 - 3.0) / (96.0f64 * std::f64::consts::SQRT_2 / 2.0)).atan();
        let aim_down = InputState { pitch, fire: [true, false], ..Default::default() };
        let mut killed = false;
        for i in 0..40u64 {
            e.apply(Cmd::Wire { conn_id: 1, cmd: WireCmd::Input { seq: 1000 + i, input: aim_down } });
            now += 1300;
            e.apply(Cmd::Tick { now_ms: now });
            if e.gamestate().scoreboard.iter().any(|r| r.player == "p1" && r.kills == 1) {
                killed = true;
                break;
            }
        }
        assert!(killed, "pilot kill must credit the shooter: {:?}", e.gamestate());
        assert!(e.world.pilot("p2").is_none(), "killed pilot leaves the field");
        assert!(e.gamestate().scoreboard.iter().any(|r| r.player == "p2" && r.deaths == 1));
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
