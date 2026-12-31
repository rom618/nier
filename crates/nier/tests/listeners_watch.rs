mod common;
use common::Env;
use nier::db::listeners::{self as q, ListenerRow};
use nier::db::{now_ms, topics as tq};
use nier::services::listeners::{CHECK_TIMEOUT, watch};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::Duration;

const MINUTE: i64 = 60_000;
const FAILS_UNTIL_OK: &str = if cfg!(windows) { "if (-not (Test-Path ok)) { [Console]::Error.WriteLine('boom'); exit 1 }" } else { "test -f ok || { echo boom >&2; exit 1; }" };
const ACCENTS_ONCE_THERE: &str = if cfg!(windows) { "if (Test-Path go) { echo 'é à' } else { exit 1 }" } else { "test -f go && echo 'é à'" };
/// A command that does not end, with a helper of its own that writes all the time.
const NEVER_ENDS: &str = if cfg!(windows) {
    "Start-Process -NoNewWindow powershell -ArgumentList '-NoProfile -Command while ($true) { Add-Content beat .; Start-Sleep -Milliseconds 100 }'; Start-Sleep 600"
} else {
    "(while :; do echo . >> beat; sleep 0.1; done) & sleep 600"
};

struct Topic {
    id: i64,
    thread: i64,
    folder: PathBuf,
}

async fn setup() -> (Env, Topic) {
    let env = common::env().await;
    let (s, v) = env.call("POST", "/api/topics", Some(json!({"name": "shop", "kind": "task"}))).await;
    assert_eq!(s, 200, "{v}");
    let id = v["id"].as_i64().unwrap();
    let folder = PathBuf::from(tq::get_topic(&env.state.pool, id).await.unwrap().unwrap().folder);
    std::fs::create_dir_all(&folder).unwrap();
    let thread = v["threads"][0]["id"].as_i64().unwrap();
    (env, Topic { id, thread, folder })
}

async fn add(env: &Env, thread: i64, source: &str, target: &str) -> i64 {
    let every = (source == "command").then_some(5);
    let input = json!({"name": "Watched", "source": source, "target": target, "every_min": every, "effect": "prompt", "effect_text": "Say what changed.", "with_text": true});
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/listeners"), Some(input)).await;
    assert_eq!(s, 200, "{v}");
    v["id"].as_i64().unwrap()
}

async fn check(env: &Env, id: i64) -> Value {
    let (s, v) = env.call("POST", &format!("/api/listeners/{id}/check"), None).await;
    assert_eq!(s, 200, "{v}");
    v
}

async fn row(env: &Env, id: i64) -> ListenerRow {
    q::get(&env.state.pool, id).await.unwrap().unwrap()
}

