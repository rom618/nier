//! What the conversation already holds of the person's answers.
use super::{DbError, Pool};

/// The last message the agent got, leaving out the entries that hold these items.
pub async fn last_given_ts(pool: &Pool, thread_id: i64, item_ids: &[i64]) -> Result<Option<i64>, DbError> {
    let ids = serde_json::json!(item_ids).to_string();
    sqlx::query_scalar(
        "SELECT MAX(ts) FROM events e WHERE thread_id = ? AND transcript_id IS NULL AND internal = 0 AND rewound_at IS NULL AND kind IN ('user_text', 'results') AND COALESCE(json_extract(body_json, '$.delivery'), '') NOT IN ('queued', 'failed') \
         AND NOT EXISTS (SELECT 1 FROM json_each(e.body_json, '$.items') i WHERE json_extract(i.value, '$.id') IN (SELECT value FROM json_each(?)))",
    )
    .bind(thread_id)
    .bind(ids)
    .fetch_one(pool)
    .await
}

/// The entry of the conversation written for an answer since it was given.
#[derive(sqlx::FromRow)]
pub struct AnswerEntry {
    pub id: i64,
    /// Sent by itself, not carried by a message the person typed.
    pub alone: bool,
    /// The agent's own record holds it.
    pub echoed: bool,
    pub items: i64,
}

pub async fn answer_entry(pool: &Pool, thread_id: i64, item_id: i64, since: i64) -> Result<Option<AnswerEntry>, DbError> {
    sqlx::query_as(
        "SELECT e.id, json_extract(e.body_json, '$.sent_text') IS NOT NULL AS alone, \
         CASE WHEN json_extract(e.body_json, '$.sent_text') IS NOT NULL THEN e.source_uuid IS NOT NULL \
         ELSE COALESCE((SELECT u.source_uuid IS NOT NULL FROM events u WHERE u.thread_id = e.thread_id AND u.id > e.id AND u.kind = 'user_text' ORDER BY u.id LIMIT 1), 0) END AS echoed, \
         (SELECT count(*) FROM json_each(e.body_json, '$.items')) AS items \
         FROM events e WHERE e.thread_id = ?1 AND e.kind = 'results' AND e.transcript_id IS NULL AND e.rewound_at IS NULL AND e.ts >= ?3 \
         AND EXISTS (SELECT 1 FROM json_each(e.body_json, '$.items') i WHERE json_extract(i.value, '$.id') = ?2) ORDER BY e.id DESC LIMIT 1",
    )
    .bind(thread_id)
    .bind(item_id)
    .bind(since)
    .fetch_optional(pool)
    .await
}

/// The items whose answers a typed message was written with: those of the entry stored just before it.
pub async fn carried_by(pool: &Pool, thread_id: i64, event_id: i64) -> Result<Vec<i64>, DbError> {
    sqlx::query_scalar(
        "SELECT json_extract(i.value, '$.id') FROM json_each((SELECT body_json FROM events WHERE thread_id = ? AND id < ? AND kind = 'results' AND rewound_at IS NULL AND json_extract(body_json, '$.sent_text') IS NULL ORDER BY id DESC LIMIT 1), '$.items') i",
    )
    .bind(thread_id)
    .bind(event_id)
    .fetch_all(pool)
    .await
}
