use super::{DbError, Pool};

pub async fn topic_of(pool: &Pool, role: &str) -> Result<Option<i64>, DbError> {
    sqlx::query_scalar("SELECT topic_id FROM topic_roles WHERE role = ?").bind(role).fetch_optional(pool).await
}

pub async fn role_of(pool: &Pool, topic_id: i64) -> Result<Option<String>, DbError> {
    sqlx::query_scalar("SELECT role FROM topic_roles WHERE topic_id = ?").bind(topic_id).fetch_optional(pool).await
}

pub async fn set(pool: &Pool, role: &str, topic_id: i64) -> Result<(), DbError> {
    sqlx::query("INSERT INTO topic_roles (role, topic_id) VALUES (?, ?)").bind(role).bind(topic_id).execute(pool).await?;
    Ok(())
}
