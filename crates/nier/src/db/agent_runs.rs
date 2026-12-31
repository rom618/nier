use super::{DbError, Pool, begin_write};
use crate::engine::{EngineEvent, EngineEventKind};
use crate::util::text::{MAX_TOOL_RESULT_BYTES, clip_bytes_cut};
use sqlx::FromRow;

#[derive(Clone, Debug, PartialEq, Eq, FromRow)]
pub struct RunRow {
    pub id: i64,
    pub thread_id: i64,
    pub parent_run: Option<i64>,
    pub depth: i64,
    pub engine: String,
    pub model: String,
    pub effort: Option<String>,
    pub reported_model: Option<String>,
    pub title: String,
    pub prompt: String,
    pub cwd: String,
    pub access: String,
    pub network: bool,
    pub agreed_words: Option<String>,
    pub state: String,
    pub fail_kind: Option<String>,
    pub fail_text: Option<String>,
    pub wait_text: Option<String>,
    pub session_id: Option<String>,
    pub created: i64,
    pub started: Option<i64>,
    pub ended: Option<i64>,
    pub given_at: Option<i64>,
    pub managed_profile: Option<String>,
    pub applied_network: Option<bool>,
}

#[derive(Clone, Debug)]
pub struct NewRun {
    pub thread_id: i64,
    pub parent_run: Option<i64>,
    pub depth: i64,
    pub engine: String,
    pub model: String,
    pub effort: Option<String>,
    pub title: String,
    pub prompt: String,
    pub cwd: String,
    pub access: String,
    pub network: bool,
    pub agreed_words: Option<String>,
    pub queued: bool,
}

/// Tokens of one run under one model.
#[derive(Clone, Debug, PartialEq, Eq, FromRow)]
pub struct RunSums {
    pub run_id: i64,
    pub engine: String,
    pub model: String,
    pub input: i64,
    pub cache_write: i64,
    pub cache_read: i64,
    pub output: i64,
}

pub async fn insert(pool: &Pool, run: &NewRun, now: i64) -> Result<i64, DbError> {
    let (state, started) = if run.queued { ("queued", None) } else { ("running", Some(now)) };
    let done = sqlx::query("INSERT INTO agent_runs (thread_id, parent_run, depth, engine, model, effort, title, prompt, cwd, access, network, agreed_words, state, created, started) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)")
        .bind(run.thread_id)
        .bind(run.parent_run)
        .bind(run.depth)
        .bind(&run.engine)
        .bind(&run.model)
        .bind(&run.effort)
        .bind(&run.title)
        .bind(&run.prompt)
        .bind(&run.cwd)
        .bind(&run.access)
        .bind(run.network)
        .bind(&run.agreed_words)
        .bind(state)
        .bind(now)
        .bind(started)
        .execute(pool)
        .await?;
    Ok(done.last_insert_rowid())
}

pub async fn get(pool: &Pool, id: i64) -> Result<Option<RunRow>, DbError> {
    sqlx::query_as("SELECT * FROM agent_runs WHERE id = ?").bind(id).fetch_optional(pool).await
}

pub async fn of_thread(pool: &Pool, thread_id: i64) -> Result<Vec<RunRow>, DbError> {
    sqlx::query_as("SELECT * FROM agent_runs WHERE thread_id = ? ORDER BY id").bind(thread_id).fetch_all(pool).await
}

/// Queued and running, oldest first.
pub async fn live(pool: &Pool) -> Result<Vec<RunRow>, DbError> {
    sqlx::query_as("SELECT * FROM agent_runs WHERE state IN ('queued', 'running') ORDER BY created, id").fetch_all(pool).await
}

pub async fn count_running(pool: &Pool, thread_id: Option<i64>) -> Result<usize, DbError> {
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM agent_runs WHERE state = 'running' AND (?1 IS NULL OR thread_id = ?1)").bind(thread_id).fetch_one(pool).await?;
    Ok(n as usize)
}

