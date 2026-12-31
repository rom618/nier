mod common;
use common::{Env, wait_for};
use nier::AppState;
use nier::db::listeners::{self as q, SignalRow};
use nier::db::{now_ms, topics as tq};
use nier::engine::fake::FakeEngine;
use nier::platform::files;
use nier::services::listeners::{self, COMMAND_TIMEOUT, NewSignal, act, deliver, processes};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// Keeps what it is given, and where it was given.
const KEEPS: &str = if cfg!(windows) {
    "Copy-Item -LiteralPath $env:NIER_SIGNAL_FILE got.json; Set-Content where $env:NIER_SIGNAL_FILE; Write-Output done"
} else {
    "cp \"$NIER_SIGNAL_FILE\" got.json; printf %s \"$NIER_SIGNAL_FILE\" > where; cat /proc/$$/cmdline > line 2>/dev/null; echo done"
};
const COUNTS: &str = if cfg!(windows) { "Add-Content runs (Get-Content -Raw -LiteralPath $env:NIER_SIGNAL_FILE)" } else { "cat \"$NIER_SIGNAL_FILE\" >> runs; echo >> runs" };
const FAILS_UNTIL_OK: &str = if cfg!(windows) {
    "Write-Output out; if (-not (Test-Path ok)) { [Console]::Error.WriteLine('no space left'); exit 3 }"
} else {
    "echo out; test -f ok || { echo 'no space left' >&2; exit 3; }"
};
/// A command that says where its signals are and does not end.
const SAYS_WHERE_AND_WAITS: &str = if cfg!(windows) { "Set-Content where $env:NIER_SIGNAL_FILE; Start-Sleep 600" } else { "printf %s \"$NIER_SIGNAL_FILE\" > where; sleep 600" };
/// A command that does not end, with a helper of its own that writes all the time.
const NEVER_ENDS: &str = if cfg!(windows) {
    "Write-Output started; Start-Process -NoNewWindow powershell -ArgumentList '-NoProfile -Command while ($true) { Add-Content beat .; Start-Sleep -Milliseconds 100 }'; Start-Sleep 600"
} else {
    "echo started; (while :; do echo . >> beat; sleep 0.1; done) & sleep 600"
};

struct Rig {
    env: Env,
    topic: i64,
    thread: i64,
    folder: PathBuf,
}

async fn rig() -> Rig {
    let env = common::env().await;
    let (s, v) = env.call("POST", "/api/topics", Some(json!({"name": "shop", "kind": "task"}))).await;
    assert_eq!(s, 200, "{v}");
    let topic = v["id"].as_i64().unwrap();
    let folder = PathBuf::from(tq::get_topic(&env.state.pool, topic).await.unwrap().unwrap().folder);
    std::fs::create_dir_all(&folder).unwrap();
    let thread = v["threads"][0]["id"].as_i64().unwrap();
    Rig { env, topic, thread, folder }
}

async fn add(r: &Rig, command: &str) -> i64 {
    let input = json!({"name": "Deploy", "source": "webhook", "effect": "command", "effect_text": command, "with_text": false});
    let (s, v) = r.env.call("POST", &format!("/api/threads/{}/listeners", r.thread), Some(input)).await;
    assert_eq!(s, 200, "{v}");
    v["id"].as_i64().unwrap()
}

async fn record(env: &Env, listener: i64, body: &str) -> i64 {
    let row = q::get(&env.state.pool, listener).await.unwrap().unwrap();
    let signal = NewSignal { summary: "text".into(), body: Some(body.into()), delivery: None };
    listeners::record(&env.state, &row, signal).await.unwrap().unwrap()
}

async fn rows(env: &Env, listener: i64) -> Vec<SignalRow> {
    let mut rows = q::signals_before(&env.state.pool, listener, None, 100).await.unwrap();
    rows.reverse();
    rows
}

async fn states(env: &Env, listener: i64) -> Vec<String> {
    rows(env, listener).await.into_iter().map(|r| r.state).collect()
}

async fn until(env: &Env, listener: i64, expected: &[&str]) {
    wait_for("the states of the signals", async || states(env, listener).await == expected).await;
}

async fn tick(env: &Env) {
    act::tick(&env.state, now_ms()).await.unwrap();
}

