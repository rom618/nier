use super::item_links::replace;
use super::items::{ItemRow, item_select};
use super::{DbError, Pool, begin_write};

pub async fn set_wait(pool: &Pool, id: i64, not_before: Option<i64>, after: &[i64], now: i64) -> Result<bool, DbError> {
    let mut tx = begin_write(pool).await?;
    let set = set_wait_in(&mut tx, id, not_before, after, now).await?;
    tx.commit().await?;
    Ok(set)
}

pub async fn set_wait_in(tx: &mut sqlx::SqliteConnection, id: i64, not_before: Option<i64>, after: &[i64], now: i64) -> Result<bool, DbError> {
    let old: Option<ItemRow> = sqlx::query_as(item_select!("WHERE id = ? AND state = 'open' AND owner = 'agent' AND kind IN ('later', 'check')")).bind(id).fetch_optional(&mut *tx).await?;
    let Some(old) = old else { return Ok(false) };
    let mut wanted = after.to_vec();
    wanted.sort_unstable();
    wanted.dedup();
    let same = old.not_before == not_before && old.after() == wanted;
    sqlx::query("UPDATE items SET woken_at = CASE WHEN ?1 THEN woken_at ELSE NULL END, not_before = ?2, updated = ?3 WHERE id = ?4")
        .bind(same)
        .bind(not_before)
        .bind(now)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    replace(tx, id, &wanted).await?;
    Ok(true)
}

/// The waiting to-dos that closing `id` makes due, marked woken: what a run closes starts no agent.
pub async fn mark_waiting_on_woken_in(conn: &mut sqlx::SqliteConnection, id: i64, now: i64) -> Result<(), DbError> {
    sqlx::query(
        "UPDATE items SET woken_at = ?1 WHERE owner = 'agent' AND kind IN ('later', 'check') AND state = 'open' AND woken_at IS NULL AND (not_before IS NULL OR not_before <= ?1) \
         AND id IN (SELECT item_id FROM item_links WHERE after_id = ?2) \
         AND NOT EXISTS (SELECT 1 FROM item_links l JOIN items b ON b.id = l.after_id WHERE l.item_id = items.id AND b.state NOT IN ('closed', 'dismissed') AND NOT (b.kind = 'script' AND b.exit_code IS NOT NULL))",
    )
    .bind(now)
    .bind(id)
    .execute(conn)
    .await?;
    Ok(())
}

/// Undoes `mark_waiting_on_woken_in` done at `at`.
pub async fn release_waiting_on(pool: &Pool, id: i64, at: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE items SET woken_at = NULL WHERE woken_at = ?1 AND state = 'open' AND id IN (SELECT item_id FROM item_links WHERE after_id = ?2)").bind(at).bind(id).execute(pool).await?;
    Ok(())
}

pub async fn due_unwoken(pool: &Pool, now: i64) -> Result<Vec<ItemRow>, DbError> {
    sqlx::query_as(item_select!(
        "WHERE owner = 'agent' AND kind IN ('later', 'check') AND state = 'open' AND woken_at IS NULL \
         AND (not_before IS NOT NULL OR EXISTS (SELECT 1 FROM item_links l WHERE l.item_id = items.id)) AND (not_before IS NULL OR not_before <= ?) ORDER BY id"
    ))
    .bind(now)
    .fetch_all(pool)
    .await
}

pub async fn claim_wake(pool: &Pool, topic_id: i64, thread_id: i64, items: &[i64], ts: i64) -> Result<Option<i64>, DbError> {
    let mut tx = begin_write(pool).await?;
    for id in items {
        let r = sqlx::query("UPDATE items SET woken_at = ? WHERE id = ? AND woken_at IS NULL AND state = 'open'").bind(ts).bind(id).execute(&mut *tx).await?;
        if r.rows_affected() != 1 {
            tx.rollback().await?;
            return Ok(None);
        }
    }
    let ids = serde_json::to_string(items).unwrap_or_default();
    let wake = sqlx::query("INSERT INTO item_wakes (topic_id, thread_id, items_json, ts) VALUES (?, ?, ?, ?)").bind(topic_id).bind(thread_id).bind(ids).bind(ts).execute(&mut *tx).await?.last_insert_rowid();
    tx.commit().await?;
    Ok(Some(wake))
}

pub async fn release_wake(pool: &Pool, wake_id: i64, items: &[i64], ts: i64) -> Result<(), DbError> {
    let mut tx = begin_write(pool).await?;
    for id in items {
        sqlx::query("UPDATE items SET woken_at = NULL WHERE id = ? AND woken_at = ?").bind(id).bind(ts).execute(&mut *tx).await?;
    }
    sqlx::query("DELETE FROM item_wakes WHERE id = ?").bind(wake_id).execute(&mut *tx).await?;
    tx.commit().await
}

pub async fn wakes_since(pool: &Pool, ts: i64) -> Result<i64, DbError> {
    sqlx::query_scalar("SELECT count(*) FROM item_wakes WHERE ts > ?").bind(ts).fetch_one(pool).await
}

pub async fn local_to_utc_ms(pool: &Pool, text: &str, local: bool) -> Result<Option<i64>, DbError> {
    let sql = if local { "SELECT CAST(strftime('%s', ?, 'utc') AS INTEGER) * 1000" } else { "SELECT CAST(strftime('%s', ?) AS INTEGER) * 1000" };
    sqlx::query_scalar(sql).bind(text).fetch_one(pool).await
}

pub async fn local_label(pool: &Pool, ms: i64) -> Result<String, DbError> {
    sqlx::query_scalar("SELECT strftime('%Y-%m-%d %H:%M', ?, 'unixepoch', 'localtime')").bind(ms / 1000).fetch_one(pool).await
}

/// The local midnights of today and the days before it, oldest first, in ms.
pub async fn local_midnights(pool: &Pool, now_ms: i64, days: i64) -> Result<Vec<i64>, DbError> {
    sqlx::query_scalar("WITH RECURSIVE d(n) AS (SELECT ? UNION ALL SELECT n - 1 FROM d WHERE n > 0) SELECT CAST(strftime('%s', ?, 'unixepoch', 'localtime', 'start of day', '-' || n || ' days', 'utc') AS INTEGER) * 1000 FROM d").bind(days - 1).bind(now_ms / 1000).fetch_all(pool).await
}

/// Local time as a file name takes it: month, day, hour, minute, second.
pub async fn file_stamp(pool: &Pool) -> Result<String, DbError> {
    sqlx::query_scalar("SELECT strftime('%m%d-%H%M%S', 'now', 'localtime')").fetch_one(pool).await
}
