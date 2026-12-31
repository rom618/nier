use super::{DbError, Pool};
use sqlx::FromRow;

pub const CACHE_TTL_MS: i64 = 60 * 60 * 1000;

#[derive(Clone, Debug, FromRow, serde::Serialize, utoipa::ToSchema)]
pub struct WarmupRow {
    pub id: i64,
    pub thread_id: i64,
    pub topic_id: i64,
    pub session_id: String,
    pub ts: i64,
    pub ok: bool,
    pub cache_read: i64,
    pub input: i64,
    pub output: i64,
    pub reason: Option<String>,
}

pub struct NewWarmup<'a> {
    pub thread_id: i64,
    pub topic_id: i64,
    pub session_id: &'a str,
    pub ts: i64,
    pub ok: bool,
    pub cache_read: i64,
    pub input: i64,
    pub output: i64,
    pub reason: Option<&'a str>,
}

pub async fn insert(pool: &Pool, w: &NewWarmup<'_>) -> Result<(), DbError> {
    sqlx::query("INSERT INTO warmups (thread_id, topic_id, session_id, ts, ok, cache_read, input, output, reason) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)")
        .bind(w.thread_id)
        .bind(w.topic_id)
        .bind(w.session_id)
        .bind(w.ts)
        .bind(w.ok)
        .bind(w.cache_read)
        .bind(w.input)
        .bind(w.output)
        .bind(w.reason)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn for_thread(pool: &Pool, thread_id: i64, limit: i64) -> Result<Vec<WarmupRow>, DbError> {
    sqlx::query_as("SELECT id, thread_id, topic_id, session_id, ts, ok, cache_read, input, output, reason FROM warmups WHERE thread_id = ? ORDER BY id DESC LIMIT ?").bind(thread_id).bind(limit).fetch_all(pool).await
}

pub async fn last_ts(pool: &Pool, thread_id: i64) -> Result<Option<i64>, DbError> {
    sqlx::query_scalar("SELECT MAX(ts) FROM warmups WHERE thread_id = ? AND ok = 1").bind(thread_id).fetch_one(pool).await
}

pub async fn last_ok_ts_of_session(pool: &Pool, session: &str) -> Result<Option<i64>, DbError> {
    sqlx::query_scalar("SELECT MAX(ts) FROM warmups WHERE session_id = ? AND ok = 1").bind(session).fetch_one(pool).await
}

/// (input, cache write, cache read, output) of the turns `engine` ran since `from`.
pub async fn turn_tokens_since(pool: &Pool, engine: &str, from: i64) -> Result<(i64, i64, i64, i64), DbError> {
    sqlx::query_as(
        "SELECT COALESCE(SUM(json_extract(e.body_json, '$.input')), 0), COALESCE(SUM(json_extract(e.body_json, '$.cache_write')), 0),
                COALESCE(SUM(json_extract(e.body_json, '$.cache_read')), 0), COALESCE(SUM(json_extract(e.body_json, '$.output')), 0)
         FROM events e CROSS JOIN threads t ON t.id = e.thread_id
         WHERE e.kind = 'usage' AND e.ts >= ? AND t.engine = ?",
    )
    .bind(from)
    .bind(engine)
    .fetch_one(pool)
    .await
}

/// (input, cache write, cache read, output) of the warm-ups since `from`; a warm-up writes nothing.
pub async fn warmup_tokens_since(pool: &Pool, from: i64) -> Result<(i64, i64, i64, i64), DbError> {
    sqlx::query_as("SELECT COALESCE(SUM(input), 0), 0, COALESCE(SUM(cache_read), 0), COALESCE(SUM(output), 0) FROM warmups WHERE ts >= ?").bind(from).fetch_one(pool).await
}

#[derive(Debug, FromRow)]
pub struct TokenSums {
    pub session_id: String,
    pub topic_id: i64,
    pub input: i64,
    pub cache_write: i64,
    pub cache_read: i64,
    pub output: i64,
}

pub async fn real_usage_by_session(pool: &Pool) -> Result<Vec<TokenSums>, DbError> {
    sqlx::query_as(
        "WITH used(session_id, topic_id, input, cache_write, cache_read, output) AS (
           SELECT json_extract(e.body_json, '$.session_id'), t.topic_id, json_extract(e.body_json, '$.input'), json_extract(e.body_json, '$.cache_write'),
                  json_extract(e.body_json, '$.cache_read'), json_extract(e.body_json, '$.output')
           FROM events e JOIN threads t ON t.id = e.thread_id
           WHERE e.kind = 'usage' AND json_extract(e.body_json, '$.session_id') IS NOT NULL
           UNION ALL
           SELECT r.session_id, t.topic_id, json_extract(e.kind_json, '$.Usage.input'), json_extract(e.kind_json, '$.Usage.cache_write'),
                  json_extract(e.kind_json, '$.Usage.cache_read'), json_extract(e.kind_json, '$.Usage.output')
           FROM agent_runs r JOIN agent_run_events e ON e.run_id = r.id JOIN threads t ON t.id = r.thread_id
           WHERE r.session_id IS NOT NULL AND json_type(e.kind_json, '$.Usage') IS NOT NULL)
         SELECT session_id, topic_id, COALESCE(SUM(input), 0) AS input, COALESCE(SUM(cache_write), 0) AS cache_write,
                COALESCE(SUM(cache_read), 0) AS cache_read, COALESCE(SUM(output), 0) AS output
         FROM used GROUP BY session_id, topic_id",
    )
    .fetch_all(pool)
    .await
}

