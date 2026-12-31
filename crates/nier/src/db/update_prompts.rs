use super::{DbError, Pool};
use sqlx::FromRow;

#[derive(Clone, Debug, FromRow)]
pub struct PromptRow {
    pub id: String,
    pub title: String,
    pub state: String,
    pub seen: i64,
    pub found: i64,
    pub thread_id: Option<i64>,
    pub item_id: Option<i64>,
    pub words: Option<String>,
}

pub async fn all(pool: &Pool) -> Result<Vec<PromptRow>, DbError> {
    sqlx::query_as("SELECT id, title, state, seen, found, thread_id, item_id, words FROM update_prompts ORDER BY seen, id").fetch_all(pool).await
}

pub async fn insert(pool: &Pool, id: &str, title: &str, state: &str, seen: i64, found: i64) -> Result<(), DbError> {
    sqlx::query("INSERT INTO update_prompts (id, title, state, seen, found) VALUES (?, ?, ?, ?, ?)").bind(id).bind(title).bind(state).bind(seen).bind(found).execute(pool).await?;
    Ok(())
}

pub async fn set_state(pool: &Pool, id: &str, state: &str) -> Result<(), DbError> {
    sqlx::query("UPDATE update_prompts SET state = ? WHERE id = ?").bind(state).bind(id).execute(pool).await?;
    Ok(())
}

pub async fn get(pool: &Pool, id: &str) -> Result<Option<PromptRow>, DbError> {
    sqlx::query_as("SELECT id, title, state, seen, found, thread_id, item_id, words FROM update_prompts WHERE id = ?").bind(id).fetch_optional(pool).await
}

/// From one state to another, or nothing when it is no longer in the first; words given replace the ones kept.
pub async fn move_state(pool: &Pool, id: &str, from: &str, to: &str, words: Option<&str>) -> Result<bool, DbError> {
    let r = sqlx::query("UPDATE update_prompts SET state = ?1, words = CASE WHEN ?2 IS NULL THEN words ELSE nullif(?2, '') END WHERE id = ?3 AND state = ?4").bind(to).bind(words).bind(id).bind(from).execute(pool).await?;
    Ok(r.rows_affected() == 1)
}

pub async fn set_card(pool: &Pool, id: &str, thread_id: i64, item_id: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE update_prompts SET thread_id = ?, item_id = ? WHERE id = ?").bind(thread_id).bind(item_id).bind(id).execute(pool).await?;
    Ok(())
}

pub async fn has_message(pool: &Pool, thread_id: i64) -> Result<bool, DbError> {
    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM events WHERE thread_id = ? AND kind IN ('user_text', 'assistant_text', 'button'))").bind(thread_id).fetch_one(pool).await
}
