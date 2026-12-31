//! The runs of the update prompts: what each may touch, and what it left on purpose.

use super::{DbError, Pool};
use sqlx::FromRow;

#[derive(Clone, Debug, FromRow)]
pub struct RunRow {
    pub id: i64,
    pub prompt_id: String,
    pub thread_id: i64,
    pub started: i64,
    pub ended: Option<i64>,
    pub result: Option<String>,
    pub reason: Option<String>,
    pub tries: i64,
    pub checked_event: Option<i64>,
    pub undone: Option<i64>,
}

macro_rules! run_select {
    ($tail:literal) => {
        concat!("SELECT id, prompt_id, thread_id, started, ended, result, reason, tries, checked_event, undone FROM update_runs ", $tail)
    };
}

pub async fn get(pool: &Pool, id: i64) -> Result<Option<RunRow>, DbError> {
    sqlx::query_as(run_select!("WHERE id = ?")).bind(id).fetch_optional(pool).await
}

pub async fn open(pool: &Pool) -> Result<Option<RunRow>, DbError> {
    sqlx::query_as(run_select!("WHERE ended IS NULL")).fetch_optional(pool).await
}

/// The runs of a prompt, oldest first.
pub async fn of_prompt(pool: &Pool, prompt_id: &str) -> Result<Vec<RunRow>, DbError> {
    sqlx::query_as(run_select!("WHERE prompt_id = ? ORDER BY id")).bind(prompt_id).fetch_all(pool).await
}

pub async fn set_undone(pool: &Pool, prompt_id: &str, now: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE update_runs SET undone = ? WHERE prompt_id = ? AND undone IS NULL").bind(now).bind(prompt_id).execute(pool).await?;
    Ok(())
}

pub async fn delete_reviewed(pool: &Pool, prompt_id: &str) -> Result<(), DbError> {
    sqlx::query("DELETE FROM update_reviewed WHERE prompt_id = ?").bind(prompt_id).execute(pool).await?;
    Ok(())
}

pub async fn has_row(pool: &Pool, run_id: i64, subject: &str, id: i64) -> Result<bool, DbError> {
    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM update_run_rows WHERE run_id = ? AND subject = ? AND subject_id = ?)").bind(run_id).bind(subject).bind(id).fetch_one(pool).await
}

pub async fn row_ids(pool: &Pool, run_id: i64, subject: &str) -> Result<Vec<i64>, DbError> {
    sqlx::query_scalar("SELECT subject_id FROM update_run_rows WHERE run_id = ? AND subject = ?").bind(run_id).bind(subject).fetch_all(pool).await
}

pub async fn row_count(pool: &Pool, run_id: i64) -> Result<i64, DbError> {
    sqlx::query_scalar("SELECT count(*) FROM update_run_rows WHERE run_id = ?").bind(run_id).fetch_one(pool).await
}

/// Whether this actor added the item.
pub async fn added_item(pool: &Pool, actor: &str, id: i64) -> Result<bool, DbError> {
    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM sort_applied WHERE actor = ? AND action = 'item_add' AND target = ?)").bind(actor).bind(id.to_string()).fetch_one(pool).await
}

#[derive(Clone, Debug, FromRow)]
pub struct Reviewed {
    pub subject: String,
    pub subject_id: i64,
    pub reason: String,
}

pub async fn reviewed(pool: &Pool, prompt_id: &str) -> Result<Vec<Reviewed>, DbError> {
    sqlx::query_as("SELECT subject, subject_id, reason FROM update_reviewed WHERE prompt_id = ? ORDER BY at, subject_id").bind(prompt_id).fetch_all(pool).await
}

pub async fn set_reviewed(pool: &Pool, run: &RunRow, subject: &str, id: i64, reason: &str, now: i64) -> Result<(), DbError> {
    sqlx::query("INSERT INTO update_reviewed (prompt_id, subject, subject_id, reason, run_id, at) VALUES (?, ?, ?, ?, ?, ?) ON CONFLICT (prompt_id, subject, subject_id) DO UPDATE SET reason = excluded.reason, run_id = excluded.run_id, at = excluded.at")
        .bind(&run.prompt_id)
        .bind(subject)
        .bind(id)
        .bind(reason)
        .bind(run.id)
        .bind(now)
        .execute(pool)
        .await?;
    Ok(())
}

