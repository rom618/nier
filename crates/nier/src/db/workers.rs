use super::warmups::CACHE_TTL_MS;
use super::{DbError, Pool};
use sqlx::FromRow;

#[derive(Clone, Debug, FromRow)]
pub struct WorkerRow {
    pub id: i64,
    pub thread_id: i64,
    pub engine: String,
    pub session_id: Option<String>,
    pub tmux_name: String,
    pub token_hash: String,
    pub state: String,
    pub started: i64,
    pub last_activity: i64,
}

macro_rules! worker_select {
    ($tail:literal) => {
        concat!("SELECT id, thread_id, engine, session_id, tmux_name, token_hash, state, started, last_activity FROM workers ", $tail)
    };
}

pub enum InsertOutcome {
    Inserted(i64),
    LiveWorkerExists,
}

pub async fn insert(pool: &Pool, thread_id: i64, engine: &str, token_hash: &str, now: i64) -> Result<InsertOutcome, DbError> {
    let res = sqlx::query("INSERT INTO workers (thread_id, engine, tmux_name, token_hash, state, started, last_activity) VALUES (?, ?, '', ?, 'starting', ?, ?)")
        .bind(thread_id)
        .bind(engine)
        .bind(token_hash)
        .bind(now)
        .bind(now)
        .execute(pool)
        .await;
    match res {
        Ok(r) => {
            let id = r.last_insert_rowid();
            sqlx::query("UPDATE workers SET tmux_name = ? WHERE id = ?").bind(crate::engine::multi::worker_name(engine, id)).bind(id).execute(pool).await?;
            Ok(InsertOutcome::Inserted(id))
        }
        Err(sqlx::Error::Database(e)) if e.is_unique_violation() => Ok(InsertOutcome::LiveWorkerExists),
        Err(e) => Err(e),
    }
}

pub async fn engine_of_session(pool: &Pool, session: &str) -> Result<Option<String>, DbError> {
    sqlx::query_scalar("SELECT engine FROM workers WHERE session_id = ? ORDER BY id DESC LIMIT 1").bind(session).fetch_optional(pool).await
}

pub async fn get(pool: &Pool, id: i64) -> Result<Option<WorkerRow>, DbError> {
    sqlx::query_as(worker_select!("WHERE id = ?")).bind(id).fetch_optional(pool).await
}

pub async fn live_for_thread(pool: &Pool, thread_id: i64) -> Result<Option<WorkerRow>, DbError> {
    sqlx::query_as(worker_select!("WHERE thread_id = ? AND state <> 'dead'")).bind(thread_id).fetch_optional(pool).await
}

pub async fn all_live(pool: &Pool) -> Result<Vec<WorkerRow>, DbError> {
    sqlx::query_as(worker_select!("WHERE state <> 'dead' ORDER BY id")).fetch_all(pool).await
}

pub async fn any_live_in_topic(pool: &Pool, topic_id: i64) -> Result<bool, DbError> {
    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM workers w JOIN threads t ON t.id = w.thread_id WHERE t.topic_id = ? AND w.state <> 'dead')").bind(topic_id).fetch_one(pool).await
}

pub async fn by_token_hash(pool: &Pool, hash: &str) -> Result<Option<WorkerRow>, DbError> {
    sqlx::query_as(worker_select!("WHERE token_hash = ? AND state <> 'dead'")).bind(hash).fetch_optional(pool).await
}

/// The conversation a token was made for, whether its worker is still alive or not.
pub async fn thread_of_token(pool: &Pool, hash: &str) -> Result<Option<i64>, DbError> {
    sqlx::query_scalar("SELECT thread_id FROM workers WHERE token_hash = ? ORDER BY id DESC LIMIT 1").bind(hash).fetch_optional(pool).await
}

pub async fn sessions_for_thread(pool: &Pool, thread_id: i64) -> Result<Vec<String>, DbError> {
    sqlx::query_scalar("SELECT session_id FROM workers WHERE thread_id = ? AND session_id IS NOT NULL ORDER BY id DESC").bind(thread_id).fetch_all(pool).await
}

pub async fn latest_id(pool: &Pool, thread_id: i64) -> Result<Option<i64>, DbError> {
    sqlx::query_scalar("SELECT max(id) FROM workers WHERE thread_id = ?").bind(thread_id).fetch_one(pool).await
}

pub async fn latest_sessions(pool: &Pool) -> Result<Vec<(i64, String)>, DbError> {
    sqlx::query_as("SELECT w.thread_id, w.session_id FROM workers w JOIN threads t ON t.id = w.thread_id JOIN topics p ON p.id = t.topic_id WHERE w.session_id IS NOT NULL AND p.state <> 'archived' AND w.id = (SELECT max(x.id) FROM workers x WHERE x.thread_id = w.thread_id AND x.session_id IS NOT NULL)").fetch_all(pool).await
}

