use crate::db::{DbError, Pool};

pub async fn add(pool: &Pool, pid: u32, born: u64) -> Result<(), DbError> {
    sqlx::query("INSERT OR REPLACE INTO listener_processes (pid, born) VALUES (?, ?)").bind(pid).bind(born as i64).execute(pool).await?;
    Ok(())
}

pub async fn remove(pool: &Pool, pid: u32) -> Result<(), DbError> {
    sqlx::query("DELETE FROM listener_processes WHERE pid = ?").bind(pid).execute(pool).await?;
    Ok(())
}

pub async fn all(pool: &Pool) -> Result<Vec<(u32, i64)>, DbError> {
    sqlx::query_as("SELECT pid, born FROM listener_processes").fetch_all(pool).await
}