async fn post(env: &Env, path: String, body: Option<Value>) {
    let (s, v) = env.call("POST", &path, body).await;
    assert_eq!(s, 200, "{v}");
}

async fn view(r: &Rig, id: i64) -> Value {
    let (s, v) = r.env.call("GET", &format!("/api/topics/{}/listeners", r.topic), None).await;
    assert_eq!(s, 200, "{v}");
    v["listeners"].as_array().unwrap().iter().find(|l| l["id"] == id).unwrap().clone()
}

/// Waits for the helper of `NEVER_ENDS` to write.
async fn beating(r: &Rig) -> impl Fn() -> u64 + use<> {
    let beat = r.folder.join("beat");
    let written = move || std::fs::metadata(&beat).map_or(0, |m| m.len());
    wait_for("the helper", async || written() > 0).await;
    written
}

async fn silent(written: impl Fn() -> u64) {
    tokio::time::sleep(Duration::from_millis(500)).await;
    let left = written();
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(written(), left, "the helper goes on writing");
}

#[tokio::test]
async fn what_was_received_is_only_in_the_private_file_which_is_gone_after() {
    let r = rig().await;
    let id = add(&r, KEEPS).await;
    let hostile = "$(touch pwned) `touch pwned` \"'& ; | > pwned\n%TEMP% é";
    let signal = record(&r.env, id, hostile).await;
    tick(&r.env).await;
    until(&r.env, id, &["done"]).await;

    let got: Value = serde_json::from_str(&std::fs::read_to_string(r.folder.join("got.json")).unwrap()).unwrap();
    let row = &rows(&r.env, id).await[0];
    assert_eq!(got, json!([{"id": signal, "ts": row.ts, "summary": "text", "body": hostile}]));
    assert!(!r.folder.join("pwned").exists());
    let line = std::fs::read_to_string(r.folder.join("line")).unwrap_or_default();
    assert!(!line.contains("pwned\n"), "{line}");
    let file = std::fs::read_to_string(r.folder.join("where")).unwrap();
    assert!(!file.trim().is_empty() && !PathBuf::from(file.trim()).exists(), "{file}");
    assert_eq!((row.exit_code, row.result.as_deref(), row.acted_at.is_some()), (Some(0), Some("done"), true), "{row:?}");
}

#[tokio::test]
async fn what_a_stop_left_is_removed_at_start_and_a_running_command_keeps_its_files() {
    let r = rig().await;
    let dir = processes::files_dir(&r.env.state);
    let left = dir.join("nier-signal-left.json");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(&left, "received").unwrap();
    let id = add(&r, SAYS_WHERE_AND_WAITS).await;
    record(&r.env, id, "a").await;
    let looping = listeners::spawn(r.env.state.clone());
    let said = || std::fs::read_to_string(r.folder.join("where")).unwrap_or_default().trim().to_string();
    wait_for("the command", async || !said().is_empty()).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let file = PathBuf::from(said());
    assert!(!left.exists(), "what was left is still there");
    assert_eq!(file.parent(), Some(dir.as_path()));
    assert!(file.exists(), "the running command lost its file");
    assert!(files::is_private(&dir).unwrap());
    act::stop(&r.env.state, id);
    wait_for("the file gone with its run", async || !file.exists()).await;
    looping.abort();
}

#[tokio::test]
async fn a_run_keeps_its_exit_code_and_the_end_of_its_output() {
    let r = rig().await;
    let id = add(&r, FAILS_UNTIL_OK).await;
    record(&r.env, id, "a").await;
    tick(&r.env).await;
    until(&r.env, id, &["failed"]).await;
    let row = &rows(&r.env, id).await[0];
    let result = row.result.clone().unwrap();
    assert!(row.exit_code == Some(3) && result.contains("out") && result.contains("no space left"), "{row:?}");
    let v = view(&r, id).await;
    assert_eq!((&v["status"], &v["today"]["runs"]), (&json!("failing"), &json!(1)), "{v}");

    std::fs::write(r.folder.join("ok"), "").unwrap();
    record(&r.env, id, "b").await;
    tick(&r.env).await;
    until(&r.env, id, &["failed", "done"]).await;
    assert_eq!(view(&r, id).await["status"], "listening");

    let long = add(&r, if cfg!(windows) { "Write-Output ('x' * 9000); Write-Output end" } else { "head -c 9000 /dev/zero | tr '\\0' x; echo end" }).await;
    record(&r.env, long, "a").await;
    tick(&r.env).await;
    until(&r.env, long, &["done"]).await;
    let result = rows(&r.env, long).await[0].result.clone().unwrap();
    assert!(result.chars().count() == 2_000 && result.ends_with("end"), "{}", result.len());
}

