pub mod act;
pub mod agent;
pub mod deliver;
pub mod hook;
pub mod process;
pub mod watch;

use super::{DbError, Pool, begin_write};
use serde::Serialize;
use sqlx::FromRow;
use utoipa::ToSchema;

#[derive(Clone, Debug, Serialize, FromRow, ToSchema)]
pub struct ListenerRow {
    pub id: i64,
    pub thread_id: i64,
    pub name: String,
    pub source: String,
    pub target: Option<String>,
    pub every_min: Option<i64>,
    pub field: Option<String>,
    /// A JSON list; the view gives it parsed.
    #[serde(skip)]
    pub field_values: Option<String>,
    pub effect: String,
    pub effect_text: String,
    pub with_text: bool,
    pub made_by: String,
    pub agreed_at: i64,
    pub created: i64,
    pub held_by: Option<String>,
    pub held_at: Option<i64>,
    pub off_by: Option<String>,
    pub hook_id: Option<String>,
    #[serde(skip)]
    pub secret_no: i64,
    /// How a webhook proves itself: given, pasted or address.
    pub proof: Option<String>,
    #[serde(skip)]
    pub check_header: Option<String>,
    #[serde(skip)]
    pub check_text: Option<String>,
    #[serde(skip)]
    pub check_kind: Option<String>,
    pub proof_seen: Option<String>,
    pub last_call: Option<i64>,
    pub last_call_note: Option<String>,
    #[serde(skip)]
    pub seen: Option<String>,
    pub next_check: Option<i64>,
    pub last_check: Option<i64>,
    pub last_good: Option<i64>,
    pub fails: i64,
    pub last_error: Option<String>,
    pub lost: i64,
}

/// What a person or an agent chooses for a listener.
pub struct Rule<'a> {
    pub name: &'a str,
    pub source: &'a str,
    pub target: Option<&'a str>,
    pub every_min: Option<i64>,
    pub field: Option<&'a str>,
    pub field_values: Option<String>,
    pub effect: &'a str,
    pub effect_text: &'a str,
    pub with_text: bool,
    pub proof: Option<&'a str>,
    pub check_header: Option<&'a str>,
    pub check_text: Option<&'a str>,
    pub check_kind: Option<&'a str>,
}

#[derive(Clone, Debug, Serialize, FromRow, ToSchema)]
pub struct SignalRow {
    pub id: i64,
    pub ts: i64,
    pub summary: String,
    pub body: Option<String>,
    pub state: String,
    pub event_id: Option<i64>,
    pub acted_at: Option<i64>,
    pub exit_code: Option<i64>,
    pub result: Option<String>,
}

#[derive(Clone, Debug, Default, FromRow)]
pub struct Counts {
    pub waiting: i64,
    /// Signals being sent or run.
    pub busy: i64,
    pub run_failed: bool,
    pub signals: i64,
    pub prompts: i64,
    pub runs: i64,
    pub last_ts: Option<i64>,
    pub last_summary: Option<String>,
}

macro_rules! listener_select {
    ($tail:literal) => {
        concat!("SELECT id, thread_id, name, source, target, every_min, field, field_values, effect, effect_text, with_text, made_by, agreed_at, created, held_by, held_at, off_by, hook_id, secret_no, proof, check_header, check_text, check_kind, proof_seen, last_call, last_call_note, seen, next_check, last_check, last_good, fails, last_error, lost FROM listeners ", $tail)
    };
}

pub async fn get(pool: &Pool, id: i64) -> Result<Option<ListenerRow>, DbError> {
    sqlx::query_as(listener_select!("WHERE id = ?")).bind(id).fetch_optional(pool).await
}

pub async fn of_topic(pool: &Pool, topic_id: i64) -> Result<Vec<ListenerRow>, DbError> {
    sqlx::query_as(listener_select!("WHERE thread_id IN (SELECT id FROM threads WHERE topic_id = ?) ORDER BY id")).bind(topic_id).fetch_all(pool).await
}

pub async fn of_thread(pool: &Pool, thread_id: i64) -> Result<Vec<ListenerRow>, DbError> {
    sqlx::query_as(listener_select!("WHERE thread_id = ? ORDER BY id")).bind(thread_id).fetch_all(pool).await
}

pub async fn insert(pool: &Pool, thread_id: i64, rule: &Rule<'_>, made_by: &str, hook_id: Option<&str>, next_check: Option<i64>, now: i64) -> Result<i64, DbError> {
    let done = sqlx::query("INSERT INTO listeners (thread_id, name, source, target, every_min, field, field_values, effect, effect_text, with_text, made_by, agreed_at, created, hook_id, next_check, proof, check_header, check_text, check_kind) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)")
        .bind(thread_id)
        .bind(rule.name)
        .bind(rule.source)
        .bind(rule.target)
        .bind(rule.every_min)
        .bind(rule.field)
        .bind(&rule.field_values)
        .bind(rule.effect)
        .bind(rule.effect_text)
        .bind(rule.with_text)
        .bind(made_by)
        .bind(now)
        .bind(now)
        .bind(hook_id)
        .bind(next_check)
        .bind(rule.proof)
        .bind(rule.check_header)
        .bind(rule.check_text)
        .bind(rule.check_kind)
        .execute(pool)
        .await?;
    Ok(done.last_insert_rowid())
}