/// The row once a check started by a tick is written.
async fn checked_since(env: &Env, id: i64, before: Option<i64>) -> ListenerRow {
    for _ in 0..600 {
        let now = row(env, id).await;
        if now.last_check != before {
            return now;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("listener {id} was not checked");
}

/// The summary and text of each signal, oldest first.
async fn signals(env: &Env, id: i64) -> Vec<(String, Option<String>)> {
    let rows = q::signals_before(&env.state.pool, id, None, 100).await.unwrap();
    rows.into_iter().rev().map(|r| (r.summary, r.body)).collect()
}

fn set(folder: &Path, name: &str, text: &str) {
    std::fs::write(folder.join(name), text).unwrap();
}

fn answered(text: &str) -> (String, Option<String>) {
    ("answered".into(), Some(text.into()))
}

#[tokio::test]
async fn a_command_signals_only_an_output_it_has_not_shown() {
    let (env, t) = setup().await;
    set(&t.folder, "page.txt", "one\n");
    let id = add(&env, t.thread, "command", "cat page.txt").await;
    check(&env, id).await;
    check(&env, id).await;
    assert!(row(&env, id).await.seen.is_some());
    assert_eq!(signals(&env, id).await, []);
    set(&t.folder, "page.txt", "two\n");
    check(&env, id).await;
    let v = check(&env, id).await;
    assert_eq!(signals(&env, id).await, [answered("two")]);
    assert_eq!((&v["waiting"], &v["fails"], &v["last_error"]), (&json!(1), &json!(0), &Value::Null), "{v}");
    set(&t.folder, "page.txt", "  \n");
    check(&env, id).await;
    set(&t.folder, "page.txt", "two\n");
    check(&env, id).await;
    assert_eq!(signals(&env, id).await.len(), 1, "no output keeps what was seen");
}

#[tokio::test]
async fn a_silent_failure_is_nothing_new_and_a_said_one_is_a_failed_check() {
    let (env, t) = setup().await;
    let quiet = add(&env, t.thread, "command", ACCENTS_ONCE_THERE).await;
    check(&env, quiet).await;
    let after = row(&env, quiet).await;
    assert!(after.seen.is_some() && after.fails == 0 && after.last_error.is_none() && after.last_good.is_some(), "{after:?}");
    set(&t.folder, "go", "");
    check(&env, quiet).await;
    assert_eq!(signals(&env, quiet).await, [answered("é à")]);
    let loud = add(&env, t.thread, "command", FAILS_UNTIL_OK).await;
    let v = check(&env, loud).await;
    assert_eq!((&v["fails"], &v["last_error"], &v["last_good"]), (&json!(1), &json!("exit 1: boom"), &Value::Null), "{v}");
    assert!(row(&env, loud).await.seen.is_none());
    assert_eq!(signals(&env, loud).await, []);
}

#[tokio::test]
async fn a_command_over_the_time_of_a_check_is_stopped_with_what_it_started() {
    let (env, t) = setup().await;
    let id = add(&env, t.thread, "command", NEVER_ENDS).await;
    watch::tick(&env.state, now_ms()).await.unwrap();
    let beat = t.folder.join("beat");
    let written = || std::fs::metadata(&beat).map_or(0, |m| m.len());
    for _ in 0..300 {
        if written() > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(written() > 0, "the helper did not start");
    let (s, v) = env.call("POST", &format!("/api/listeners/{id}/check"), None).await;
    assert!(s == 409 && v["error"] == "this listener is being checked", "{s} {v}");
    // The helper may write before the time of the check is counted.
    common::wait_for("the end of the check", async || {
        tokio::time::pause();
        tokio::time::advance(CHECK_TIMEOUT + Duration::from_secs(1)).await;
        tokio::time::resume();
        row(&env, id).await.last_check.is_some()
    })
    .await;
    let after = row(&env, id).await;
    assert_eq!((after.fails, after.last_error.as_deref()), (1, Some("stopped after 60 s")));
    tokio::time::sleep(Duration::from_millis(500)).await;
    let left = written();
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(written(), left, "the helper goes on writing");
}

#[tokio::test]
async fn a_file_signals_once_it_is_the_same_at_two_checks() {
    let (env, t) = setup().await;
    let path = env.dir.path().join("prices.csv");
    std::fs::write(&path, "a").unwrap();
    let id = add(&env, t.thread, "file", path.to_str().unwrap()).await;
    check(&env, id).await;
    for grown in ["ab", "abc"] {
        std::fs::write(&path, grown).unwrap();
        assert_eq!(check(&env, id).await["waiting"], 0, "{grown}");
    }
    assert_eq!(check(&env, id).await["waiting"], 1);
    assert_eq!(check(&env, id).await["waiting"], 1);
    assert_eq!(signals(&env, id).await, [("3 bytes".to_string(), None)]);
    std::fs::remove_file(&path).unwrap();
    assert_eq!(check(&env, id).await["waiting"], 1);
    assert_eq!(row(&env, id).await.seen.as_deref(), Some("absent"));
    std::fs::write(&path, "a".repeat(2000)).unwrap();
    assert_eq!(check(&env, id).await["waiting"], 1);
    assert_eq!(check(&env, id).await["waiting"], 2);
    assert_eq!(signals(&env, id).await[1].0, "2 KB");

    let later = env.dir.path().join("later.csv");
    let id = add(&env, t.thread, "file", later.to_str().unwrap()).await;
    check(&env, id).await;
    std::fs::write(&later, "a").unwrap();
    check(&env, id).await;
    assert_eq!(check(&env, id).await["waiting"], 1, "a file that appears");

    let private = env.dir.path().join("secret");
    std::fs::write(&env.state.config.private_paths_file, format!("{}\n", private.display())).unwrap();
    let input = json!({"name": "Secret", "source": "file", "target": private.join("key"), "effect": "prompt", "effect_text": "Look.", "with_text": false});
    let (s, v) = env.call("POST", &format!("/api/threads/{}/listeners", t.thread), Some(input)).await;
    assert!(s == 400 && v["error"] == "target: is in a private path", "{s} {v}");
    #[cfg(unix)]
    {
        std::fs::create_dir_all(&private).unwrap();
        let link = env.dir.path().join("shortcut");
        std::os::unix::fs::symlink(&private, &link).unwrap();
        let input = json!({"name": "Linked", "source": "file", "target": link.join("key"), "effect": "prompt", "effect_text": "Look.", "with_text": false});
        let (s, v) = env.call("POST", &format!("/api/threads/{}/listeners", t.thread), Some(input)).await;
        assert!(s == 400 && v["error"] == "target: is in a private path", "through a link: {s} {v}");
    }
}

#[tokio::test]
async fn three_failures_show_and_space_the_checks_until_a_good_one() {
    let (env, t) = setup().await;
    let id = add(&env, t.thread, "command", FAILS_UNTIL_OK).await;
    for (fails, minutes, status) in [(1, 5, "listening"), (2, 5, "listening"), (3, 10, "failing"), (4, 20, "failing"), (5, 40, "failing"), (6, 60, "failing"), (7, 60, "failing")] {
        let v = check(&env, id).await;
        let gap = v["next_check"].as_i64().unwrap() - v["last_check"].as_i64().unwrap();
        assert_eq!((&v["fails"], &v["status"], gap), (&json!(fails), &json!(status), minutes * MINUTE), "{v}");
    }
    set(&t.folder, "ok", "");
    let v = check(&env, id).await;
    let gap = v["next_check"].as_i64().unwrap() - v["last_check"].as_i64().unwrap();
    assert_eq!((&v["fails"], &v["status"], &v["last_error"], gap), (&json!(0), &json!("listening"), &Value::Null, 5 * MINUTE), "{v}");
}

#[tokio::test]
async fn a_tick_checks_what_is_due_on_hold_too_and_nothing_paused_or_off() {
    let (env, t) = setup().await;
    set(&t.folder, "page.txt", "one");
    let id = add(&env, t.thread, "command", "cat page.txt").await;
    let (s, v) = env.call("POST", &format!("/api/listeners/{id}/state"), Some(json!({"to": "hold"}))).await;
    assert_eq!(s, 200, "{v}");
    watch::tick(&env.state, now_ms()).await.unwrap();
    let first = checked_since(&env, id, None).await;
    assert!(first.seen.is_some());

    set(&t.folder, "page.txt", "two");
    watch::tick(&env.state, first.next_check.unwrap() - 1).await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(row(&env, id).await.last_check, first.last_check, "not due yet");
    watch::tick(&env.state, first.next_check.unwrap()).await.unwrap();
    let second = checked_since(&env, id, first.last_check).await;
    assert_eq!(signals(&env, id).await, [answered("two")]);

    let later = now_ms() + 120 * MINUTE;
    assert_eq!(env.call("POST", &format!("/api/threads/{}/pause", t.thread), None).await.0, 200);
    set(&t.folder, "page.txt", "three");
    watch::tick(&env.state, later).await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(row(&env, id).await.last_check, second.last_check, "paused");
    assert_eq!(env.call("POST", &format!("/api/listeners/{id}/check"), None).await.0, 409);
    assert_eq!(env.call("POST", &format!("/api/threads/{}/resume", t.thread), None).await.0, 200);
    assert_eq!(env.call("POST", &format!("/api/topics/{}/archive", t.id), None).await.0, 200);
    watch::tick(&env.state, later).await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(row(&env, id).await.last_check, second.last_check, "archived");
    assert_eq!(signals(&env, id).await.len(), 1);
}

/// Nier killed: its tasks never end, so nothing of them stops what they started.
#[cfg(unix)]
#[tokio::test]
async fn a_restart_stops_the_check_the_run_before_left() {
    let (env, t) = setup().await;
    add(&env, t.thread, "command", NEVER_ENDS).await;
    watch::tick(&env.state, now_ms() + MINUTE).await.unwrap();
    let beat = t.folder.join("beat");
    let written = || std::fs::metadata(&beat).map_or(0, |m| m.len());
    common::wait_for("the helper", async || written() > 0).await;
    tokio::time::sleep(Duration::from_millis(300)).await;

    let old = env.state.clone();
    let mut state = nier::AppState::new(old.pool.clone(), old.config.clone(), std::sync::Arc::new(nier::engine::fake::FakeEngine::new()), env.sink.clone());
    state.client_token = old.client_token.clone();
    state.disk = old.disk.clone();
    let looping = nier::services::listeners::spawn(state);
    tokio::time::sleep(Duration::from_millis(500)).await;
    let left = written();
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(written(), left, "the helper goes on writing");
    looping.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_noted_number_that_is_now_another_process_is_left_alone() {
    let (env, _t) = setup().await;
    let mut sleeps = std::process::Command::new("sleep");
    std::os::unix::process::CommandExt::process_group(&mut sleeps, 0);
    let mut other = sleeps.arg("600").spawn().unwrap();
    sqlx::query("INSERT INTO listener_processes (pid, born) VALUES (?, 1)").bind(other.id()).execute(&env.state.pool).await.unwrap();
    nier::services::listeners::processes::stop_left(&env.state).await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let gone = other.try_wait().unwrap();
    other.kill().unwrap();
    other.wait().unwrap();
    assert!(gone.is_none(), "another process was killed");
    let noted: i64 = sqlx::query_scalar("SELECT count(*) FROM listener_processes").fetch_one(&env.state.pool).await.unwrap();
    assert_eq!(noted, 0);
}
