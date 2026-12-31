use super::super::{DbError, Pool};

/// The listeners whose check is due.
pub async fn due(pool: &Pool, now: i64) -> Result<Vec<i64>, DbError> {
    sqlx::query_scalar("SELECT id FROM listeners WHERE next_check IS NOT NULL AND next_check <= ? AND off_by IS NULL ORDER BY next_check").bind(now).fetch_all(pool).await
}

/// A good check; `seen` none keeps what was seen. Nothing is written once the listener is off or watches something else.
pub async fn good(pool: &Pool, id: i64, target: &str, seen: Option<&str>, at: i64, next: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE listeners SET seen = COALESCE(?, seen), fails = 0, last_error = NULL, last_check = ?, last_good = ?, next_check = ? WHERE id = ? AND off_by IS NULL AND target = ?")
        .bind(seen)
        .bind(at)
        .bind(at)
        .bind(next)
        .bind(id)
        .bind(target)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn failed(pool: &Pool, id: i64, target: &str, error: &str, at: i64, next: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE listeners SET fails = fails + 1, last_error = ?, last_check = ?, next_check = ? WHERE id = ? AND off_by IS NULL AND target = ?")
        .bind(error)
        .bind(at)
        .bind(next)
        .bind(id)
        .bind(target)
        .execute(pool)
        .await?;
    Ok(())
}
