//! Sensor terminal: semantic search over battle-event lines.
//!
//! Every noteworthy fact the engine applies is rendered into a short human
//! line ("p2 severed p1's leg-r"), embedded with ese (Embedded Static
//! Embeddings) and inserted into an anny HNSW index under cosine distance.
//! A `WireCmd::Sensor` query embeds the query text the same way and returns
//! the nearest lines. The index lives for the server's lifetime only — the
//! fold pipeline owns durability; on startup we re-seed from the fact log.
//!
//! Damage facts are skipped: at 20Hz they would dominate the index with
//! near-identical lines for no recall benefit.

use std::collections::HashMap;

use anny::hnsw::Hnsw;
use anny::metric::Cosine;

use crate::model::{Fact, SensorHit};

const DIM: usize = ese::DIMENSIONS;
/// Top-k returned per query (the K const of the HNSW is the k).
const TOP_K: usize = 8;

// M0=32, EF_SEARCH=40, EF_BUILD=80, MAX_LEVEL=16 — fold's own defaults for
// its Hnsw terminal, plenty for a few thousand battle events.
type Index = Hnsw<f32, Cosine, DIM, 32, TOP_K, 40, 80, 16>;

pub struct Sensor {
    index: Index,
    /// anny node id -> (line, at_ms). Nothing is ever removed, but the map
    /// keeps us honest if that changes.
    entries: HashMap<u32, (String, u64)>,
}

impl Sensor {
    pub fn new() -> Sensor {
        Sensor { index: Index::new(Cosine, 42), entries: HashMap::new() }
    }

    /// Index one fact, if it is the kind worth remembering.
    pub fn observe(&mut self, fact: &Fact) {
        let Some((line, at_ms)) = describe(fact) else { return };
        let id = self.index.insert(ese::encode_single(&line));
        self.entries.insert(id, (line, at_ms));
    }

    /// Nearest battle-event lines to the query. Empty index or blank query
    /// degrade to an empty result set.
    pub fn query(&self, q: &str) -> Vec<SensorHit> {
        if self.entries.is_empty() || q.trim().is_empty() {
            return Vec::new();
        }
        let emb = ese::encode_single(q);
        self.index
            .search(&emb)
            .into_iter()
            .filter_map(|(dist, id)| {
                let (line, at_ms) = self.entries.get(&id)?;
                // cosine distance in [0, 2]; flip so bigger = more relevant
                Some(SensorHit { line: line.clone(), at_ms: *at_ms, score: 1.0 - dist })
            })
            .collect()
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
        Fact::Damage { .. } => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts() -> Vec<Fact> {
        vec![
            Fact::Spawn { event_id: 1, player: "p1".into(), at_ms: 100 },
            Fact::Spawn { event_id: 2, player: "p2".into(), at_ms: 150 },
            Fact::PartDestroyed { event_id: 3, victim: "p1".into(), vessel: "leg-r".into(), by: "p2".into(), at_ms: 9_000 },
            Fact::Salvaged { event_id: 4, player: "p2".into(), part_id: 7, kind: "cannon".into(), vessel: "arm-l".into(), at_ms: 12_000 },
            Fact::Kill { event_id: 5, killer: "p2".into(), victim: "p1".into(), at_ms: 15_000 },
        ]
    }

    #[test]
    fn empty_index_returns_empty() {
        let s = Sensor::new();
        assert!(s.query("who lost a leg").is_empty());
    }

    #[test]
    fn blank_query_returns_empty() {
        let mut s = Sensor::new();
        for f in facts() {
            s.observe(&f);
        }
        assert!(s.query("   ").is_empty());
    }

    #[test]
    fn damage_facts_are_skipped() {
        let mut s = Sensor::new();
        s.observe(&Fact::Damage {
            event_id: 9,
            shooter: "p1".into(),
            victim: "p2".into(),
            vessel: "core".into(),
            amount: 8,
            at_ms: 10,
        });
        assert!(s.query("damage").is_empty());
    }

    #[test]
    fn leg_query_ranks_leg_event_first() {
        let mut s = Sensor::new();
        for f in facts() {
            s.observe(&f);
        }
        let hits = s.query("who lost a leg");
        assert!(!hits.is_empty());
        assert!(
            hits[0].line.contains("leg-r"),
            "expected the severed-leg event on top, got: {:?}",
            hits.iter().map(|h| &h.line).collect::<Vec<_>>()
        );
        assert_eq!(hits[0].at_ms, 9_000);
        // scores arrive best-first
        for w in hits.windows(2) {
            assert!(w[0].score >= w[1].score);
        }
    }

    #[test]
    fn salvage_query_finds_salvage_event() {
        let mut s = Sensor::new();
        for f in facts() {
            s.observe(&f);
        }
        let hits = s.query("recovered a weapon from the wreckage");
        assert!(
            hits.iter().take(3).any(|h| h.line.contains("salvaged")),
            "salvage event not in top 3: {:?}",
            hits.iter().map(|h| &h.line).collect::<Vec<_>>()
        );
    }
}
