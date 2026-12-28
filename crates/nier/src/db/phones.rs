use super::{DbError, Pool};
use serde::Serialize;
use sqlx::FromRow;
use utoipa::ToSchema;

#[derive(Clone, Debug, FromRow, Serialize, ToSchema)]
pub struct PhoneRow {
    pub id: i64,
    pub name: String,
    pub created: i64,
    pub last_seen: i64,
    pub refused_at: Option<i64>,
    pub refused_from: Option<String>,
}

#[derive(FromRow)]
pub struct PhoneKey {
    pub id: i64,
    pub rights: String,
}

#[derive(FromRow)]
pub struct PhoneDevice {
    pub addresses: String,
    pub last_seen: i64,
}

pub async fn insert(pool: &Pool, name: &str, key_hash: &str, rights: &str, addresses: &str, now: i64) -> Result<(), DbError> {
    sqlx::query("INSERT INTO phones (name, key_hash, rights, addresses, created, last_seen) VALUES (?, ?, ?, ?, ?, ?)").bind(name).bind(key_hash).bind(rights).bind(addresses).bind(now).bind(now).execute(pool).await?;
    Ok(())
}

pub async fn by_key(pool: &Pool, key_hash: &str, seen_since: i64) -> Result<Option<PhoneKey>, DbError> {
    sqlx::query_as("SELECT id, rights FROM phones WHERE key_hash = ? AND last_seen >= ?").bind(key_hash).bind(seen_since).fetch_optional(pool).await
}

pub async fn device(pool: &Pool, id: i64) -> Result<Option<PhoneDevice>, DbError> {
    sqlx::query_as("SELECT addresses, last_seen FROM phones WHERE id = ?").bind(id).fetch_optional(pool).await
}

pub async fn refused(pool: &Pool, id: i64, from: Option<&str>, now: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE phones SET refused_at = ?, refused_from = ? WHERE id = ?").bind(now).bind(from).bind(id).execute(pool).await?;
    Ok(())
}

pub async fn list(pool: &Pool, seen_since: i64) -> Result<Vec<PhoneRow>, DbError> {
    sqlx::query_as("SELECT id, name, created, last_seen, refused_at, refused_from FROM phones WHERE last_seen >= ? ORDER BY id").bind(seen_since).fetch_all(pool).await
}

pub async fn exists(pool: &Pool, id: i64) -> Result<bool, DbError> {
    Ok(sqlx::query_scalar::<_, i64>("SELECT count(*) FROM phones WHERE id = ?").bind(id).fetch_one(pool).await? > 0)
}

pub async fn touch(pool: &Pool, id: i64, now: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE phones SET last_seen = ? WHERE id = ?").bind(now).bind(id).execute(pool).await?;
    Ok(())
}

pub async fn delete(pool: &Pool, id: i64) -> Result<bool, DbError> {
    Ok(sqlx::query("DELETE FROM phones WHERE id = ?").bind(id).execute(pool).await?.rows_affected() == 1)
}
