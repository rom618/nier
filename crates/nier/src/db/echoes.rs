//! Delivered messages the engine never wrote back in its own file, and what was tried to repair them.

use super::{DbError, Pool};

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct MissingEcho {
    pub id: i64,
    pub text: String,
    pub repair: Option<String>,
    pub repair_at: Option<i64>,
}

pub async fn missing_echo(pool: &Pool, thread_id: i64, older_than_ts: i64) -> Result<Vec<MissingEcho>, DbError> {
    sqlx::query_as(
        "SELECT id, COALESCE(json_extract(body_json, '$.sent_text'), json_extract(body_json, '$.text'), '') AS text, json_extract(body_json, '$.repair') AS repair, json_extract(body_json, '$.repair_at') AS repair_at
         FROM events WHERE thread_id = ? AND transcript_id IS NULL AND kind = 'user_text' AND internal = 0 AND rewound_at IS NULL AND source_uuid IS NULL AND COALESCE(json_extract(body_json, '$.delivery'), 'delivered') = 'delivered'
         AND json_extract(body_json, '$.echo_lost') IS NULL AND ts < ? ORDER BY seq",
    )
    .bind(thread_id)
    .bind(older_than_ts)
    .fetch_all(pool)
    .await
}

pub async fn set_repair(pool: &Pool, id: i64, repair: &str, at: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE events SET body_json = json_set(body_json, '$.repair', ?, '$.repair_at', ?) WHERE id = ?").bind(repair).bind(at).bind(id).execute(pool).await?;
    Ok(())
}

pub async fn clear_repair(pool: &Pool, id: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE events SET body_json = json_remove(body_json, '$.repair', '$.repair_at') WHERE id = ?").bind(id).execute(pool).await?;
    Ok(())
}

pub async fn mark_echo_lost(pool: &Pool, from_ts: i64, to_ts: i64) -> Result<u64, DbError> {
    let done = sqlx::query("UPDATE events SET body_json = json_set(body_json, '$.echo_lost', 'disk full') WHERE transcript_id IS NULL AND kind = 'user_text' AND internal = 0 AND rewound_at IS NULL AND source_uuid IS NULL AND COALESCE(json_extract(body_json, '$.delivery'), 'delivered') = 'delivered' AND ts >= ? AND ts <= ?")
        .bind(from_ts)
        .bind(to_ts)
        .execute(pool)
        .await?;
    Ok(done.rows_affected())
}

pub async fn delivered_unechoed(pool: &Pool, thread_id: i64, before_ts: i64) -> Result<Vec<i64>, DbError> {
    sqlx::query_scalar("SELECT id FROM events WHERE thread_id = ? AND transcript_id IS NULL AND kind = 'user_text' AND internal = 0 AND rewound_at IS NULL AND source_uuid IS NULL AND json_extract(body_json, '$.delivery') = 'delivered' AND ts < ? ORDER BY seq")
        .bind(thread_id)
        .bind(before_ts)
        .fetch_all(pool)
        .await
}
