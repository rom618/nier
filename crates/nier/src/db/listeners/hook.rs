use super::super::{DbError, Pool};

/// The listener of this address while it listens: not off, its topic neither done nor archived, with a conversation open.
pub async fn listening(pool: &Pool, hook_id: &str) -> Result<Option<i64>, DbError> {
    sqlx::query_scalar(
        "SELECT l.id FROM listeners l JOIN threads own ON own.id = l.thread_id JOIN topics p ON p.id = own.topic_id \
         WHERE l.hook_id = ? AND l.off_by IS NULL AND p.state IN ('active', 'paused') \
         AND EXISTS (SELECT 1 FROM threads t WHERE t.topic_id = p.id AND t.archived = 0 AND t.state <> 'done')",
    )
    .bind(hook_id)
    .fetch_optional(pool)
    .await
}

/// Writes what became of the last call; without `always`, not within a second of the one written.
pub async fn note(pool: &Pool, id: i64, note: &str, now: i64, always: bool) -> Result<bool, DbError> {
    let done = sqlx::query("UPDATE listeners SET last_call = ?1, last_call_note = ?2 WHERE id = ?3 AND (?4 OR last_call IS NULL OR last_call <= ?1 - 1000)").bind(now).bind(note).bind(id).bind(always).execute(pool).await?;
    Ok(done.rows_affected() > 0)
}

/// Keeps what proved itself first, or what `replaces` it, unless the secret changed meanwhile; true when it is news.
pub async fn proved(pool: &Pool, id: i64, secret_no: i64, by: &str, replaces: bool) -> Result<bool, DbError> {
    let done = sqlx::query("UPDATE listeners SET proof_seen = ?1 WHERE id = ?2 AND secret_no = ?3 AND proof_seen IS NOT ?1 AND (proof_seen IS NULL OR ?4)").bind(by).bind(id).bind(secret_no).bind(replaces).execute(pool).await?;
    Ok(done.rows_affected() > 0)
}
