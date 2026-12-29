use super::{DbError, Pool};

/// The notes kept for a topic that none of its conversations has read: never sent, or sent with a message since taken back.
pub async fn due(pool: &Pool, topic_id: i64) -> Result<Vec<i64>, DbError> {
    sqlx::query_scalar(
        "SELECT id FROM items WHERE kind = 'route' AND what = 'note' AND state = 'closed' AND json_extract(result_json, '$.topic_id') = ?
           AND NOT EXISTS (SELECT 1 FROM events e WHERE e.id = json_extract(items.result_json, '$.event_id') AND e.internal = 0 AND e.rewound_at IS NULL) ORDER BY id",
    )
    .bind(topic_id)
    .fetch_all(pool)
    .await
}

pub async fn set_delivered(pool: &Pool, item_id: i64, event_id: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE items SET result_json = json_set(result_json, '$.event_id', ?) WHERE id = ?").bind(event_id).bind(item_id).execute(pool).await?;
    Ok(())
}

pub async fn set_body(pool: &Pool, item_id: i64, body: &str) -> Result<(), DbError> {
    sqlx::query("UPDATE items SET body = ? WHERE id = ?").bind(body).bind(item_id).execute(pool).await?;
    Ok(())
}
