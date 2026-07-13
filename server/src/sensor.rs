//! Sensor terminal: hybrid keyword + semantic search over battle-event
//! lines, built on fold and DURABLE.
//!
//! Every noteworthy fact the engine applies is rendered into a short human
//! line ("p2 severed p1's leg-r") and upserted into a small fold
//! `KeyedStream<event_id, (line, at_ms)>` that fans out to three views:
//!
//!   - a BM25 full-text index (`terminal::search::Bm25`) — keyword recall
//!   - fold's retractable HNSW terminal over ese embeddings
//!     (`terminal::search::Hnsw`) — semantic recall, embedded INSIDE the
//!     pipeline by a `Map`, so the vectors persist and nothing is
//!     re-embedded on boot
//!   - a doc table for id -> (line, at_ms) lookup
//!
//! A `WireCmd::Sensor` query runs both searches and fuses them by
//! reciprocal rank (RRF), sidestepping the incomparable score scales.
//! The store lives in its own keyspace directory ("<db>.sensor"), sibling
//! to the main fact log.
//!
//! Damage facts are skipped: at 20Hz they would dominate the index with
//! near-identical lines for no recall benefit.

use std::collections::HashMap;
use std::path::Path;

use anny::metric::Cosine;
use fold::pipeline::{Keyed, Map, terminal};
use fold::stream::KeyedStream;

use crate::model::{Fact, SensorHit};

const DIM: usize = ese::DIMENSIONS;
/// Top-k returned per query.
const TOP_K: usize = 8;
/// Blinded mechs (head vessel destroyed) get at most this many results.
const DEGRADED_K: usize = 2;
/// Reciprocal-rank-fusion constant (value from the original RRF paper):
/// dampens the head so one list can't dominate.
const RRF_K: f64 = 60.0;

pub const DEGRADED_LINE: &str = "[SENSORS DEGRADED — head unit destroyed]";

/// (line, at_ms) — the record stored per event id.
type Doc = (String, u64);

fn line_of(d: &Keyed<u64, Doc>) -> Keyed<u64, String> {
    Keyed::new(d.key, d.val.0.clone())
}
fn embed(d: &Keyed<u64, Doc>) -> Keyed<u64, [f32; DIM]> {
    Keyed::new(d.key, ese::encode_single(&d.val.0))
}

type LineFn = fn(&Keyed<u64, Doc>) -> Keyed<u64, String>;
type EmbedFn = fn(&Keyed<u64, Doc>) -> Keyed<u64, [f32; DIM]>;
type Pipeline = (
    Map<LineFn, terminal::search::Bm25<u64, String>, Keyed<u64, Doc>, Keyed<u64, String>>,
    Map<EmbedFn, terminal::search::Hnsw<u64, f32, Cosine, DIM>, Keyed<u64, Doc>, Keyed<u64, [f32; DIM]>>,
    terminal::Table<u64, Doc>,
);

pub struct Sensor {
    st: KeyedStream<u64, Doc, Pipeline>,
}

impl Sensor {
    /// Open (or create) the durable sensor index at `path`. Reopening
    /// resumes the persisted indexes — nothing is re-embedded.
    pub fn new(path: &Path) -> Sensor {
        Sensor {
            st: KeyedStream::new(
                path,
                (
                    Map::new(line_of as LineFn, terminal::search::Bm25::new("bm25")),
                    Map::new(embed as EmbedFn, terminal::search::Hnsw::new("vecs", Cosine, 42)),
                    terminal::Table::new("docs"),
                ),
            ),
        }
    }

    /// Index one fact, if it is the kind worth remembering. Re-observing a
    /// fact is a no-op (KeyedStream upsert of an unchanged record).
    pub fn observe(&mut self, fact: &Fact) {
        let Some((line, at_ms)) = describe(fact) else { return };
        self.st.wtx(|tx| tx.upsert(&fact.event_id(), &(line, at_ms)));
    }