/// Takes the prompt from accepted to running with its run and the rows it may touch, or nothing when it is no longer accepted.
pub async fn start(pool: &Pool, prompt_id: &str, thread_id: i64, subject: &str, ids: &[i64], now: i64) -> Result<Option<i64>, DbError> {
    let mut tx = super::begin_write(pool).await?;
    if sqlx::query("UPDATE update_prompts SET state = 'running' WHERE id = ? AND state = 'accepted'").bind(prompt_id).execute(&mut *tx).await?.rows_affected() != 1 {
        return Ok(None);
    }
    let run = sqlx::query("INSERT INTO update_runs (prompt_id, thread_id, started) VALUES (?, ?, ?)").bind(prompt_id).bind(thread_id).bind(now).execute(&mut *tx).await?.last_insert_rowid();
    for id in ids {
        sqlx::query("INSERT INTO update_run_rows (run_id, subject, subject_id) VALUES (?, ?, ?)").bind(run).bind(subject).bind(id).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(Some(run))
}

/// Ends an open run and moves its prompt on, in one write; false when the run had ended.
pub async fn end(pool: &Pool, run: &RunRow, result: &str, reason: Option<&str>, state: &str, now: i64) -> Result<bool, DbError> {
    let mut tx = super::begin_write(pool).await?;
    let ended = sqlx::query("UPDATE update_runs SET ended = ?, result = ?, reason = ? WHERE id = ? AND ended IS NULL").bind(now).bind(result).bind(reason).bind(run.id).execute(&mut *tx).await?;
    if ended.rows_affected() != 1 {
        return Ok(false);
    }
    sqlx::query("UPDATE update_prompts SET state = ? WHERE id = ? AND state = 'running'").bind(state).bind(&run.prompt_id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(true)
}

/// Whether a run may still write in this topic: asked in the transaction of the write.
pub async fn may_write_in(conn: &mut sqlx::SqliteConnection, run: i64, topic_id: Option<i64>) -> Result<bool, DbError> {
    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM update_runs WHERE id = ?1 AND ended IS NULL) AND NOT EXISTS(SELECT 1 FROM topics WHERE id = ?2 AND private = 1)").bind(run).bind(topic_id).fetch_one(conn).await
}

/// Listed by the run, under a listed topic, or added by it.
pub async fn touches(pool: &Pool, run: i64, actor: &str, item: i64, topic: Option<i64>) -> Result<bool, DbError> {
    Ok(has_row(pool, run, "item", item).await? || match topic {
        Some(topic) => has_row(pool, run, "topic", topic).await?,
        None => false,
    } || added_item(pool, actor, item).await?)
}

/// The delivery of a message: queued, delivered or failed.
pub async fn delivery(pool: &Pool, event_id: i64) -> Result<Option<String>, DbError> {
    sqlx::query_scalar("SELECT json_extract(body_json, '$.delivery') FROM events WHERE id = ?").bind(event_id).fetch_optional(pool).await.map(Option::flatten)
}

/// The message the next reply is read after, and the checks that failed so far.
pub async fn set_checked(pool: &Pool, id: i64, event_id: i64, tries: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE update_runs SET checked_event = ?, tries = ? WHERE id = ?").bind(event_id).bind(tries).bind(id).execute(pool).await?;
    Ok(())
}

/// The message of the thread that starts with this line.
pub async fn message_starting(pool: &Pool, thread_id: i64, first_line: &str) -> Result<Option<i64>, DbError> {
    let start = format!("{first_line}\n");
    sqlx::query_scalar("SELECT id FROM events WHERE thread_id = ? AND kind = 'user_text' AND rewound_at IS NULL AND substr(json_extract(body_json, '$.text'), 1, length(?2)) = ?2 ORDER BY id DESC LIMIT 1")
        .bind(thread_id)
        .bind(start)
        .fetch_optional(pool)
        .await
}

/// When the agent last wrote after this message.
pub async fn replied_after(pool: &Pool, thread_id: i64, event_id: i64) -> Result<Option<i64>, DbError> {
    sqlx::query_scalar("SELECT max(ts) FROM events WHERE thread_id = ? AND id > ? AND kind = 'assistant_text' AND internal = 0 AND rewound_at IS NULL").bind(thread_id).bind(event_id).fetch_one(pool).await
}

pub async fn sent_at(pool: &Pool, event_id: i64) -> Result<Option<i64>, DbError> {
    sqlx::query_scalar("SELECT ts FROM events WHERE id = ?").bind(event_id).fetch_optional(pool).await
}
