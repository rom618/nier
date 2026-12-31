mod common;

use common::Env;
use nier::config::Runner;
use nier::db::now_ms;
use nier::platform::run::Usage;
use nier::services::run_records::{self, End, Record, ingest};
use nier::services::workers::token_hash;
use std::borrow::Cow;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

const TOKEN: &str = "made-up-token";
const DAY_MS: i64 = 24 * 3600 * 1000;

/// The runner on, and one conversation, number 10, whose worker was given `TOKEN`.
async fn env() -> Env {
    let env = common::env_with(|c| c.runner = Runner::BuiltIn).await;
    for sql in [
        "INSERT INTO topics (id, name, kind, folder, created, updated) VALUES (1, 'a', 'task', '/t/1', 1, 1)",
        "INSERT INTO threads (id, topic_id, title, created) VALUES (10, 1, 'a', 1)",
    ] {
        sqlx::query(sql).execute(&env.state.pool).await.unwrap();
    }
    nier::db::workers::insert(&env.state.pool, 10, "claude-code", &token_hash(TOKEN), 1).await.unwrap();
    run_records::switch(&env.state.config).unwrap();
    env
}

fn record(id: &str, cpu_ms: Option<u64>) -> Record {
    let usage = Usage { cpu_ms, peak: Some(2048), peak_full: Some(4096), read: Some(1), written: None };
    let end = End { at: 2000, code: 3, usage, left: 1, why: None };
    Record { v: 1, id: id.into(), worker: token_hash(TOKEN), pid: 4, start: 5, program: "cargo".into(), words_hash: "h".into(), folder: "f".into(), queued: 900, started: 1000, end: Some(end) }
}

fn put(env: &Env, record: &Record) -> PathBuf {
    let dir = run_records::dir(&env.state.config);
    run_records::write(&dir, record).unwrap();
    dir.join(format!("{}.json", record.id))
}

async fn pass(env: &Env) -> ingest::Report {
    ingest::pass(&env.state, &|_| None).await.unwrap()
}

type Row = (String, i64, String, String, Option<i64>, Option<i64>, Option<i64>, i64);

async fn rows(env: &Env) -> Vec<Row> {
    sqlx::query_as("SELECT id, thread_id, program, result, ended, exit_code, cpu_ms, left_behind FROM command_runs ORDER BY id").fetch_all(&env.state.pool).await.unwrap()
}

async fn days(env: &Env) -> Vec<(i64, String, i64, i64)> {
    sqlx::query_as("SELECT thread_id, day, commands, cpu_ms FROM command_days ORDER BY day").fetch_all(&env.state.pool).await.unwrap()
}

fn row(id: &str, result: &str, ended: Option<i64>, code: Option<i64>, cpu: Option<i64>, left: i64) -> Row {
    (id.into(), 10, "cargo".into(), result.into(), ended, code, cpu, left)
}

fn age(file: &std::path::Path, days: u64) {
    let then = SystemTime::now() - Duration::from_secs(days * 24 * 3600);
    std::fs::File::options().write(true).open(file).unwrap().set_modified(then).unwrap();
}

#[tokio::test]
async fn the_switch_and_the_variable_follow_the_setting() {
    let mut env = env().await;
    let on = (*env.state.config).clone();
    let off = nier::config::Config { runner: Runner::Off, ..on.clone() };
    let folder = run_records::dir(&on);
    assert_eq!(folder, on.db_path.parent().unwrap().join("command-runs"));
    assert_eq!(run_records::worker_env(&on), [("NIER_RUN_DIR".to_string(), folder.to_string_lossy().into_owned())]);
    assert!(run_records::on(&folder));
    put(&env, &record("a", None));
    pass(&env).await;
    run_records::switch(&off).unwrap();
    assert!(run_records::worker_env(&off).is_empty() && !run_records::on(&folder));
    run_records::switch(&off).unwrap();
    env.state.config = std::sync::Arc::new(on.clone());
    run_records::switch(&on).unwrap();
    assert!(run_records::on(&folder));
    assert_eq!(rows(&env).await.len(), 1);
}

