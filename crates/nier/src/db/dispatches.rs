use super::{DbError, Pool};
use sqlx::FromRow;

/// The message events route cards sent, newest first.
pub async fn sent(pool: &Pool, limit: i64) -> Result<Vec<i64>, DbError> {
    sqlx::query_scalar("SELECT json_extract(result_json, '$.event_id') FROM items WHERE kind = 'route' AND what IS NOT 'note' AND state = 'closed' AND json_extract(result_json, '$.event_id') IS NOT NULL ORDER BY updated DESC, id DESC LIMIT ?")
        .bind(limit)
        .fetch_all(pool)
        .await
}

#[derive(FromRow)]
pub struct Turn {
    /// A later message of the person opened another turn.
    pub closed: bool,
    pub answer: Option<String>,
    /// The last thing the engine reported of the turn.
    pub last_ts: i64,
    pub interrupted: bool,
}

/// The turn that got the message of `seq`.
/// No turn end is recorded: a message that follows an answer or an interrupt opens a new turn, one that follows a tool call does not.
pub async fn turn_of(pool: &Pool, thread_id: i64, seq: i64, interrupted: &str) -> Result<Turn, DbError> {
    sqlx::query_as(
        "WITH said AS (SELECT seq, ts, kind, body_json, LAG(kind) OVER (ORDER BY seq) AS before FROM events
              WHERE thread_id = ?1 AND seq >= ?2 AND internal = 0 AND rewound_at IS NULL
                AND (kind IN ('user_text', 'assistant_text', 'tool_call', 'tool_result') OR (kind = 'notice' AND instr(json_extract(body_json, '$.text'), ?3) = 1))),
          closing(seq) AS (SELECT MIN(seq) FROM said WHERE kind = 'user_text' AND before IN ('assistant_text', 'notice')),
          turn AS (SELECT * FROM said WHERE seq < COALESCE((SELECT seq FROM closing), 9223372036854775807))
         SELECT (SELECT seq FROM closing) IS NOT NULL AS closed,
                (SELECT json_extract(body_json, '$.text') FROM turn WHERE kind = 'assistant_text' ORDER BY seq DESC LIMIT 1) AS answer,
                (SELECT MAX(ts) FROM turn) AS last_ts,
                EXISTS (SELECT 1 FROM turn WHERE kind = 'notice') AS interrupted",
    )
    .bind(thread_id)
    .bind(seq)
    .bind(interrupted)
    .fetch_one(pool)
    .await
}

/// When the newest thing the thread waits for the person on was asked.
pub async fn waiting_since(pool: &Pool, thread_id: i64) -> Result<Option<i64>, DbError> {
    sqlx::query_scalar("SELECT MAX(created) FROM (SELECT created FROM pending WHERE thread_id = ?1 AND answered IS NULL UNION ALL SELECT created FROM items WHERE thread_id = ?1 AND blocking = 1 AND state IN ('open', 'selected'))")
        .bind(thread_id)
        .fetch_one(pool)
        .await
}

/// When the person last had one of the topic's conversations in front of them.
pub async fn visited(pool: &Pool, topic_id: i64) -> Result<Option<i64>, DbError> {
    sqlx::query_scalar("SELECT MAX(read_at) FROM threads WHERE topic_id = ?").bind(topic_id).fetch_one(pool).await
}