pub async fn warm_usage_by_session(pool: &Pool) -> Result<Vec<TokenSums>, DbError> {
    sqlx::query_as("SELECT session_id, topic_id, COALESCE(SUM(input), 0) AS input, 0 AS cache_write, COALESCE(SUM(cache_read), 0) AS cache_read, COALESCE(SUM(output), 0) AS output FROM warmups WHERE ok = 1 GROUP BY session_id, topic_id").fetch_all(pool).await
}

#[derive(Debug, FromRow)]
pub struct DayTokens {
    pub topic: String,
    pub engine: String,
    pub model: String,
    pub day: i64,
    pub in_week: bool,
    pub tokens: i64,
    pub cache_read: i64,
}

/// The engine is the one that ran the session, else the thread's; `?1` since, `?2` one topic or NULL, `?3` and `?4` the start of Claude's week and of the others'.
pub const TOKENS_BY_DAY: &str = "\
WITH ran(session_id, engine) AS (SELECT session_id, MAX(engine) FROM workers WHERE session_id IS NOT NULL GROUP BY session_id), \
used AS (\
  SELECT tp.name AS topic, COALESCE(ran.engine, th.engine) AS engine, COALESCE(json_extract(e.body_json, '$.model'), '') AS model, e.ts AS ts, \
         COALESCE(json_extract(e.body_json, '$.input'), 0) + COALESCE(json_extract(e.body_json, '$.cache_write'), 0) + COALESCE(json_extract(e.body_json, '$.output'), 0) AS tokens, \
         COALESCE(json_extract(e.body_json, '$.cache_read'), 0) AS cache_read \
  FROM events e JOIN threads th ON th.id = e.thread_id JOIN topics tp ON tp.id = th.topic_id \
  LEFT JOIN ran ON ran.session_id = json_extract(e.body_json, '$.session_id') \
  WHERE e.kind = 'usage' AND e.ts >= ?1 AND (?2 IS NULL OR th.topic_id = ?2) \
  UNION ALL \
  SELECT tp.name, r.engine, json_extract(e.kind_json, '$.Usage.model'), e.ts, \
         json_extract(e.kind_json, '$.Usage.input') + json_extract(e.kind_json, '$.Usage.cache_write') + json_extract(e.kind_json, '$.Usage.output'), \
         json_extract(e.kind_json, '$.Usage.cache_read') \
  FROM agent_runs r JOIN agent_run_events e ON e.run_id = r.id JOIN threads th ON th.id = r.thread_id JOIN topics tp ON tp.id = th.topic_id \
  WHERE (r.ended IS NULL OR r.ended >= ?1) AND e.ts >= ?1 AND (?2 IS NULL OR th.topic_id = ?2) AND json_type(e.kind_json, '$.Usage') IS NOT NULL \
  UNION ALL \
  SELECT tp.name, CASE WHEN f.model LIKE 'plugin:%' THEN 'plugin' ELSE x.engine END, f.model, f.slot, f.input + f.cache_write + f.output, f.cache_read \
  FROM file_usage f CROSS JOIN transcripts x ON x.id = f.transcript_id CROSS JOIN topics tp ON tp.id = x.topic_id \
  WHERE f.slot >= ?1 AND x.agent_id <> '' AND x.origin = 'nier' AND (?2 IS NULL OR x.topic_id = ?2)) \
SELECT topic, engine, model, CAST(strftime('%s', ts / 1000, 'unixepoch', 'localtime', 'start of day', 'utc') AS INTEGER) * 1000 AS day, \
       ts >= CASE engine WHEN 'claude-code' THEN ?3 ELSE ?4 END AS in_week, SUM(tokens) AS tokens, SUM(cache_read) AS cache_read \
FROM used GROUP BY topic, engine, model, day, in_week";

pub async fn tokens_by_day(pool: &Pool, since_ms: i64, topic_id: Option<i64>, claude_week_ms: i64, week_ms: i64) -> Result<Vec<DayTokens>, DbError> {
    sqlx::query_as(TOKENS_BY_DAY).bind(since_ms).bind(topic_id).bind(claude_week_ms).bind(week_ms).fetch_all(pool).await
}

pub async fn sessions_by_topic(pool: &Pool, since_ms: i64) -> Result<Vec<(i64, String)>, DbError> {
    sqlx::query_as(
        "SELECT t.topic_id, w.session_id FROM workers w JOIN threads t ON t.id = w.thread_id WHERE w.session_id IS NOT NULL AND w.last_activity >= ? \
         UNION SELECT topic_id, session_id FROM warmups WHERE ts >= ? \
         UNION SELECT t.topic_id, r.session_id FROM agent_runs r JOIN threads t ON t.id = r.thread_id WHERE r.session_id IS NOT NULL AND COALESCE(r.ended, r.started) >= ? \
         UNION SELECT topic_id, session_id FROM transcripts WHERE topic_id IS NOT NULL AND state = 'linked' AND agent_id = '' AND (ended IS NULL OR ended >= ?)",
    )
    .bind(since_ms)
    .bind(since_ms)
    .bind(since_ms)
    .bind(since_ms)
    .fetch_all(pool)
    .await
}