#[tokio::test]
async fn off_from_the_start_makes_no_folder_and_reads_nothing() {
    let env = common::env().await;
    run_records::switch(&env.state.config).unwrap();
    ingest::spawn(env.state.clone());
    assert_eq!(pass(&env).await, ingest::Report::default());
    assert!(!run_records::dir(&env.state.config).exists());
}

#[tokio::test]
async fn switched_off_what_was_still_to_come_is_taken_in() {
    let mut env = env().await;
    let off = nier::config::Config { runner: Runner::Off, ..(*env.state.config).clone() };
    env.state.config = std::sync::Arc::new(off);
    run_records::switch(&env.state.config).unwrap();
    let file = put(&env, &record("a", None));
    ingest::spawn(env.state.clone());
    for _ in 0..200 {
        if !file.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!file.exists());
    assert_eq!(rows(&env).await.len(), 1);
}

#[tokio::test]
async fn a_second_of_processor_makes_a_row_and_less_is_added_to_its_day() {
    let env = env().await;
    let files = [put(&env, &record("long", Some(1000))), put(&env, &record("unknown", None)), put(&env, &record("short", Some(999))), put(&env, &record("shorter", Some(1)))];
    assert_eq!(pass(&env).await, ingest::Report { rows: 2, added: 2, lost: 0, refused: 0 });
    assert!(files.iter().all(|f| !f.exists()));
    assert_eq!(rows(&env).await, [row("long", "done", Some(2000), Some(3), Some(1000), 1), row("unknown", "done", Some(2000), Some(3), None, 1)]);
    let today: String = sqlx::query_scalar("SELECT date(1, 'unixepoch', 'localtime')").fetch_one(&env.state.pool).await.unwrap();
    assert_eq!(days(&env).await, [(10, today, 2, 1000)]);
    let kept: (String, String, i64, i64, Option<i64>, Option<i64>, Option<i64>, Option<i64>) =
        sqlx::query_as("SELECT words_hash, folder, queued, started, peak, peak_full, read_bytes, written_bytes FROM command_runs WHERE id = 'long'").fetch_one(&env.state.pool).await.unwrap();
    assert_eq!(kept, ("h".into(), "f".into(), 900, 1000, Some(2048), Some(4096), Some(1), None));
}

#[tokio::test]
async fn a_running_command_is_left_and_a_dead_supervisor_makes_it_lost() {
    let env = env().await;
    let file = put(&env, &Record { end: None, ..record("a", None) });
    let alive = ingest::pass(&env.state, &|pid| (pid == 4).then_some(5)).await.unwrap();
    assert_eq!(alive, ingest::Report::default());
    assert!(file.exists() && rows(&env).await.is_empty());
    // The same number, taken since by another process.
    let report = ingest::pass(&env.state, &|_| Some(6)).await.unwrap();
    assert_eq!(report, ingest::Report { rows: 1, added: 0, lost: 1, refused: 0 });
    assert_eq!(rows(&env).await, [row("a", "lost", None, None, None, 0)]);
    assert!(!file.exists());
}

#[tokio::test]
async fn an_end_written_as_the_supervisor_left_is_read() {
    let env = env().await;
    put(&env, &Record { end: None, ..record("a", None) });
    let dir = run_records::dir(&env.state.config);
    let ends = |_| {
        run_records::write(&dir, &record("a", None)).unwrap();
        None
    };
    assert_eq!(ingest::pass(&env.state, &ends).await.unwrap(), ingest::Report { rows: 1, added: 0, lost: 0, refused: 0 });
    assert_eq!(rows(&env).await, [row("a", "done", Some(2000), Some(3), None, 1)]);
}