#[tokio::test]
async fn each_signal_is_a_run_and_all_a_hold_kept_go_in_one() {
    let r = rig().await;
    let id = add(&r, COUNTS).await;
    let looping = listeners::spawn(r.env.state.clone());
    post(&r.env, format!("/api/listeners/{id}/state"), Some(json!({"to": "hold"}))).await;
    let kept = [record(&r.env, id, "a").await, record(&r.env, id, "b").await, record(&r.env, id, "c").await];
    tick(&r.env).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(states(&r.env, id).await, ["waiting"; 3]);
    let runs = || {
        let text = std::fs::read_to_string(r.folder.join("runs")).unwrap_or_default();
        let lists = text.lines().filter(|l| !l.trim().is_empty()).map(|l| serde_json::from_str::<Value>(l).unwrap());
        lists.map(|list| list.as_array().unwrap().iter().map(|s| s["id"].as_i64().unwrap()).collect::<Vec<_>>()).collect::<Vec<_>>()
    };
    post(&r.env, format!("/api/listeners/{id}/state"), Some(json!({"to": "on"}))).await;
    until(&r.env, id, &["done"; 3]).await;
    assert_eq!(runs(), [kept.to_vec()]);

    let later = [record(&r.env, id, "d").await, record(&r.env, id, "e").await];
    until(&r.env, id, &["done"; 5]).await;
    assert_eq!(runs(), [kept.to_vec(), vec![later[0]], vec![later[1]]]);
    assert_eq!(view(&r, id).await["today"]["runs"], 3);
    looping.abort();
}

#[tokio::test]
async fn removing_a_listener_stops_its_command_and_what_it_started() {
    let r = rig().await;
    let id = add(&r, NEVER_ENDS).await;
    record(&r.env, id, "a").await;
    tick(&r.env).await;
    let written = beating(&r).await;
    record(&r.env, id, "b").await;
    tick(&r.env).await;
    assert_eq!(states(&r.env, id).await, ["running", "waiting"], "one run at a time");
    assert_eq!(view(&r, id).await["status"], "running");
    let (s, v) = r.env.call("DELETE", &format!("/api/listeners/{id}"), None).await;
    assert_eq!(s, 204, "{v}");
    silent(written).await;
}

#[tokio::test]
async fn a_restart_during_a_run_leaves_it_unknown_and_never_run_again() {
    let mut r = rig().await;
    let id = add(&r, NEVER_ENDS).await;
    record(&r.env, id, "a").await;
    tick(&r.env).await;
    let written = beating(&r).await;
    let old = r.env.state.clone();
    let engine = Arc::new(FakeEngine::new());
    let mut state = AppState::new(old.pool.clone(), old.config.clone(), engine.clone(), r.env.sink.clone());
    state.client_token = old.client_token.clone();
    state.disk = old.disk.clone();
    r.env.state = state;
    act::stop(&old, id);
    deliver::settle(&r.env.state).await.unwrap();
    silent(written).await;
    tick(&r.env).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(states(&r.env, id).await, ["unknown"]);
}

#[tokio::test]
async fn a_command_over_its_time_is_stopped_with_what_it_started() {
    let r = rig().await;
    let id = add(&r, NEVER_ENDS).await;
    record(&r.env, id, "a").await;
    tick(&r.env).await;
    let written = beating(&r).await;
    // The helper may write before the time of the command is counted.
    wait_for("the end of the command", async || {
        tokio::time::pause();
        tokio::time::advance(COMMAND_TIMEOUT + Duration::from_secs(1)).await;
        tokio::time::resume();
        states(&r.env, id).await == ["failed"]
    })
    .await;
    let row = &rows(&r.env, id).await[0];
    assert_eq!(row.exit_code, None);
    assert!(row.result.as_deref().unwrap().ends_with("stopped after 10 min"), "{row:?}");
    silent(written).await;
}