    /// Forget one indexed fact (depot retraction: the event un-happened, so
    /// the sensor must stop recalling it). Unknown ids are no-ops.
    pub fn retract(&mut self, event_id: u64) {
        self.st.wtx(|tx| {
            tx.remove(&event_id);
        });
    }

    /// Hybrid search: BM25 and HNSW hit lists fused by reciprocal rank.
    /// Empty index or blank query degrade to an empty result set. A
    /// `degraded` sensor suite (head vessel destroyed) returns at most
    /// [`DEGRADED_K`] hits behind a synthetic warning line.
    pub fn query(&self, q: &str, degraded: bool) -> Vec<SensorHit> {
        if q.trim().is_empty() {
            return Vec::new();
        }
        let limit = if degraded { DEGRADED_K } else { TOP_K };
        let mut hits = self.st.rtx(|(bm25, vecs, docs)| {
            let keyword = bm25.search(q, TOP_K * 2);
            let semantic = vecs.search(&ese::encode_single(q));
            let mut fused: HashMap<u64, f64> = HashMap::new();
            for (rank, hit) in keyword.iter().enumerate() {
                *fused.entry(hit.val).or_default() += 1.0 / (RRF_K + rank as f64 + 1.0);
            }
            for (rank, hit) in semantic.iter().enumerate() {
                *fused.entry(hit.val).or_default() += 1.0 / (RRF_K + rank as f64 + 1.0);
            }
            let mut fused: Vec<(u64, f64)> = fused.into_iter().collect();
            fused.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            fused.truncate(limit);
            fused
                .into_iter()
                .filter_map(|(id, score)| {
                    let (line, at_ms) = docs.get(&id)?;
                    Some(SensorHit { line, at_ms, score: score as f32 })
                })
                .collect::<Vec<_>>()
        });
        if degraded && !hits.is_empty() {
            hits.insert(0, SensorHit { line: DEGRADED_LINE.into(), at_ms: 0, score: 0.0 });
        }
        hits
    }
}

