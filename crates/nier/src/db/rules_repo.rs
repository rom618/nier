use super::{DbError, Pool};
use sqlx::FromRow;

#[derive(Clone, Debug, PartialEq, FromRow)]
pub struct RepoRow {
    pub address: String,
    pub content: Option<String>,
    pub read_at: Option<i64>,
    pub error: Option<String>,
}

pub async fn get(pool: &Pool) -> Result<Option<RepoRow>, DbError> {
    sqlx::query_as("SELECT address, content, read_at, error FROM rules_repo WHERE id = 1").fetch_optional(pool).await
}

pub async fn put(pool: &Pool, row: &RepoRow) -> Result<(), DbError> {
    sqlx::query("INSERT INTO rules_repo (id, address, content, read_at, error) VALUES (1, ?, ?, ?, ?) ON CONFLICT (id) DO UPDATE SET address = excluded.address, content = excluded.content, read_at = excluded.read_at, error = excluded.error")
        .bind(&row.address)
        .bind(&row.content)
        .bind(row.read_at)
        .bind(&row.error)
        .execute(pool)
        .await?;
    Ok(())
}

/// Writes what was read of an address, only while it is still the one plugged in.
pub async fn update(pool: &Pool, row: &RepoRow) -> Result<(), DbError> {
    sqlx::query("UPDATE rules_repo SET content = ?, read_at = ?, error = ? WHERE id = 1 AND address = ?").bind(&row.content).bind(row.read_at).bind(&row.error).bind(&row.address).execute(pool).await?;
    Ok(())
}

pub async fn delete(pool: &Pool) -> Result<(), DbError> {
    sqlx::query("DELETE FROM rules_repo").execute(pool).await?;
    Ok(())
}
