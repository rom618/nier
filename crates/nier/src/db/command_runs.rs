use super::{DbError, Pool};

pub struct Run<'a> {
    pub id: &'a str,
    pub thread_id: i64,
    pub program: &'a str,
    pub words_hash: &'a str,
    pub folder: &'a str,
    pub queued: i64,
    pub started: i64,
    pub ended: Option<i64>,
    pub result: &'a str,
    pub exit_code: Option<i32>,
    pub cpu_ms: Option<i64>,
    pub peak: Option<i64>,
    pub peak_full: Option<i64>,
    pub read_bytes: Option<i64>,
    pub written_bytes: Option<i64>,
    pub left_behind: i64,
}

/// A command read twice makes one row.
pub async fn insert(pool: &Pool, run: &Run<'_>) -> Result<(), DbError> {
    sqlx::query("INSERT OR IGNORE INTO command_runs (id, thread_id, program, words_hash, folder, queued, started, ended, result, exit_code, cpu_ms, peak, peak_full, read_bytes, written_bytes, left_behind) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)")
        .bind(run.id)
        .bind(run.thread_id)
        .bind(run.program)
        .bind(run.words_hash)
        .bind(run.folder)
        .bind(run.queued)
        .bind(run.started)
        .bind(run.ended)
        .bind(run.result)
        .bind(run.exit_code)
        .bind(run.cpu_ms)
        .bind(run.peak)
        .bind(run.peak_full)
        .bind(run.read_bytes)
        .bind(run.written_bytes)
        .bind(run.left_behind)
        .execute(pool)
        .await?;
    Ok(())
}

/// Adds a command too short for a row of its own to the local day it started on.
pub async fn count_in_day(pool: &Pool, thread_id: i64, started: i64, cpu_ms: i64) -> Result<(), DbError> {
    sqlx::query("INSERT INTO command_days (thread_id, day, commands, cpu_ms) VALUES (?, date(?, 'unixepoch', 'localtime'), 1, ?) ON CONFLICT (thread_id, day) DO UPDATE SET commands = commands + 1, cpu_ms = cpu_ms + excluded.cpu_ms")
        .bind(thread_id)
        .bind(started / 1000)
        .bind(cpu_ms)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn delete_runs_before(pool: &Pool, cutoff: i64, limit: i64) -> Result<u64, DbError> {
    let done = sqlx::query("DELETE FROM command_runs WHERE rowid IN (SELECT rowid FROM command_runs WHERE started < ? LIMIT ?)").bind(cutoff).bind(limit).execute(pool).await?;
    Ok(done.rows_affected())
}

pub async fn delete_days_before(pool: &Pool, cutoff: i64, limit: i64) -> Result<u64, DbError> {
    let done = sqlx::query("DELETE FROM command_days WHERE rowid IN (SELECT rowid FROM command_days WHERE day < date(?, 'unixepoch', 'localtime') LIMIT ?)").bind(cutoff / 1000).bind(limit).execute(pool).await?;
    Ok(done.rows_affected())
}
