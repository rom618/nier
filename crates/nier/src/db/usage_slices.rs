//! The tokens one engine used, per 10 minutes, topic and model: what a rise of its meter is shared over.

use super::{DbError, Pool};

#[derive(Debug, sqlx::FromRow)]
pub struct SliceRow {
    pub slot: i64,
    pub topic: Option<String>,
    pub model: String,
    pub input: i64,
    pub cache_write: i64,
    pub cache_read: i64,
    pub output: i64,
    pub warm: bool,
}

/// `?1` since, `?2` the engine as a worker names it, `?3` what a kept cost figure covers: no terminal session, and a sub-agent Nier started only when its cost is kept.
pub const SLICES: &str = "\
WITH ran(session_id, engine) AS (SELECT session_id, MAX(engine) FROM workers WHERE session_id IS NOT NULL GROUP BY session_id), \
answered(session_id, model, id) AS (SELECT json_extract(body_json, '$.session_id'), json_extract(body_json, '$.model'), MAX(id) FROM events WHERE kind = 'usage' AND ts >= ?1 GROUP BY 1), \
used AS (\
  SELECT e.ts - e.ts % 600000 AS slot, tp.name AS topic, COALESCE(ran.engine, th.engine) AS engine, COALESCE(json_extract(e.body_json, '$.model'), '') AS model, \
         COALESCE(json_extract(e.body_json, '$.input'), 0) AS input, COALESCE(json_extract(e.body_json, '$.cache_write'), 0) AS cache_write, \
         COALESCE(json_extract(e.body_json, '$.cache_read'), 0) AS cache_read, COALESCE(json_extract(e.body_json, '$.output'), 0) AS output, 0 AS warm \
  FROM events e JOIN threads th ON th.id = e.thread_id JOIN topics tp ON tp.id = th.topic_id \
  LEFT JOIN ran ON ran.session_id = json_extract(e.body_json, '$.session_id') \
  WHERE e.kind = 'usage' AND e.ts >= ?1 \
  UNION ALL \
  SELECT f.slot, tp.name, CASE WHEN f.model LIKE 'plugin:%' THEN 'plugin' ELSE x.engine END, f.model, f.input, f.cache_write, f.cache_read, f.output, 0 \
  FROM file_usage f JOIN transcripts x ON x.id = f.transcript_id LEFT JOIN topics tp ON tp.id = x.topic_id AND x.state = 'linked' \
  WHERE f.slot >= ?1 AND (?3 = 0 OR x.origin = 'nier') \
  UNION ALL \
  SELECT e.ts - e.ts % 600000, tp.name, r.engine, COALESCE(json_extract(e.kind_json, '$.Usage.model'), ''), json_extract(e.kind_json, '$.Usage.input'), \
         json_extract(e.kind_json, '$.Usage.cache_write'), json_extract(e.kind_json, '$.Usage.cache_read'), json_extract(e.kind_json, '$.Usage.output'), 0 \
  FROM agent_runs r JOIN agent_run_events e ON e.run_id = r.id JOIN threads th ON th.id = r.thread_id JOIN topics tp ON tp.id = th.topic_id \
  WHERE (?3 = 0 OR r.session_id IN (SELECT session_id FROM engine_costs)) AND (r.ended IS NULL OR r.ended >= ?1) AND e.ts >= ?1 AND json_type(e.kind_json, '$.Usage') IS NOT NULL \
  UNION ALL \
  SELECT w.ts - w.ts % 600000, tp.name, COALESCE(ran.engine, th.engine), COALESCE(answered.model, ''), w.input, 0, w.cache_read, w.output, 1 \
  FROM warmups w JOIN threads th ON th.id = w.thread_id JOIN topics tp ON tp.id = w.topic_id \
  LEFT JOIN ran ON ran.session_id = w.session_id LEFT JOIN answered ON answered.session_id = w.session_id \
  WHERE w.ok = 1 AND w.ts >= ?1) \
SELECT slot, topic, model, SUM(input) AS input, SUM(cache_write) AS cache_write, SUM(cache_read) AS cache_read, SUM(output) AS output, warm \
FROM used WHERE engine = ?2 GROUP BY slot, topic, model, warm";

pub async fn since(pool: &Pool, engine: &str, since_ms: i64, nier_only: bool) -> Result<Vec<SliceRow>, DbError> {
    sqlx::query_as(SLICES).bind(since_ms).bind(engine).bind(nier_only).fetch_all(pool).await
}