#[tokio::test]
async fn a_record_read_twice_makes_one_row_and_a_dead_worker_keeps_its_conversation() {
    let env = env().await;
    sqlx::query("UPDATE workers SET state = 'dead'").execute(&env.state.pool).await.unwrap();
    for _ in 0..2 {
        put(&env, &record("a", None));
        pass(&env).await;
    }
    assert_eq!(rows(&env).await.len(), 1);
    let unknown = put(&env, &Record { worker: token_hash("another"), ..record("b", None) });
    assert_eq!(pass(&env).await, ingest::Report { rows: 0, added: 0, lost: 0, refused: 1 });
    assert!(!unknown.exists());
    assert_eq!(rows(&env).await.len(), 1);
}

#[tokio::test]
async fn a_file_that_cannot_be_used_waits_a_day_and_a_later_one_stays() {
    let env = env().await;
    let dir = run_records::dir(&env.state.config);
    let later = put(&env, &Record { v: 2, ..record("later", None) });
    let [broken, partial, other] = ["broken.json", "half.json.tmp", "note.txt"].map(|name| {
        let file = dir.join(name);
        std::fs::write(&file, "{").unwrap();
        file
    });
    assert_eq!(pass(&env).await, ingest::Report::default());
    assert!([&later, &broken, &partial, &other].iter().all(|f| f.exists()));
    for file in [&later, &broken, &partial, &other] {
        age(file, 2);
    }
    assert_eq!(pass(&env).await, ingest::Report::default());
    assert!(!broken.exists() && !partial.exists());
    assert!(later.exists() && other.exists() && run_records::on(&dir));
    assert!(rows(&env).await.is_empty());
}

#[tokio::test]
async fn the_secret_of_the_hashes_is_made_once_and_is_private() {
    let env = env().await;
    let dir = run_records::dir(&env.state.config);
    let key = run_records::key(&dir).unwrap();
    assert!(key.len() == 64 && nier::platform::files::is_private(&dir.join("key")).unwrap());
    run_records::switch(&env.state.config).unwrap();
    assert_eq!(run_records::key(&dir).unwrap(), key);
    let hash = run_records::keyed(&key, b"cargo test");
    assert_eq!(hash.len(), 32);
    assert_eq!(hash, run_records::keyed(&key, b"cargo test"));
    assert!(hash != run_records::keyed(&key, b"cargo build") && hash != run_records::keyed(b"another", b"cargo test"));
}

#[tokio::test]
async fn a_locked_database_keeps_the_record_until_it_can_take_it() {
    let env = env().await;
    let file = put(&env, &record("a", None));
    let mut other = env.state.pool.acquire().await.unwrap();
    sqlx::query("BEGIN IMMEDIATE").execute(&mut *other).await.unwrap();
    let state = env.state.clone();
    let taking = tokio::spawn(async move { ingest::pass(&state, &|_| None).await.unwrap() });
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(file.exists() && !taking.is_finished());
    sqlx::query("COMMIT").execute(&mut *other).await.unwrap();
    assert_eq!(taking.await.unwrap().rows, 1);
    assert!(!file.exists() && rows(&env).await.len() == 1);
}

#[tokio::test]
async fn rows_and_days_older_than_ninety_days_leave() {
    let env = env().await;
    let now = now_ms();
    for (id, age) in [("kept", 89), ("old", 91)] {
        let at = now - age * DAY_MS;
        put(&env, &Record { started: at, ..record(id, Some(5000)) });
        put(&env, &Record { started: at, ..record(&format!("{id}-small"), Some(5)) });
    }
    pass(&env).await;
    assert_eq!((rows(&env).await.len(), days(&env).await.len()), (2, 2));
    assert_eq!(ingest::prune(&env.state, now).await.unwrap(), 2);
    assert_eq!(rows(&env).await.iter().map(|r| r.0.as_str()).collect::<Vec<_>>(), ["kept"]);
    assert_eq!(days(&env).await.len(), 1);
}