#[tokio::test]
async fn nothing_runs_while_the_topic_is_paused_or_archived_and_a_missing_folder_is_said() {
    let r = rig().await;
    let id = add(&r, COUNTS).await;
    record(&r.env, id, "a").await;
    let waits = async |why: &str| {
        tick(&r.env).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(states(&r.env, id).await, ["waiting"], "{why}");
    };
    post(&r.env, format!("/api/threads/{}/pause", r.thread), None).await;
    waits("paused").await;
    post(&r.env, format!("/api/threads/{}/resume", r.thread), None).await;
    post(&r.env, format!("/api/topics/{}/archive", r.topic), None).await;
    waits("archived").await;
    post(&r.env, format!("/api/topics/{}/unarchive", r.topic), None).await;
    std::fs::remove_dir_all(&r.folder).unwrap();
    tick(&r.env).await;
    until(&r.env, id, &["failed"]).await;
    assert_eq!(rows(&r.env, id).await[0].result.as_deref(), Some("cannot start: the topic's folder is missing"));
}

/// Nier killed: its tasks never end, so nothing of them stops what they started.
#[cfg(unix)]
#[tokio::test]
async fn a_restart_stops_the_command_the_run_before_left() {
    let mut r = rig().await;
    let id = add(&r, NEVER_ENDS).await;
    record(&r.env, id, "a").await;
    tick(&r.env).await;
    let written = beating(&r).await;
    let old = r.env.state.clone();
    let mut state = AppState::new(old.pool.clone(), old.config.clone(), Arc::new(FakeEngine::new()), r.env.sink.clone());
    state.client_token = old.client_token.clone();
    state.disk = old.disk.clone();
    r.env.state = state;
    let looping = listeners::spawn(r.env.state.clone());
    silent(written).await;
    looping.abort();
}

async fn number(env: &Env, query: &str) -> i64 {
    sqlx::query_scalar(sqlx::AssertSqlSafe(query.to_string())).fetch_one(&env.state.pool).await.unwrap()
}

async fn sql(env: &Env, statement: &str) {
    sqlx::query(sqlx::AssertSqlSafe(statement.to_string())).execute(&env.state.pool).await.unwrap();
}

#[tokio::test]
async fn what_cannot_be_written_waits_for_the_next_tick_and_runs_once() {
    let r = rig().await;
    let id = add(&r, COUNTS).await;
    sql(&r.env, "CREATE TABLE tries (n INTEGER)").await;
    sql(&r.env, "CREATE TRIGGER no_claim BEFORE UPDATE ON listener_signals WHEN NEW.state = 'running' BEGIN INSERT INTO tries VALUES (1); SELECT RAISE(FAIL, 'disk full'); END").await;
    let looping = listeners::spawn(r.env.state.clone());
    record(&r.env, id, "a").await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    let tries = number(&r.env, "SELECT count(*) FROM tries").await;
    assert!((1..=2).contains(&tries), "{tries} tries in 3 s");
    assert_eq!(states(&r.env, id).await, ["waiting"]);
    looping.abort();

    sql(&r.env, "DROP TRIGGER no_claim").await;
    sql(&r.env, "CREATE TRIGGER no_end BEFORE UPDATE ON listener_signals WHEN NEW.state = 'done' BEGIN SELECT RAISE(ABORT, 'disk full'); END").await;
    tick(&r.env).await;
    let runs = || std::fs::read_to_string(r.folder.join("runs")).unwrap_or_default().matches("\"id\"").count();
    wait_for("the run", async || runs() == 1).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    tick(&r.env).await;
    assert_eq!((states(&r.env, id).await, runs()), (vec!["running".to_string()], 1));
    sql(&r.env, "DROP TRIGGER no_end").await;
    tokio::time::pause();
    tokio::time::advance(listeners::TICK + Duration::from_secs(1)).await;
    tokio::time::resume();
    until(&r.env, id, &["done"]).await;
    assert_eq!((runs(), view(&r, id).await["today"]["runs"].clone()), (1, json!(1)));
}