/// Moves the run only when it is in one of `from`; a run taken back to work has a new result to give.
pub async fn to_state(pool: &Pool, id: i64, from: &[&str], to: &str, fail: Option<(&str, &str)>, now: i64) -> Result<bool, DbError> {
    let done = sqlx::query(
        "UPDATE agent_runs SET state = ?2, fail_kind = ?3, fail_text = ?4, wait_text = NULL, \
         started = CASE WHEN ?2 = 'running' AND state <> 'running' THEN ?5 ELSE started END, \
         ended = CASE WHEN ?2 IN ('queued', 'running') THEN NULL ELSE ?5 END, \
         given_at = CASE WHEN ?2 IN ('queued', 'running') THEN NULL ELSE given_at END \
         WHERE id = ?1 AND state IN (SELECT value FROM json_each(?6))",
    )
    .bind(id)
    .bind(to)
    .bind(fail.map(|f| f.0))
    .bind(fail.map(|f| f.1))
    .bind(now)
    .bind(serde_json::json!(from).to_string())
    .execute(pool)
    .await?;
    Ok(done.rows_affected() == 1)
}

pub async fn set_applied(pool: &Pool, id: i64, managed_profile: Option<&str>, network: Option<bool>) -> Result<(), DbError> {
    sqlx::query("UPDATE agent_runs SET managed_profile = ?, applied_network = ? WHERE id = ?").bind(managed_profile).bind(network).bind(id).execute(pool).await?;
    Ok(())
}

pub async fn set_session(pool: &Pool, id: i64, session: &str) -> Result<(), DbError> {
    sqlx::query("UPDATE agent_runs SET session_id = ? WHERE id = ?").bind(session).bind(id).execute(pool).await?;
    Ok(())
}

pub async fn set_token(pool: &Pool, id: i64, hash: &str) -> Result<(), DbError> {
    sqlx::query("INSERT INTO agent_run_tokens (run_id, token_hash) VALUES (?, ?) ON CONFLICT (run_id) DO UPDATE SET token_hash = excluded.token_hash").bind(id).bind(hash).execute(pool).await?;
    Ok(())
}

pub async fn by_token_hash(pool: &Pool, hash: &str) -> Result<Option<RunRow>, DbError> {
    sqlx::query_as("SELECT r.* FROM agent_runs r JOIN agent_run_tokens t ON t.run_id = r.id WHERE t.token_hash = ?").bind(hash).fetch_optional(pool).await
}

pub async fn set_wait(pool: &Pool, id: i64, why: &str) -> Result<(), DbError> {
    sqlx::query("UPDATE agent_runs SET wait_text = ? WHERE id = ? AND state = 'queued'").bind(why).bind(id).execute(pool).await?;
    Ok(())
}

/// Whether a session of this run may still be there: the run is live, or ended less than a moment ago.
pub async fn kept(pool: &Pool, id: i64, ended_since: i64) -> Result<bool, DbError> {
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM agent_runs WHERE id = ? AND (state IN ('queued', 'running') OR ended >= ?)").bind(id).bind(ended_since).fetch_one(pool).await?;
    Ok(n > 0)
}

pub async fn last_uuid(pool: &Pool, id: i64) -> Result<Option<String>, DbError> {
    sqlx::query_scalar("SELECT source_uuid FROM agent_run_events WHERE run_id = ? AND source_uuid IS NOT NULL ORDER BY seq DESC LIMIT 1").bind(id).fetch_optional(pool).await
}

/// The bodies of the conversation's own user lines, the app's included.
pub async fn user_bodies(pool: &Pool, thread_id: i64) -> Result<Vec<String>, DbError> {
    sqlx::query_scalar("SELECT body_json FROM events WHERE thread_id = ? AND kind = 'user_text' AND internal = 0 ORDER BY seq").bind(thread_id).fetch_all(pool).await
}

pub async fn form_answers(pool: &Pool, thread_id: i64) -> Result<Vec<String>, DbError> {
    sqlx::query_scalar("SELECT answer_json FROM pending WHERE thread_id = ? AND answer_json IS NOT NULL ORDER BY id").bind(thread_id).fetch_all(pool).await
}

fn stored_kind(kind: &EngineEventKind, run_model: &str) -> EngineEventKind {
    let mut kind = kind.clone();
    match &mut kind {
        EngineEventKind::Usage { model, .. } if !is_model_name(model) => *model = run_model.to_string(),
        EngineEventKind::ToolResult { content, .. } => *content = clip_bytes_cut(content, MAX_TOOL_RESULT_BYTES),
        EngineEventKind::ShellOutput { stdout, stderr, .. } => {
            *stdout = clip_bytes_cut(stdout, MAX_TOOL_RESULT_BYTES);
            *stderr = clip_bytes_cut(stderr, MAX_TOOL_RESULT_BYTES);
        }
        _ => {}
    }
    kind
}