#[tokio::test]
async fn a_database_from_before_gains_the_two_tables_and_keeps_its_rows() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("old.db");
    let options = sqlx::sqlite::SqliteConnectOptions::new().filename(&file).create_if_missing(true).foreign_keys(true);
    let pool = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect_with(options).await.unwrap();
    let full = sqlx::migrate!("./migrations");
    let old = sqlx::migrate::Migrator { migrations: Cow::Owned(full.iter().filter(|m| m.version < 66).cloned().collect()), ..sqlx::migrate::Migrator::DEFAULT };
    old.run(&pool).await.unwrap();
    sqlx::query("INSERT INTO topics (name, kind, folder, created, updated) VALUES ('kept', 'task', '/t/1', 1, 1)").execute(&pool).await.unwrap();
    pool.close().await;
    let pool = nier::db::connect(&file).await.unwrap();
    let names: Vec<String> = sqlx::query_scalar("SELECT name FROM topics").fetch_all(&pool).await.unwrap();
    assert_eq!(names, ["kept"]);
    let tables: Vec<String> = sqlx::query_scalar("SELECT name FROM sqlite_master WHERE type = 'table' AND name LIKE 'command_%' ORDER BY name").fetch_all(&pool).await.unwrap();
    assert_eq!(tables, ["command_days", "command_runs"]);
}

/// With the real program.
#[cfg(target_os = "linux")]
mod program {
    use super::*;
    use std::process::{Child, Command};

    fn nier_run(env: &Env, argv: &[&str]) -> Child {
        let mut command = Command::new(env!("CARGO_BIN_EXE_nier"));
        command.args(["run", "--"]).args(argv).env("NIER_RUN_DIR", run_records::dir(&env.state.config)).env("NIER_WORKER_TOKEN", TOKEN).env_remove("NIER_RUN_PARENT");
        command.spawn().unwrap()
    }

    fn files(env: &Env) -> Vec<PathBuf> {
        let dir = run_records::dir(&env.state.config);
        std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect()
    }

    async fn started(env: &Env) {
        for _ in 0..500 {
            if !files(env).is_empty() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("no record");
    }

    /// Nier as it is after a restart: a new state on the same database.
    async fn restarted(env: &Env) -> nier::AppState {
        let pool = nier::db::connect(&env.state.config.db_path).await.unwrap();
        nier::AppState::new(pool, env.state.config.clone(), env.engine.clone(), env.sink.clone())
    }

    #[tokio::test]
    async fn a_command_that_runs_through_a_restart_is_done() {
        let env = env().await;
        let mut child = nier_run(&env, &["sh", "-c", "sleep 2; ulimit -t 2; while :; do :; done"]);
        started(&env).await;
        let state = restarted(&env).await;
        let running = ingest::pass(&state, &nier::platform::proc::start_time).await.unwrap();
        assert_eq!(running, ingest::Report::default());
        assert!(!child.wait().unwrap().success());
        ingest::pass(&state, &nier::platform::proc::start_time).await.unwrap();
        let found = rows(&env).await;
        assert_eq!((found.len(), found[0].3.as_str()), (1, "done"), "{found:?}");
    }

    #[tokio::test]
    async fn a_command_whose_supervisor_was_killed_is_lost() {
        let env = env().await;
        let mut child = nier_run(&env, &["sleep", "30"]);
        started(&env).await;
        child.kill().unwrap();
        child.wait().unwrap();
        let state = restarted(&env).await;
        let report = ingest::pass(&state, &nier::platform::proc::start_time).await.unwrap();
        assert_eq!(report.lost, 1);
        let found = rows(&env).await;
        assert_eq!((found[0].3.as_str(), found[0].4, found[0].5), ("lost", None, None));
    }

    #[tokio::test]
    async fn no_text_of_a_command_reaches_the_disk() {
        let env = env().await;
        for argv in [&["true", "--token", "hunter2", "API_KEY=hunter3"][..], &["sh", "-c", "printf '' hunter4"]] {
            assert!(nier_run(&env, argv).wait().unwrap().success());
        }
        let mut programs = Vec::new();
        for file in files(&env) {
            let kept = std::fs::read_to_string(&file).unwrap();
            assert!(!["hunter", "--token", "API_KEY", "printf"].iter().any(|text| kept.contains(text)), "{kept}");
            programs.push(run_records::read(&file).unwrap().program);
        }
        programs.sort();
        assert_eq!(programs, ["sh", "true"]);
    }
}