/// The human line a fact indexes under, or None for facts too high-frequency
/// to be worth embedding (Damage).
fn describe(fact: &Fact) -> Option<(String, u64)> {
    match fact {
        Fact::Kill { event_id, killer, victim, at_ms } => Some((
            format!("[{event_id}] {killer} destroyed {victim} — core breached, kill confirmed"),
            *at_ms,
        )),
        Fact::PartDestroyed { event_id, victim, vessel, by, at_ms } => Some((
            format!("[{event_id}] {by} severed {victim}'s {vessel} with weapons fire"),
            *at_ms,
        )),
        Fact::Salvaged { event_id, player, kind, vessel, at_ms, .. } => Some((
            format!("[{event_id}] {player} salvaged a {kind} from the field and mounted it on {vessel}"),
            *at_ms,
        )),
        Fact::Spawn { event_id, player, at_ms } => {
            Some((format!("[{event_id}] {player} deployed into the arena"), *at_ms))
        }
        Fact::Despawn { event_id, player, at_ms } => {
            Some((format!("[{event_id}] {player} went dark and left the arena"), *at_ms))
        }
        Fact::TerrainDestroyed { event_id, structure, voxel, by, at_ms } => Some((
            format!("[{event_id}] {by} blasted a hole in {structure} (section {voxel})"),
            *at_ms,
        )),
        Fact::NameBound { event_id, player, name, at_ms } => Some((
            format!("[{event_id}] {player} is piloted by {name}"),
            *at_ms,
        )),
        Fact::Ejected { event_id, player, at_ms } => Some((
            format!("[{event_id}] {player} punched out — pilot on foot, mech running uncrewed"),
            *at_ms,
        )),
        Fact::PartRestored { event_id, player, vessel, at_ms } => Some((
            format!("[{event_id}] a repair depot regrew {player}'s {vessel}"),
            *at_ms,
        )),
        Fact::Damage { .. } => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_path(name: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("papermech-test-sensor-{name}.db"));
        let _ = std::fs::remove_dir_all(&path);
        path
    }

    fn fresh(name: &str) -> Sensor {
        Sensor::new(&test_path(name))
    }

    fn facts() -> Vec<Fact> {
        vec![
            Fact::Spawn { event_id: 1, player: "p1".into(), at_ms: 100 },
            Fact::Spawn { event_id: 2, player: "p2".into(), at_ms: 150 },
            Fact::PartDestroyed { event_id: 3, victim: "p1".into(), vessel: "leg-r".into(), by: "p2".into(), at_ms: 9_000 },
            Fact::Salvaged { event_id: 4, player: "p2".into(), part_id: 7, kind: "cannon".into(), vessel: "arm-l".into(), at_ms: 12_000 },
            Fact::Kill { event_id: 5, killer: "p2".into(), victim: "p1".into(), at_ms: 15_000 },
        ]
    }

    fn seeded(name: &str) -> Sensor {
        let mut s = fresh(name);
        for f in facts() {
            s.observe(&f);
        }
        s
    }

    #[test]
    fn empty_index_returns_empty() {
        let s = fresh("empty");
        assert!(s.query("who lost a leg", false).is_empty());
    }

    #[test]
    fn blank_query_returns_empty() {
        let s = seeded("blank");
        assert!(s.query("   ", false).is_empty());
    }

    #[test]
    fn damage_facts_are_skipped() {
        let mut s = fresh("damage");
        s.observe(&Fact::Damage {
            event_id: 9,
            shooter: "p1".into(),
            victim: "p2".into(),
            vessel: "core".into(),
            amount: 8,
            at_ms: 10,
        });
        assert!(s.query("damage", false).is_empty());
    }

    #[test]
    fn keyword_query_hits_bm25_exact_token() {
        let s = seeded("kw");
        // "leg-r" tokenizes to "legr" on both sides — a pure keyword match
        // that semantic paraphrase alone would not pin to the top
        let hits = s.query("leg-r severed", false);
        assert!(
            hits.first().is_some_and(|h| h.line.contains("leg-r")),
            "exact-token query should rank the leg-r line first: {:?}",
            hits.iter().map(|h| &h.line).collect::<Vec<_>>()
        );
        assert_eq!(hits[0].at_ms, 9_000);
        for w in hits.windows(2) {
            assert!(w[0].score >= w[1].score, "hits not best-first");
        }
    }

    #[test]
    fn paraphrase_query_hits_semantic_index() {
        let s = seeded("sem");
        // no token overlap with "salvaged a cannon ... mounted" except stopwords
        let hits = s.query("recovered a weapon from the wreckage", false);
        assert!(
            hits.iter().take(3).any(|h| h.line.contains("salvaged")),
            "salvage event not in top 3: {:?}",
            hits.iter().map(|h| &h.line).collect::<Vec<_>>()
        );
    }

    #[test]
    fn index_is_durable_across_reopen() {
        let path = test_path("durable");
        {
            let mut s = Sensor::new(&path);
            for f in facts() {
                s.observe(&f);
            }
        } // drop: store closed
        let s = Sensor::new(&path); // no re-observe, no re-embed
        let hits = s.query("kill confirmed destroyed mech", false);
        assert!(
            hits.iter().any(|h| h.line.contains("destroyed")),
            "reopened index lost the kill line: {:?}",
            hits.iter().map(|h| &h.line).collect::<Vec<_>>()
        );
    }

    #[test]
    fn degraded_query_caps_results_and_warns() {
        let s = seeded("degraded");
        let hits = s.query("who lost a leg", true);
        assert_eq!(hits[0].line, DEGRADED_LINE);
        assert!(hits.len() <= 1 + DEGRADED_K, "degraded cap violated: {}", hits.len());
        assert!(hits.len() > 1, "degraded sensor should still return something");
    }
}
