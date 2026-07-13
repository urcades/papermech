# Fold showcase addendum

Batch of server-pipeline features exercising the rest of fold's operator
and terminal surface. No new `Fact` variants; existing variant order is
untouched (postcard requirement). Wire shapes are backward compatible
except the documented additions below.

## 1. Kill feed as pipeline

`Filter(Kill) → ScoreBy(event_id) → terminal::Ranked("kill_feed")`.
`gamestate()` reads `top(KILL_FEED_LEN)` — incremental maintenance, no more
per-broadcast bag rescan + sort. Wire shape of `GameStateView.kill_feed`
unchanged.

## 2. Rampage window

`Filter(Kill) → Retain("rampage_window", 30 s) → KeyBy(killer) →
Aggregate(count) → Table("rampage")`. `Retain` runs on the **sim clock**
(`Retain::with_clock` reading a thread-local the tick publishes) rather
than the wall clock, so tests are deterministic and windows follow game
time. Retain expiry only advances on writes, so quiet ticks commit an
empty transaction at most once a second (`Engine.last_expiry_ms`) and
re-broadcast gamestate so counts visibly decay.

Wire addition: `GameStateView.rampage: Vec<(slot, kills_in_window)>`
(nonzero only, sorted desc). Client flashes DOUBLE KILL (2), TRIPLE KILL
(3), RAMPAGE (4+) when the local count rises.

## 3. Match analytics

`Filter(Damage) → (ScoreBy(amount) → Histogram(1-pt buckets), Stats)`.
New endpoint `GET /analytics` (CORS-open, answered via the same
`Cmd::Query` channel): `{ shots, mean, stddev, p50, p90, p99 }`.

## 4. Nemesis + obituary

- Raw relation branch: `Filter(Kill) → Map → Multimap<killer slot, victim
  slot>("kills_by_killer")` (set-semantic "who has this slot ever killed").
- Counted, name-attributed nemesis lives in the career profile store's
  `killed_by: BTreeMap<name, i64>`.
- `/career` rows gain `nemesis: Option<String>` (most kills against this
  pilot; ties break toward the lexicographically smaller name).
- On each Kill the server sends the victim's connection a targeted
  `ServerMsg::Obituary { by_name, times }`; the client shows it in the
  garage death note.

## 5. Career on KeyedStream

The O(n) log walk in `career()` is replaced by a durable
`KeyedStream<String /*name*/, CareerProfile>` at `<db>.career`, upserted
incrementally in `Engine::record` using the live slot→name map
(`Engine.slot_names`, mirror of the latest NameBound per slot). The old
walk survives as `career_walk()`, and a test asserts incremental == walk
after a scripted match with slot reuse, plus equality across reopen.

## 6. Hybrid durable sensor

`sensor.rs` rebuilt on a fold `KeyedStream<u64 /*event_id*/, (line, at_ms)>`
at `<db>.sensor`, fanning to `Bm25` + `Map(ese embed) → search::Hnsw`
(fold's durable retractable HNSW terminal) + `Table`. Queries fuse both
hit lists by reciprocal rank (RRF_K = 60), mirroring
`bogkit/examples/search`. Durable: reopen serves queries with no
re-embedding (tested). Wire (`WireCmd::Sensor` / `ServerMsg::Sensor`)
unchanged.

## 7. Blinded sensor gating

If the querying player's mech was built with a head vessel and has lost it
(`spec.vessel_hp` has "head", live `vessel_hp` doesn't), sensor queries
return at most 2 results behind a synthetic leading line
`[SENSORS DEGRADED — head unit destroyed]`. Mechs built headless are not
degraded.

## Compatibility note

New branches and the two side stores tolerate reopening a pre-existing
durable DB: they backfill only from facts applied after they exist. The
log and original scoreboard tables are unaffected.
