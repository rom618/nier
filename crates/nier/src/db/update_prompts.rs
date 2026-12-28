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
