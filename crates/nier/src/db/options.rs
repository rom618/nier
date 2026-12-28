use super::{DbError, Pool};
use sqlx::FromRow;

#[derive(Clone, Debug, PartialEq, FromRow)]
pub struct OptionRow {
    pub id: String,
    pub shown: bool,
    pub ticked: Option<bool>,
    pub value: Option<String>,
}

pub async fn list(pool: &Pool, grp: &str) -> Result<Vec<OptionRow>, DbError> {
    sqlx::query_as("SELECT id, shown, ticked, value FROM options WHERE grp = ? ORDER BY id").bind(grp).fetch_all(pool).await
}

/// Marks the option as shown; a `None` keeps what was saved.
pub async fn save(pool: &Pool, grp: &str, id: &str, ticked: Option<bool>, value: Option<&str>) -> Result<(), DbError> {
    sqlx::query("INSERT INTO options (grp, id, shown, ticked, value) VALUES (?, ?, 1, ?, ?) ON CONFLICT (grp, id) DO UPDATE SET shown = 1, ticked = COALESCE(excluded.ticked, ticked), value = COALESCE(excluded.value, value)")
        .bind(grp)
        .bind(id)
        .bind(ticked)
        .bind(value)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn existing_install(pool: &Pool) -> Result<bool, DbError> {
    sqlx::query_scalar("SELECT value = 'existing' FROM options WHERE grp = '_install' AND id = 'state'").fetch_one(pool).await
}