/// Claude Code names the answers it writes itself `<synthetic>`: a placeholder, not a model.
fn is_model_name(model: &str) -> bool {
    !model.is_empty() && !model.starts_with('<')
}

/// `false` when this uuid of this run is already stored.
pub async fn append(pool: &Pool, id: i64, event: &EngineEvent, now: i64) -> Result<bool, DbError> {
    let mut tx = begin_write(pool).await?;
    let run_model: String = sqlx::query_scalar("SELECT model FROM agent_runs WHERE id = ?").bind(id).fetch_one(&mut *tx).await?;
    let kind_json = serde_json::to_string(&stored_kind(&event.kind, &run_model)).map_err(|e| DbError::Encode(e.into()))?;
    let done = sqlx::query(
        "INSERT INTO agent_run_events (run_id, seq, ts, source_uuid, kind_json) \
         VALUES (?1, (SELECT COALESCE(MAX(seq), 0) + 1 FROM agent_run_events WHERE run_id = ?1), ?2, ?3, ?4) \
         ON CONFLICT(run_id, source_uuid) DO NOTHING",
    )
    .bind(id)
    .bind(event.ts.unwrap_or(now))
    .bind(&event.uuid)
    .bind(kind_json)
    .execute(&mut *tx)
    .await?;
    let stored = done.rows_affected() == 1;
    if let EngineEventKind::Usage { model, .. } = &event.kind
        && stored
        && is_model_name(model)
    {
        sqlx::query("UPDATE agent_runs SET reported_model = ? WHERE id = ? AND reported_model IS NULL").bind(model).bind(id).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(stored)
}

pub async fn events(pool: &Pool, id: i64) -> Result<Vec<EngineEvent>, DbError> {
    decoded(sqlx::query_as("SELECT source_uuid, ts, kind_json FROM agent_run_events WHERE run_id = ? ORDER BY seq").bind(id).fetch_all(pool).await?)
}

/// A run's events without what its tools answered, which the list of sub-agents does not show.
pub async fn outline(pool: &Pool, id: i64) -> Result<Vec<EngineEvent>, DbError> {
    decoded(sqlx::query_as("SELECT source_uuid, ts, kind_json FROM agent_run_events WHERE run_id = ? AND json_type(kind_json, '$.ToolResult') IS NULL AND json_type(kind_json, '$.ShellOutput') IS NULL ORDER BY seq").bind(id).fetch_all(pool).await?)
}

fn decoded(rows: Vec<(Option<String>, i64, String)>) -> Result<Vec<EngineEvent>, DbError> {
    rows.into_iter()
        .map(|(uuid, ts, json)| {
            let kind = serde_json::from_str(&json).map_err(|e| DbError::Decode(e.into()))?;
            Ok(EngineEvent { uuid, ts: Some(ts), kind })
        })
        .collect()
}

pub async fn sums(pool: &Pool, thread_id: i64) -> Result<Vec<RunSums>, DbError> {
    sqlx::query_as(
        "SELECT r.id AS run_id, r.engine AS engine, json_extract(e.kind_json, '$.Usage.model') AS model, \
                SUM(json_extract(e.kind_json, '$.Usage.input')) AS input, \
                SUM(json_extract(e.kind_json, '$.Usage.cache_write')) AS cache_write, \
                SUM(json_extract(e.kind_json, '$.Usage.cache_read')) AS cache_read, \
                SUM(json_extract(e.kind_json, '$.Usage.output')) AS output \
         FROM agent_run_events e JOIN agent_runs r ON r.id = e.run_id \
         WHERE r.thread_id = ? AND json_type(e.kind_json, '$.Usage') IS NOT NULL \
         GROUP BY 1, 3 ORDER BY 1, 3",
    )
    .bind(thread_id)
    .fetch_all(pool)
    .await
}

/// The finished runs not given yet, marked as given in the same statement so that no second caller gets them.
pub async fn take_results(pool: &Pool, thread_id: i64, ids: Option<&[i64]>, now: i64) -> Result<Vec<RunRow>, DbError> {
    let mut rows: Vec<RunRow> = sqlx::query_as(
        "UPDATE agent_runs SET given_at = ?1 \
         WHERE thread_id = ?2 AND given_at IS NULL AND state IN ('done', 'failed', 'stopped') \
           AND (?3 IS NULL OR id IN (SELECT value FROM json_each(?3))) \
         RETURNING *",
    )
    .bind(now)
    .bind(thread_id)
    .bind(ids.map(|ids| serde_json::json!(ids).to_string()))
    .fetch_all(pool)
    .await?;
    rows.sort_by_key(|r| r.id);
    Ok(rows)
}

/// The conversations with a finished result nobody was given.
pub async fn threads_owed(pool: &Pool) -> Result<Vec<i64>, DbError> {
    sqlx::query_scalar("SELECT DISTINCT thread_id FROM agent_runs WHERE given_at IS NULL AND state IN ('done', 'failed', 'stopped')").fetch_all(pool).await
}

pub async fn untake(pool: &Pool, ids: &[i64]) -> Result<(), DbError> {
    sqlx::query("UPDATE agent_runs SET given_at = NULL WHERE id IN (SELECT value FROM json_each(?))").bind(serde_json::json!(ids).to_string()).execute(pool).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    async fn exec(pool: &Pool, sql: &str) {
        sqlx::query(sqlx::AssertSqlSafe(sql.to_string())).execute(pool).await.unwrap();
    }

    /// Topic 1 with thread 10 is open, topic 2 with thread 20 is private.
    async fn seeded() -> (tempfile::TempDir, std::path::PathBuf, Pool) {
        let dir = tempfile::tempdir().unwrap();
        let path = crate::config::Config::for_dir(dir.path()).db_path;
        let pool = crate::db::connect(&path).await.unwrap();
        exec(&pool, "INSERT INTO topics (id, name, kind, folder, created, updated, private) VALUES (1, 'open', 'task', '/t/1', 1, 1, 0), (2, 'quiet', 'task', '/t/2', 1, 1, 1)").await;
        exec(&pool, "INSERT INTO threads (id, topic_id, title, created) VALUES (10, 1, 'open', 1), (11, 1, 'second', 1), (20, 2, 'quiet', 1)").await;
        (dir, path, pool)
    }

    fn new_run(thread_id: i64) -> NewRun {
        NewRun {
            thread_id,
            parent_run: None,
            depth: 1,
            engine: "codex".into(),
            model: "gpt-example".into(),
            effort: Some("high".into()),
            title: "look".into(),
            prompt: "look around".into(),
            cwd: "/t/1".into(),
            access: "read".into(),
            network: false,
            agreed_words: None,
            queued: false,
        }
    }

    fn event(uuid: Option<&str>, kind: EngineEventKind) -> EngineEvent {
        EngineEvent::new(uuid.map(str::to_string), kind)
    }

    fn usage(model: &str, output: i64) -> EngineEventKind {
        EngineEventKind::Usage { model: model.into(), input: 10, cache_write: 2, cache_read: 3, output, message_id: "m".into() }
    }

    async fn row(pool: &Pool, id: i64) -> RunRow {
        get(pool, id).await.unwrap().unwrap()
    }

    #[tokio::test]
    async fn the_two_rows_of_a_run_survive_a_reopen() {
        let (_dir, path, pool) = seeded().await;
        let asked = NewRun { agreed_words: Some("yes, go".into()), network: true, ..new_run(10) };
        let id = insert(&pool, &asked, 100).await.unwrap();
        assert!(append(&pool, id, &event(Some("u1"), EngineEventKind::Notice { text: "hello".into() }), 110).await.unwrap());
        pool.close().await;
        let pool = crate::db::connect(&path).await.unwrap();
        let r = row(&pool, id).await;
        assert_eq!((r.thread_id, r.engine.as_str(), r.model.as_str(), r.effort.as_deref()), (10, "codex", "gpt-example", Some("high")));
        assert_eq!((r.state.as_str(), r.created, r.started, r.ended, r.network, r.agreed_words.as_deref()), ("running", 100, Some(100), None, true, Some("yes, go")));
        assert_eq!(events(&pool, id).await.unwrap(), vec![EngineEvent { uuid: Some("u1".into()), ts: Some(110), kind: EngineEventKind::Notice { text: "hello".into() } }]);
        assert_eq!(get(&pool, id + 1).await.unwrap(), None);
    }

    #[tokio::test]
    async fn the_same_uuid_is_stored_once_and_events_without_one_are_all_kept() {
        let (_dir, _path, pool) = seeded().await;
        let id = insert(&pool, &new_run(10), 100).await.unwrap();
        let other = insert(&pool, &new_run(10), 100).await.unwrap();
        let said = event(Some("u1"), EngineEventKind::Notice { text: "once".into() });
        assert!(append(&pool, id, &said, 110).await.unwrap());
        assert!(!append(&pool, id, &said, 111).await.unwrap());
        assert!(append(&pool, other, &said, 112).await.unwrap(), "the uuid is unique within one run");
        assert!(append(&pool, id, &event(None, EngineEventKind::TurnEnd), 113).await.unwrap());
        assert!(append(&pool, id, &event(None, EngineEventKind::TurnEnd), 114).await.unwrap());
        assert_eq!(events(&pool, id).await.unwrap().len(), 3);
        assert!(append(&pool, 999, &said, 115).await.is_err(), "no such run");
    }

    #[tokio::test]
    async fn the_table_refuses_an_empty_model() {
        let (_dir, _path, pool) = seeded().await;
        assert!(insert(&pool, &NewRun { model: String::new(), ..new_run(10) }, 100).await.is_err());
        let id = insert(&pool, &new_run(10), 100).await.unwrap();
        assert!(sqlx::query("UPDATE agent_runs SET reported_model = '' WHERE id = ?").bind(id).execute(&pool).await.is_err());
    }

    #[tokio::test]
    async fn usage_without_a_model_takes_the_rows_and_the_reported_model_is_the_first_named() {
        let (_dir, _path, pool) = seeded().await;
        let id = insert(&pool, &new_run(10), 100).await.unwrap();
        append(&pool, id, &event(Some("a"), usage("", 1)), 110).await.unwrap();
        append(&pool, id, &event(Some("b"), usage("<synthetic>", 0)), 111).await.unwrap();
        assert_eq!(row(&pool, id).await.reported_model, None);
        append(&pool, id, &event(Some("c"), usage("gpt-other", 5)), 112).await.unwrap();
        append(&pool, id, &event(Some("d"), usage("", 7)), 113).await.unwrap();
        append(&pool, id, &event(Some("e"), usage("gpt-third", 9)), 114).await.unwrap();
        assert_eq!(row(&pool, id).await.reported_model.as_deref(), Some("gpt-other"));
        let of = |model: &str, input, cache_write, cache_read, output| RunSums { run_id: id, engine: "codex".into(), model: model.into(), input, cache_write, cache_read, output };
        assert_eq!(sums(&pool, 10).await.unwrap(), vec![of("gpt-example", 30, 6, 9, 8), of("gpt-other", 10, 2, 3, 5), of("gpt-third", 10, 2, 3, 9)]);
        assert_eq!(sums(&pool, 11).await.unwrap(), vec![]);
    }

    #[tokio::test]
    async fn long_tool_output_is_cut_like_in_a_conversation() {
        let (_dir, _path, pool) = seeded().await;
        let id = insert(&pool, &new_run(10), 100).await.unwrap();
        let long = "x".repeat(MAX_TOOL_RESULT_BYTES + 100);
        append(&pool, id, &event(None, EngineEventKind::ToolResult { tool_use_id: "t".into(), content: long.clone(), is_error: false }), 110).await.unwrap();
        let EngineEventKind::ToolResult { content, .. } = events(&pool, id).await.unwrap().remove(0).kind else { panic!("not a tool result") };
        assert_eq!(content, clip_bytes_cut(&long, MAX_TOOL_RESULT_BYTES));
    }

    #[tokio::test]
    async fn states_move_only_from_the_ones_named() {
        let (_dir, _path, pool) = seeded().await;
        let id = insert(&pool, &NewRun { queued: true, ..new_run(10) }, 100).await.unwrap();
        let other = insert(&pool, &new_run(11), 90).await.unwrap();
        assert_eq!(row(&pool, id).await.started, None);
        assert_eq!(live(&pool).await.unwrap().iter().map(|r| r.id).collect::<Vec<_>>(), [other, id], "oldest first");
        assert_eq!((count_running(&pool, None).await.unwrap(), count_running(&pool, Some(10)).await.unwrap()), (1, 0));
        exec(&pool, "UPDATE agent_runs SET wait_text = 'no room'").await;
        assert!(to_state(&pool, id, &["queued"], "running", None, 200).await.unwrap());
        let r = row(&pool, id).await;
        assert_eq!((r.state.as_str(), r.started, r.wait_text), ("running", Some(200), None));
        assert!(to_state(&pool, id, &["queued", "running"], "failed", Some(("quota", "no quota left")), 300).await.unwrap());
        assert!(!to_state(&pool, id, &["running"], "done", None, 301).await.unwrap(), "already failed");
        let r = row(&pool, id).await;
        assert_eq!((r.state.as_str(), r.fail_kind.as_deref(), r.fail_text.as_deref(), r.ended), ("failed", Some("quota"), Some("no quota left"), Some(300)));
        assert_eq!(live(&pool).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_result_is_taken_once_and_again_after_a_new_turn() {
        let (_dir, _path, pool) = seeded().await;
        let first = insert(&pool, &new_run(10), 100).await.unwrap();
        let second = insert(&pool, &new_run(10), 101).await.unwrap();
        let busy = insert(&pool, &new_run(10), 102).await.unwrap();
        let elsewhere = insert(&pool, &new_run(11), 103).await.unwrap();
        for id in [first, second, elsewhere] {
            to_state(&pool, id, &["running"], "done", None, 200).await.unwrap();
        }
        let ids = |rows: Vec<RunRow>| rows.iter().map(|r| r.id).collect::<Vec<_>>();
        assert_eq!(ids(take_results(&pool, 10, Some(&[second, busy, elsewhere]), 300).await.unwrap()), [second]);
        assert_eq!(ids(take_results(&pool, 10, None, 301).await.unwrap()), [first]);
        assert_eq!(ids(take_results(&pool, 10, None, 302).await.unwrap()), [] as [i64; 0]);
        untake(&pool, &[first]).await.unwrap();
        assert_eq!(ids(take_results(&pool, 10, None, 303).await.unwrap()), [first]);
        to_state(&pool, first, &["done"], "running", None, 400).await.unwrap();
        let r = row(&pool, first).await;
        assert_eq!((r.started, r.ended, r.given_at), (Some(400), None, None));
        to_state(&pool, first, &["running"], "stopped", None, 500).await.unwrap();
        assert_eq!(ids(take_results(&pool, 10, None, 501).await.unwrap()), [first]);
        assert_eq!(of_thread(&pool, 10).await.unwrap().len(), 3);
    }

    #[tokio::test]
    async fn the_phone_copy_has_no_run_of_a_private_topic_and_no_tool_text() {
        let (dir, path, pool) = seeded().await;
        let shown = insert(&pool, &new_run(10), 100).await.unwrap();
        let hidden = insert(&pool, &NewRun { title: "diary".into(), prompt: "read my diary".into(), agreed_words: Some("go on, diarist".into()), ..new_run(20) }, 100).await.unwrap();
        for kind in [
            EngineEventKind::ToolCall { id: "t1".into(), name: "Bash".into(), input: json!({"command": "cat key"}) },
            EngineEventKind::ToolResult { tool_use_id: "t1".into(), content: "hunter2".into(), is_error: false },
            EngineEventKind::AssistantText { text: "all read".into(), message_id: None, stop_reason: None },
            EngineEventKind::TurnEnd,
        ] {
            append(&pool, shown, &event(None, kind), 110).await.unwrap();
        }
        append(&pool, hidden, &event(None, EngineEventKind::Notice { text: "diary of monday".into() }), 110).await.unwrap();
        pool.close().await;
        let copy = dir.path().join("copy.db");
        crate::db::vacuum_into(&path, &copy).await.unwrap();
        crate::db::scrub_for_mirror(&copy, "[private]").await.unwrap();

        let snap = crate::db::connect(&copy).await.unwrap();
        assert_eq!(get(&snap, hidden).await.unwrap(), None);
        assert_eq!(events(&snap, hidden).await.unwrap(), vec![]);
        let kept: Vec<EngineEventKind> = events(&snap, shown).await.unwrap().into_iter().map(|e| e.kind).collect();
        assert_eq!(kept, vec![
            EngineEventKind::ToolCall { id: "t1".into(), name: "Bash".into(), input: json!("[private]") },
            EngineEventKind::ToolResult { tool_use_id: "t1".into(), content: "[private]".into(), is_error: false },
            EngineEventKind::AssistantText { text: "all read".into(), message_id: None, stop_reason: None },
            EngineEventKind::TurnEnd,
        ]);
        snap.close().await;
        let raw = std::fs::read(&copy).unwrap();
        for secret in ["diary", "diarist", "hunter2", "cat key"] {
            assert!(!raw.windows(secret.len()).any(|w| w == secret.as_bytes()), "{secret} is left in the copy");
        }
    }
}