pub async fn session_start(pool: &Pool, thread_id: i64) -> Result<Option<i64>, DbError> {
    sqlx::query_scalar(
        "SELECT COALESCE((SELECT MIN(started) FROM workers WHERE thread_id = ? AND session_id = (SELECT session_id FROM workers WHERE thread_id = ? ORDER BY started DESC, id DESC LIMIT 1)), (SELECT MAX(started) FROM workers WHERE thread_id = ?))",
    )
    .bind(thread_id)
    .bind(thread_id)
    .bind(thread_id)
    .fetch_one(pool)
    .await
}

/// When the oldest session that may go on without a new start message began: held by a live worker, used recently enough
/// for a message to resume it, or left by the last swap of its conversation, which "Resume full context" offers at any age.
pub async fn oldest_open_session(pool: &Pool, now: i64) -> Result<Option<i64>, DbError> {
    sqlx::query_scalar(
        "SELECT MIN(COALESCE((SELECT MIN(x.started) FROM workers x WHERE x.thread_id = w.thread_id AND x.session_id = w.session_id), w.started)) FROM workers w
         WHERE w.state <> 'dead' OR w.last_activity > ?1
         OR EXISTS (SELECT 1 FROM warmups u WHERE u.session_id = w.session_id AND u.ok = 1 AND u.ts > ?1)
         OR w.session_id IN (
             SELECT json_extract(s.body_json, '$.session_id') FROM events s
             WHERE s.kind = 'marker' AND s.transcript_id IS NULL AND s.internal = 0 AND s.rewound_at IS NULL AND json_extract(s.body_json, '$.kind') = 'swap'
             AND NOT EXISTS (SELECT 1 FROM events r WHERE r.thread_id = s.thread_id AND r.seq > s.seq AND r.kind = 'marker' AND (
                 (r.transcript_id IS NULL AND r.internal = 0 AND r.rewound_at IS NULL AND json_extract(r.body_json, '$.kind') IN ('swap', 'clear', 'rewind'))
                 OR (r.internal = 1 AND json_extract(r.body_json, '$.kind') = 'moved'))))",
    )
    .bind(now - CACHE_TTL_MS)
    .fetch_one(pool)
    .await
}

pub async fn last_with_session(pool: &Pool, thread_id: i64) -> Result<Option<WorkerRow>, DbError> {
    sqlx::query_as(worker_select!("WHERE thread_id = ? AND session_id IS NOT NULL ORDER BY id DESC LIMIT 1")).bind(thread_id).fetch_optional(pool).await
}

pub async fn count_for_thread(pool: &Pool, thread_id: i64) -> Result<i64, DbError> {
    sqlx::query_scalar("SELECT count(*) FROM workers WHERE thread_id = ?").bind(thread_id).fetch_one(pool).await
}

pub async fn set_state(pool: &Pool, id: i64, state: &str) -> Result<(), DbError> {
    sqlx::query("UPDATE workers SET state = ? WHERE id = ?").bind(state).bind(id).execute(pool).await?;
    Ok(())
}

pub async fn set_session(pool: &Pool, id: i64, session_id: &str) -> Result<(), DbError> {
    sqlx::query("UPDATE workers SET session_id = ? WHERE id = ?").bind(session_id).bind(id).execute(pool).await?;
    Ok(())
}

pub async fn touch(pool: &Pool, id: i64, now: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE workers SET last_activity = ? WHERE id = ?").bind(now).bind(id).execute(pool).await?;
    Ok(())
}

pub async fn last_model_call(pool: &Pool, thread_id: i64) -> Result<Option<i64>, DbError> {
    sqlx::query_scalar("SELECT ts FROM events WHERE thread_id = ? AND kind = 'usage' AND transcript_id IS NULL ORDER BY seq DESC LIMIT 1").bind(thread_id).fetch_optional(pool).await
}

/// The transcript line uuid of the newest stored event of the thread that came from a transcript.
pub async fn last_transcript_uuid(pool: &Pool, thread_id: i64) -> Result<Option<String>, DbError> {
    let uuid: Option<String> = sqlx::query_scalar("SELECT source_uuid FROM events WHERE thread_id = ? AND transcript_id IS NULL AND source_uuid IS NOT NULL AND source_uuid NOT LIKE 'usage:%' ORDER BY id DESC LIMIT 1").bind(thread_id).fetch_optional(pool).await?;
    Ok(uuid.map(|u| u.split([':', '#']).next().unwrap_or_default().to_string()))
}