/// Writes the rule. Another source starts from nothing; a changed target forgets what was seen, a changed proof what proved itself.
pub async fn update(pool: &Pool, id: i64, rule: &Rule<'_>, made_by: &str, new_hook_id: Option<&str>, now: i64) -> Result<bool, DbError> {
    let mut tx = begin_write(pool).await?;
    let was: Option<ListenerRow> = sqlx::query_as(listener_select!("WHERE id = ?")).bind(id).fetch_optional(&mut *tx).await?;
    let Some(was) = was else { return Ok(false) };
    let moved = was.source != rule.source;
    let retargeted = was.target.as_deref() != rule.target;
    let reproved = moved || (was.proof.as_deref(), was.check_header.as_deref(), was.check_text.as_deref(), was.check_kind.as_deref()) != (rule.proof, rule.check_header, rule.check_text, rule.check_kind);
    let hook_id = if moved { new_hook_id } else { was.hook_id.as_deref() };
    sqlx::query("UPDATE listeners SET name = ?, source = ?, target = ?, every_min = ?, field = ?, field_values = ?, effect = ?, effect_text = ?, with_text = ?, made_by = ?, agreed_at = ?, proof = ?, check_header = ?, check_text = ?, check_kind = ?, hook_id = ?, seen = CASE WHEN ? THEN NULL ELSE seen END, proof_seen = CASE WHEN ? THEN NULL ELSE proof_seen END WHERE id = ?")
        .bind(rule.name)
        .bind(rule.source)
        .bind(rule.target)
        .bind(rule.every_min)
        .bind(rule.field)
        .bind(&rule.field_values)
        .bind(rule.effect)
        .bind(rule.effect_text)
        .bind(rule.with_text)
        .bind(made_by)
        .bind(now)
        .bind(rule.proof)
        .bind(rule.check_header)
        .bind(rule.check_text)
        .bind(rule.check_kind)
        .bind(hook_id)
        .bind(moved || retargeted)
        .bind(reproved)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    if moved {
        sqlx::query("UPDATE listeners SET last_call = NULL, last_call_note = NULL, next_check = NULL, last_check = NULL, last_good = NULL, fails = 0, last_error = NULL WHERE id = ?").bind(id).execute(&mut *tx).await?;
    }
    if moved || retargeted || was.every_min != rule.every_min {
        sqlx::query("UPDATE listeners SET next_check = ? WHERE id = ? AND off_by IS NULL AND source <> 'webhook'").bind(now).bind(id).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(true)
}

/// Listening or on hold: held by `by`, or not held. A listener that was off is checked at once.
pub async fn set_on(pool: &Pool, id: i64, held_by: Option<&str>, now: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE listeners SET next_check = CASE WHEN off_by IS NOT NULL AND source <> 'webhook' THEN ?1 ELSE next_check END, off_by = NULL, held_by = ?2, held_at = CASE WHEN ?2 IS NULL THEN NULL ELSE COALESCE(held_at, ?1) END WHERE id = ?3")
        .bind(now)
        .bind(held_by)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn set_off(pool: &Pool, id: i64, by: &str) -> Result<(), DbError> {
    sqlx::query("UPDATE listeners SET off_by = ?, next_check = NULL WHERE id = ?").bind(by).bind(id).execute(pool).await?;
    Ok(())
}

pub async fn delete(pool: &Pool, id: i64) -> Result<(), DbError> {
    sqlx::query("DELETE FROM listeners WHERE id = ?").bind(id).execute(pool).await?;
    Ok(())
}

pub async fn new_secret(pool: &Pool, id: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE listeners SET secret_no = secret_no + 1, proof_seen = NULL WHERE id = ?").bind(id).execute(pool).await?;
    Ok(())
}

pub async fn forget_proof(pool: &Pool, id: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE listeners SET proof_seen = NULL WHERE id = ?").bind(id).execute(pool).await?;
    Ok(())
}

/// Stores a waiting signal and counts it; none for a delivery already stored. Beyond `kept` rows the oldest go, and `lost` counts those that were waiting.
pub async fn record(pool: &Pool, listener_id: i64, summary: &str, body: Option<&str>, delivery: Option<&str>, now: i64, kept: i64) -> Result<Option<i64>, DbError> {
    let mut tx = begin_write(pool).await?;
    let done = sqlx::query("INSERT INTO listener_signals (listener_id, ts, delivery, summary, body, state) VALUES (?, ?, ?, ?, ?, 'waiting') ON CONFLICT DO NOTHING")
        .bind(listener_id)
        .bind(now)
        .bind(delivery)
        .bind(summary)
        .bind(body)
        .execute(&mut *tx)
        .await?;
    if done.rows_affected() == 0 {
        return Ok(None);
    }
    let id = done.last_insert_rowid();
    sqlx::query("INSERT INTO listener_days (listener_id, day, signals) VALUES (?, date(?, 'unixepoch', 'localtime'), 1) ON CONFLICT (listener_id, day) DO UPDATE SET signals = signals + 1").bind(listener_id).bind(now / 1000).execute(&mut *tx).await?;
    let gone: Vec<String> = sqlx::query_scalar("DELETE FROM listener_signals WHERE listener_id = ?1 AND id <= (SELECT id FROM listener_signals WHERE listener_id = ?1 ORDER BY id DESC LIMIT 1 OFFSET ?2) RETURNING state").bind(listener_id).bind(kept).fetch_all(&mut *tx).await?;
    let lost = gone.iter().filter(|state| *state == "waiting").count() as i64;
    if lost > 0 {
        sqlx::query("UPDATE listeners SET lost = lost + ? WHERE id = ?").bind(lost).bind(listener_id).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(Some(id))
}

pub async fn counts(pool: &Pool, id: i64, now: i64) -> Result<Counts, DbError> {
    sqlx::query_as(
        "SELECT (SELECT count(*) FROM listener_signals WHERE listener_id = l.id AND state = 'waiting') AS waiting, \
         (SELECT count(*) FROM listener_signals WHERE listener_id = l.id AND state IN ('sending', 'running')) AS busy, \
         COALESCE((SELECT state = 'failed' FROM listener_signals WHERE listener_id = l.id AND state IN ('done', 'failed') ORDER BY id DESC LIMIT 1), 0) AS run_failed, \
         COALESCE(d.signals, 0) AS signals, COALESCE(d.prompts, 0) AS prompts, COALESCE(d.runs, 0) AS runs, s.ts AS last_ts, s.summary AS last_summary \
         FROM listeners l LEFT JOIN listener_days d ON d.listener_id = l.id AND d.day = date(?, 'unixepoch', 'localtime') \
         LEFT JOIN listener_signals s ON s.id = (SELECT max(id) FROM listener_signals WHERE listener_id = l.id) WHERE l.id = ?",
    )
    .bind(now / 1000)
    .bind(id)
    .fetch_optional(pool)
    .await
    .map(Option::unwrap_or_default)
}

pub async fn signals_before(pool: &Pool, listener_id: i64, before: Option<i64>, limit: i64) -> Result<Vec<SignalRow>, DbError> {
    sqlx::query_as("SELECT id, ts, summary, body, state, event_id, acted_at, exit_code, result FROM listener_signals WHERE listener_id = ?1 AND (?2 IS NULL OR id < ?2) ORDER BY id DESC LIMIT ?3")
        .bind(listener_id)
        .bind(before)
        .bind(limit)
        .fetch_all(pool)
        .await
}

/// Cuts the text of signals used before `cut_before`, and removes used signals and day counts older than `drop_before`.
pub async fn prune(pool: &Pool, cut_before: i64, drop_before: i64, kept_chars: i64) -> Result<(), DbError> {
    const USED: &str = "state NOT IN ('waiting', 'sending', 'running') AND COALESCE(acted_at, ts) < ";
    sqlx::query(sqlx::AssertSqlSafe(format!("UPDATE listener_signals SET body = substr(body, 1, ?1) || char(10) || '[cut]' WHERE {USED}?2 AND length(body) > ?1 + 6"))).bind(kept_chars).bind(cut_before).execute(pool).await?;
    sqlx::query(sqlx::AssertSqlSafe(format!("DELETE FROM listener_signals WHERE {USED}?"))).bind(drop_before).execute(pool).await?;
    sqlx::query("DELETE FROM listener_days WHERE day < date(?, 'unixepoch', 'localtime')").bind(drop_before / 1000).execute(pool).await?;
    Ok(())
}

pub async fn webhook_topics(pool: &Pool) -> Result<Vec<i64>, DbError> {
    sqlx::query_scalar("SELECT DISTINCT t.topic_id FROM listeners l JOIN threads t ON t.id = l.thread_id WHERE l.source = 'webhook'").fetch_all(pool).await
}

pub async fn hook_address(pool: &Pool) -> Result<Option<String>, DbError> {
    sqlx::query_scalar("SELECT url FROM hook_address WHERE id = 1").fetch_optional(pool).await
}

pub async fn set_hook_address(pool: &Pool, url: &str) -> Result<(), DbError> {
    sqlx::query("INSERT INTO hook_address (id, url) VALUES (1, ?) ON CONFLICT (id) DO UPDATE SET url = excluded.url").bind(url).execute(pool).await?;
    Ok(())
}

pub async fn delete_hook_address(pool: &Pool) -> Result<(), DbError> {
    sqlx::query("DELETE FROM hook_address").execute(pool).await?;
    Ok(())
}
