mod common;
use axum::Router;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::get;
use nier::platform::{files, shell};
use nier::services::update::{self, Options, Outcome, Phase};
use sha2::{Digest, Sha256};
#[cfg(target_os = "linux")]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const LINUX_ARM64: bool = cfg!(all(target_os = "linux", target_arch = "aarch64"));
const MANIFEST: &str = if cfg!(windows) { "/latest-windows.json" } else if cfg!(target_os = "macos") { "/latest-macos.json" } else if LINUX_ARM64 { "/latest-aarch64.json" } else { "/latest.json" };
const ARCHIVE: &str = if cfg!(windows) { "nier-windows-x86_64.tar.gz" } else if cfg!(target_os = "macos") { "nier-macos-aarch64.tar.gz" } else if LINUX_ARM64 { "nier-linux-aarch64.tar.gz" } else { "nier-linux-x86_64.tar.gz" };
const NIER: &str = if cfg!(windows) { "nier.exe" } else { "nier" };
const CLIENT: &str = if cfg!(windows) { "nier-client.exe" } else { "nier-client" };

#[derive(Clone)]
struct Fake {
    latest: Arc<Mutex<serde_json::Value>>,
    tarball: Arc<Mutex<Vec<u8>>>,
    stale: Arc<Mutex<(Vec<u8>, u32)>>,
    served: Arc<Mutex<u32>>,
    health: Arc<Mutex<serde_json::Value>>,
    delivering: Arc<Mutex<u64>>,
    crash: Arc<Mutex<Option<Crash>>>,
}

/// Another process answers from the second look at the health after the restart.
struct Crash {
    calls: PathBuf,
    again: serde_json::Value,
    seen: bool,
}

async fn latest_json(State(f): State<Fake>) -> impl IntoResponse {
    let v = f.latest.lock().unwrap().clone();
    ([(header::CONTENT_TYPE, "application/json")], v.to_string())
}

async fn tarball(State(f): State<Fake>) -> impl IntoResponse {
    *f.served.lock().unwrap() += 1;
    let mut stale = f.stale.lock().unwrap();
    if stale.1 > 0 {
        stale.1 -= 1;
        return stale.0.clone();
    }
    f.tarball.lock().unwrap().clone()
}

async fn health(State(f): State<Fake>) -> impl IntoResponse {
    if let Some(crash) = f.crash.lock().unwrap().as_mut()
        && std::fs::read_to_string(&crash.calls).is_ok_and(|calls| calls.contains("restart nier"))
        && std::mem::replace(&mut crash.seen, true)
    {
        *f.health.lock().unwrap() = crash.again.clone();
    }
    let mut v = f.health.lock().unwrap().clone();
    v["delivering"] = serde_json::json!(*f.delivering.lock().unwrap());
    let status = if v["ok"] == true { StatusCode::OK } else { StatusCode::SERVICE_UNAVAILABLE };
    (status, [(header::CONTENT_TYPE, "application/json")], v.to_string())
}

fn make_tarball(work: &Path, build: &str) -> Vec<u8> {
    let src = work.join(format!("src-{build}"));
    std::fs::create_dir_all(src.join("web")).unwrap();
    std::fs::write(src.join(NIER), format!("binary {build}")).unwrap();
    std::fs::write(src.join(CLIENT), format!("client {build}")).unwrap();
    #[cfg(windows)]
    std::fs::write(src.join("nierw.exe"), format!("supervisor {build}")).unwrap();
    std::fs::write(src.join("web/index.html"), "x").unwrap();
    std::fs::write(src.join("BUILD"), build).unwrap();
    let out = work.join(format!("{build}.tar.gz"));
    let status = shell::tar().arg("-czf").arg(&out).arg("-C").arg(&src).arg(".").status().unwrap();
    assert!(status.success());
    std::fs::read(out).unwrap()
}

struct Setup {
    _work: tempfile::TempDir,
    dir: PathBuf,
    calls: PathBuf,
    fake: Fake,
    opts: Options,
}

async fn setup(new_build: &str, running: &str, health_build: &str) -> Setup {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let work = tempfile::tempdir().unwrap();
    let bytes = make_tarball(work.path(), new_build);
    let sum = hex::encode(Sha256::digest(&bytes));
    let fake = Fake {
        latest: Arc::new(Mutex::new(serde_json::json!({"build": new_build, "commit": "c0ffee", "subject": "a change", "sha256": sum, "committed_at": nier::build_time() + 1000}))),
        tarball: Arc::new(Mutex::new(bytes)),
        stale: Arc::new(Mutex::new((Vec::new(), 0))),
        served: Arc::new(Mutex::new(0)),
        health: Arc::new(Mutex::new(serde_json::json!({"ok": true, "build": health_build}))),
        delivering: Arc::new(Mutex::new(0)),
        crash: Arc::new(Mutex::new(None)),
    };
    let app = Router::new().route(MANIFEST, get(latest_json)).route(&format!("/{ARCHIVE}"), get(tarball)).route("/api/health", get(health)).with_state(fake.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let calls = work.path().join("systemctl-calls");
    let script = common::fake_program(work.path(), "systemctl", &format!("echo \"{NOW} $@\" >> {}", common::sh_path(&calls)));
    let dir = work.path().join("lib");
    std::fs::create_dir_all(dir.join("releases")).unwrap();
    let db_path = work.path().join("nier.db");
    nier::db::connect(&db_path).await.unwrap().close().await;
    let opts = Options {
        url: format!("http://{addr}"),
        dir: dir.clone(),
        current_build: running.to_string(),
        current_time: nier::build_time(),
        systemctl: script.to_string_lossy().into_owned(),
        health_url: format!("http://{addr}/api/health"),
        health_wait: Duration::from_millis(1500),
        health_every: Duration::from_millis(100),
        drain_wait: Duration::from_millis(500),
        retry_delay: Duration::from_millis(50),
        stall: Duration::from_millis(500),
        state_refresh: Duration::from_millis(200),
        db_path,
    };
    Setup { _work: work, dir, calls, fake, opts }
}

/// The time in nanoseconds: the `date` of a Mac has none.
const NOW: &str = if cfg!(target_os = "macos") { "$(perl -MTime::HiRes=time -e 'printf \"%.0f\", time * 1e9')" } else { "$(date +%s%N)" };

fn call_lines(calls: &Path) -> Vec<(u128, String)> {
    std::fs::read_to_string(calls)
        .unwrap()
        .lines()
        .map(|l| {
            let (t, rest) = l.split_once(' ').unwrap();
            // On Windows and on a Mac `systemctl --user` is `nier service`.
            let rest = if cfg!(any(windows, target_os = "macos")) { rest.replacen("service ", "--user ", 1) } else { rest.to_string() };
            (t.parse().unwrap(), rest)
        })
        .collect()
}

fn systemctl_args(calls: &Path) -> Vec<String> {
    call_lines(calls).into_iter().map(|(_, a)| a).collect()
}

fn restart_times(calls: &Path) -> Vec<u128> {
    call_lines(calls).into_iter().filter(|(_, a)| a == "--user restart nier").map(|(t, _)| t).collect()
}

fn nanos() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
}

fn old_release(dir: &Path, name: &str, age: u64) {
    let p = dir.join("releases").join(name);
    std::fs::create_dir_all(&p).unwrap();
    std::fs::write(p.join(NIER), name).unwrap();
    let t = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(age);
    files::set_dir_mtime(&p, t).unwrap();
}

/// An installed `old1` with its client, at the top of the folder too.
fn old_client(dir: &Path) {
    std::fs::write(dir.join("releases/old1").join(CLIENT), "client old1").unwrap();
    std::fs::write(dir.join(CLIENT), "client old1").unwrap();
}

/// The client of a Mac is the application in `~/Applications`, not a file of the releases folder.
fn assert_client(dir: &Path, holds: &str) {
    if !cfg!(target_os = "macos") {
        assert_eq!(std::fs::read_to_string(dir.join(CLIENT)).unwrap(), holds);
    }
}

fn releases(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir.join("releases")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    v.sort();
    v
}

/// The target of `current` inside `dir`: a Windows junction holds the whole path.
fn link(dir: &Path) -> Option<PathBuf> {
    let target = std::fs::read_link(dir.join("current")).ok()?;
    Some(target.strip_prefix(dir).map(Path::to_path_buf).unwrap_or(target))
}

#[tokio::test]
async fn uc_update_1_apply_switches_current_installs_the_client_and_keeps_three_releases() {
    let s = setup("newbuild0001", "old4", "newbuild0001").await;
    for (i, n) in ["old1", "old2", "old3", "old4"].iter().enumerate() {
        old_release(&s.dir, n, 1000 + i as u64);
    }
    common::symlink_dir(Path::new("releases/old4"), &s.dir.join("current"));
    let out = update::apply(&s.opts, &|_| {}).await.unwrap();
    assert_eq!(out, Outcome::Updated { build: "newbuild0001".into() });
    assert_eq!(link(&s.dir).unwrap(), Path::new("releases/newbuild0001"));
    assert_eq!(std::fs::read_to_string(s.dir.join("current").join(NIER)).unwrap(), "binary newbuild0001");
    assert_client(&s.dir, "client newbuild0001");
    #[cfg(target_os = "linux")]
    assert!(std::fs::metadata(s.dir.join(CLIENT)).unwrap().permissions().mode() & 0o111 != 0);
    assert_eq!(releases(&s.dir), ["newbuild0001", "old3", "old4"]);
    assert_eq!(restart_times(&s.calls).len(), 1);
    let st = update::read_state(&s.dir).unwrap();
    assert_eq!((st.state, st.build.as_str()), (Phase::Done, "newbuild0001"));
    assert!(!s.dir.join("releases/newbuild0001.tmp").exists());
    assert!(!s.dir.join(format!("{ARCHIVE}.part")).exists());
}

#[tokio::test]
async fn uc_update_2_a_bad_checksum_changes_nothing() {
    let s = setup("newbuild0001", "old1", "newbuild0001").await;
    old_release(&s.dir, "old1", 1000);
    common::symlink_dir(Path::new("releases/old1"), &s.dir.join("current"));
    s.fake.latest.lock().unwrap()["sha256"] = serde_json::json!("0".repeat(64));
    let err = update::apply(&s.opts, &|_| {}).await.unwrap_err();
    assert!(err.to_string().contains("sha256"), "{err}");
    assert_eq!(link(&s.dir).unwrap(), Path::new("releases/old1"));
    assert_eq!(releases(&s.dir), ["old1"]);
    assert!(!s.calls.exists());
    assert!(!s.dir.join(CLIENT).exists());
    assert!(!s.dir.join(format!("{ARCHIVE}.part")).exists());
    let st = update::read_state(&s.dir).unwrap();
    assert_eq!((st.state, st.step.as_str()), (Phase::Failed, "verify"));
    assert!(st.error.unwrap().contains("sha256"));
}

#[tokio::test]
async fn uc_update_3_health_that_never_reaches_the_new_build_rolls_back() {
    let s = setup("newbuild0001", "old1", "old1").await;
    old_release(&s.dir, "old1", 1000);
    old_client(&s.dir);
    common::symlink_dir(Path::new("releases/old1"), &s.dir.join("current"));
    let err = update::apply(&s.opts, &|_| {}).await.unwrap_err();
    assert!(err.to_string().contains("health"), "{err}");
    assert_eq!(link(&s.dir).unwrap(), Path::new("releases/old1"));
    assert_eq!(systemctl_args(&s.calls), ["--user daemon-reload", "--user restart nier", "--user stop nier", "--user daemon-reload", "--user start nier"]);
    let st = update::read_state(&s.dir).unwrap();
    assert_eq!((st.state, st.build.as_str(), st.step.as_str()), (Phase::RolledBack, "newbuild0001", "health"));
    assert!(st.error.is_some());
    assert_client(&s.dir, "client old1");
}

#[tokio::test]
async fn uc_update_8_the_systemd_reload_comes_before_each_restart() {
    let s = setup("newbuild0001", "old1", "newbuild0001").await;
    old_release(&s.dir, "old1", 1000);
    common::symlink_dir(Path::new("releases/old1"), &s.dir.join("current"));
    update::apply(&s.opts, &|_| {}).await.unwrap();
    assert_eq!(systemctl_args(&s.calls), ["--user daemon-reload", "--user restart nier"]);
}

#[tokio::test]
async fn uc_update_4_the_running_build_is_a_no_op() {
    let s = setup("samebuild001", "samebuild001", "samebuild001").await;
    let out = update::apply(&s.opts, &|_| {}).await.unwrap();
    assert_eq!(out, Outcome::Unchanged);
    assert!(releases(&s.dir).is_empty());
    assert!(!s.calls.exists());
    assert_eq!(update::read_state(&s.dir), None);
}

#[tokio::test]
async fn an_older_commit_is_not_offered_and_apply_downloads_nothing() {
    let s = setup("oldercommit1", "running0001", "running0001").await;
    s.fake.latest.lock().unwrap()["committed_at"] = serde_json::json!(nier::build_time() - 1000);
    assert!(!update::check(&s.opts.url, "running0001", s.opts.current_time).await.unwrap().available);
    let out = update::apply(&s.opts, &|_| {}).await.unwrap();
    assert_eq!(out, Outcome::Unchanged);
    assert_eq!(*s.fake.served.lock().unwrap(), 0);
    assert!(releases(&s.dir).is_empty());
    assert!(!s.calls.exists());
}

#[tokio::test]
async fn a_manifest_without_a_commit_time_is_not_offered() {
    let s = setup("notimebuild01", "running0001", "running0001").await;
    s.fake.latest.lock().unwrap().as_object_mut().unwrap().remove("committed_at");
    assert!(!update::check(&s.opts.url, "running0001", s.opts.current_time).await.unwrap().available);
    assert_eq!(update::apply(&s.opts, &|_| {}).await.unwrap(), Outcome::Unchanged);
    assert_eq!(*s.fake.served.lock().unwrap(), 0);
}

#[tokio::test]
async fn uc_update_5_waits_for_deliveries_before_restarting() {
    let mut s = setup("newbuild0001", "old1", "newbuild0001").await;
    s.opts.drain_wait = Duration::from_secs(3);
    old_release(&s.dir, "old1", 1000);
    common::symlink_dir(Path::new("releases/old1"), &s.dir.join("current"));
    *s.fake.delivering.lock().unwrap() = 1;
    let counter = s.fake.delivering.clone();
    let cleared = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(600)).await;
        *counter.lock().unwrap() = 0;
        nanos()
    });
    let dir = s.dir.clone();
    let seen = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        link(&dir)
    });
    let out = update::apply(&s.opts, &|_| {}).await.unwrap();
    assert_eq!(out, Outcome::Updated { build: "newbuild0001".into() });
    assert_eq!(seen.await.unwrap(), Some(PathBuf::from("releases/old1")));
    let cleared_at = cleared.await.unwrap();
    let times = restart_times(&s.calls);
    assert_eq!(times.len(), 1);
    assert!(times[0] >= cleared_at - 50_000_000, "restarted {} ns before the deliveries ended", cleared_at - times[0]);
}

#[tokio::test]
async fn uc_update_6_a_delivery_that_never_ends_does_not_block_the_update() {
    let mut s = setup("newbuild0001", "old1", "newbuild0001").await;
    s.opts.drain_wait = Duration::from_millis(300);
    old_release(&s.dir, "old1", 1000);
    common::symlink_dir(Path::new("releases/old1"), &s.dir.join("current"));
    *s.fake.delivering.lock().unwrap() = 1;
    let out = update::apply(&s.opts, &|_| {}).await.unwrap();
    assert_eq!(out, Outcome::Updated { build: "newbuild0001".into() });
    assert_eq!(restart_times(&s.calls).len(), 1);
    assert_eq!(update::read_state(&s.dir).unwrap().state, Phase::Done);
}

#[tokio::test]
async fn check_reports_the_latest_build_and_whether_it_differs() {
    let s = setup("newbuild0001", "old1", "old1").await;
    let c = update::check(&s.opts.url, "old1", s.opts.current_time).await.unwrap();
    assert!(c.available);
    assert_eq!(c.latest.build, "newbuild0001");
    assert_eq!(c.latest.subject, "a change");
    assert!(!update::check(&s.opts.url, "newbuild0001", s.opts.current_time).await.unwrap().available);
}

#[tokio::test]
async fn uc_update_9_a_stale_tarball_right_after_a_release_is_downloaded_again() {
    let s = setup("newbuild0001", "old1", "newbuild0001").await;
    old_release(&s.dir, "old1", 1000);
    common::symlink_dir(Path::new("releases/old1"), &s.dir.join("current"));
    *s.fake.stale.lock().unwrap() = (make_tarball(s._work.path(), "oldbuild0000"), 1);
    let out = update::apply(&s.opts, &|_| {}).await.unwrap();
    assert_eq!(out, Outcome::Updated { build: "newbuild0001".into() });
    assert_eq!(*s.fake.served.lock().unwrap(), 2);
    assert_eq!(std::fs::read_to_string(s.dir.join("current").join(NIER)).unwrap(), "binary newbuild0001");
    assert_eq!(update::read_state(&s.dir).unwrap().state, Phase::Done);
}

#[tokio::test]
async fn uc_update_9_a_tarball_that_stays_stale_fails_after_the_retries_and_installs_nothing() {
    let s = setup("newbuild0001", "old1", "newbuild0001").await;
    old_release(&s.dir, "old1", 1000);
    common::symlink_dir(Path::new("releases/old1"), &s.dir.join("current"));
    *s.fake.stale.lock().unwrap() = (make_tarball(s._work.path(), "oldbuild0000"), u32::MAX);
    let err = update::apply(&s.opts, &|_| {}).await.unwrap_err();
    assert!(err.to_string().starts_with("verify: sha256 mismatch: expected "), "{err}");
    assert_eq!(*s.fake.served.lock().unwrap(), 1 + update::STALE_RETRIES);
    assert_eq!(link(&s.dir).unwrap(), Path::new("releases/old1"));
    assert_eq!(releases(&s.dir), ["old1"]);
    assert!(!s.calls.exists());
    assert!(!s.dir.join(format!("{ARCHIVE}.part")).exists());
    let st = update::read_state(&s.dir).unwrap();
    assert_eq!((st.state, st.step.as_str()), (Phase::Failed, "verify"));
}

fn migrating(build: &str, step: &str, done: u64) -> serde_json::Value {
    serde_json::json!({"ok": false, "phase": "migrating", "step": step, "done": done, "total": 100, "pending": [43], "pid": 7, "build": build})
}

#[tokio::test]
async fn uc_update_10_migrating_longer_than_the_wait_then_ready_updates() {
    let s = setup("newbuild0001", "old1", "newbuild0001").await;
    old_release(&s.dir, "old1", 1000);
    common::symlink_dir(Path::new("releases/old1"), &s.dir.join("current"));
    *s.fake.health.lock().unwrap() = migrating("newbuild0001", "backup", 0);
    let health = s.fake.health.clone();
    let progress = tokio::spawn(async move {
        for i in 1..30 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            *health.lock().unwrap() = migrating("newbuild0001", "backup", i);
        }
        *health.lock().unwrap() = serde_json::json!({"ok": true, "phase": "ready", "pid": 7, "build": "newbuild0001"});
    });
    let started = std::time::Instant::now();
    let logs = Mutex::new(Vec::new());
    let out = update::apply(&s.opts, &|l| logs.lock().unwrap().push(l.to_string())).await.unwrap();
    progress.await.unwrap();
    assert_eq!(out, Outcome::Updated { build: "newbuild0001".into() });
    assert!(started.elapsed() > s.opts.health_wait * 3 / 2, "waited only {:?}", started.elapsed());
    assert_eq!(update::read_state(&s.dir).unwrap().state, Phase::Done);
    assert_eq!(systemctl_args(&s.calls), ["--user daemon-reload", "--user restart nier"]);
    assert!(logs.lock().unwrap().iter().any(|l| l.starts_with("database: backup ")), "{:?}", logs.lock().unwrap());
}

#[tokio::test]
async fn uc_update_11_a_stalled_migration_fails_without_rollback() {
    let s = setup("newbuild0001", "old1", "newbuild0001").await;
    old_release(&s.dir, "old1", 1000);
    common::symlink_dir(Path::new("releases/old1"), &s.dir.join("current"));
    *s.fake.health.lock().unwrap() = migrating("newbuild0001", "migrate", 0);
    let err = update::apply(&s.opts, &|_| {}).await.unwrap_err();
    assert!(err.to_string().contains("no progress"), "{err}");
    assert_eq!(link(&s.dir).unwrap(), Path::new("releases/newbuild0001"));
    assert_eq!(systemctl_args(&s.calls), ["--user daemon-reload", "--user restart nier"]);
    let st = update::read_state(&s.dir).unwrap();
    assert_eq!((st.state, st.step.as_str()), (Phase::Failed, "kept"));
}

#[tokio::test]
async fn uc_update_12_rollback_is_refused_when_the_database_moved_on() {
    let s = setup("newbuild0001", "old1", "newbuild0001").await;
    old_release(&s.dir, "old1", 1000);
    common::symlink_dir(Path::new("releases/old1"), &s.dir.join("current"));
    *s.fake.health.lock().unwrap() = ready_release();
    apply_an_unknown_migration(&s.opts.db_path).await;
    let err = update::apply(&s.opts, &|_| {}).await.unwrap_err();
    assert!(err.to_string().contains("99999"), "{err}");
    assert_eq!(link(&s.dir).unwrap(), Path::new("releases/newbuild0001"));
    let calls = systemctl_args(&s.calls);
    assert_eq!(calls[calls.len() - 3..], ["--user stop nier", "--user daemon-reload", "--user start nier"]);
    let st = update::read_state(&s.dir).unwrap();
    assert_eq!((st.state, st.step.as_str()), (Phase::Failed, "kept"));
}

fn ready_release() -> serde_json::Value {
    serde_json::json!({"ok": false, "phase": "ready", "pid": 7, "build": "newbuild0001"})
}

async fn apply_an_unknown_migration(db: &Path) {
    let pool = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect_with(sqlx::sqlite::SqliteConnectOptions::new().filename(db)).await.unwrap();
    sqlx::query("INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time) VALUES (99999, 'future', 1, x'00', 0)").execute(&pool).await.unwrap();
    pool.close().await;
}

async fn crash_during(step: &'static str, migration_applied: bool) -> (Setup, String) {
    let s = setup("newbuild0001", "old1", "newbuild0001").await;
    old_release(&s.dir, "old1", 1000);
    old_client(&s.dir);
    common::symlink_dir(Path::new("releases/old1"), &s.dir.join("current"));
    *s.fake.health.lock().unwrap() = migrating("newbuild0001", step, 0);
    if migration_applied {
        apply_an_unknown_migration(&s.opts.db_path).await;
    }
    let mut again = migrating("newbuild0001", "open", 0);
    again["pid"] = serde_json::json!(8);
    *s.fake.crash.lock().unwrap() = Some(Crash { calls: s.calls.clone(), again, seen: false });
    let err = update::apply(&s.opts, &|_| {}).await.unwrap_err().to_string();
    assert!(err.contains("the service restarted"), "{err}");
    (s, err)
}

fn assert_rolled_back(s: &Setup, step: &str) {
    assert_eq!(link(&s.dir).unwrap(), Path::new("releases/old1"));
    assert_eq!(systemctl_args(&s.calls), ["--user daemon-reload", "--user restart nier", "--user stop nier", "--user daemon-reload", "--user start nier"]);
    let st = update::read_state(&s.dir).unwrap();
    assert_eq!((st.state, st.step.as_str()), (Phase::RolledBack, step));
}

fn assert_kept(s: &Setup) {
    assert_eq!(link(&s.dir).unwrap(), Path::new("releases/newbuild0001"));
    let calls = systemctl_args(&s.calls);
    assert_eq!(calls[calls.len() - 3..], ["--user stop nier", "--user daemon-reload", "--user start nier"]);
    let st = update::read_state(&s.dir).unwrap();
    assert_eq!((st.state, st.step.as_str()), (Phase::Failed, "kept"));
    assert_client(&s.dir, "client newbuild0001");
}

#[tokio::test]
async fn uc_update_3_a_crash_during_startup_with_nothing_pending_rolls_back() {
    let (s, _) = crash_during("startup", false).await;
    assert_rolled_back(&s, "health");
    assert_client(&s.dir, "client old1");
}

#[tokio::test]
async fn uc_update_3_a_crash_during_migrate_before_the_migration_is_applied_rolls_back() {
    let (s, _) = crash_during("migrate", false).await;
    assert_rolled_back(&s, "health");
    assert_client(&s.dir, "client old1");
}

#[tokio::test]
async fn uc_update_12_a_crash_after_an_unknown_migration_keeps_the_new_build() {
    let (s, err) = crash_during("startup", true).await;
    assert!(err.contains("99999"), "{err}");
    assert_kept(&s);
}

async fn failing_restart(migration_applied: bool) -> (Setup, String) {
    let s = setup("newbuild0001", "old1", "newbuild0001").await;
    old_release(&s.dir, "old1", 1000);
    common::symlink_dir(Path::new("releases/old1"), &s.dir.join("current"));
    *s.fake.health.lock().unwrap() = ready_release();
    common::fake_program(s.calls.parent().unwrap(), "systemctl", &format!("echo \"{NOW} $@\" >> {}\n[ \"$2\" != restart ]", common::sh_path(&s.calls)));
    if migration_applied {
        apply_an_unknown_migration(&s.opts.db_path).await;
    }
    let err = update::apply(&s.opts, &|_| {}).await.unwrap_err().to_string();
    assert!(err.starts_with("restart: systemctl restart nier failed"), "{err}");
    (s, err)
}

#[tokio::test]
async fn uc_update_12_a_failed_restart_keeps_the_new_build_when_the_database_moved_on() {
    let (s, err) = failing_restart(true).await;
    assert!(err.contains("99999"), "{err}");
    assert_kept(&s);
}

#[tokio::test]
async fn uc_update_3_a_failed_restart_rolls_back_when_the_database_allows_it() {
    let (s, _) = failing_restart(false).await;
    assert_rolled_back(&s, "restart");
}

/// A program that stays up until its input closes, run from `path`.
#[cfg(windows)]
fn running_program(path: &Path) -> std::process::Child {
    std::fs::copy(std::env::var_os("ComSpec").unwrap(), path).unwrap();
    std::process::Command::new(path).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().unwrap()
}

#[cfg(windows)]
fn end(mut child: std::process::Child) {
    assert!(child.try_wait().unwrap().is_none(), "the program that was replaced or kept must still run");
    child.kill().unwrap();
    child.wait().unwrap();
}

#[cfg(windows)]
#[tokio::test]
async fn a_client_and_a_supervisor_that_run_are_replaced_and_the_log_says_what_stays_old() {
    let s = setup("newbuild0001", "old1", "newbuild0001").await;
    old_release(&s.dir, "old1", 1000);
    common::symlink_dir(Path::new("releases/old1"), &s.dir.join("current"));
    let client = running_program(&s.dir.join(CLIENT));
    let supervisor = running_program(&s.dir.join("nierw.exe"));
    let logs = Mutex::new(Vec::new());
    update::apply(&s.opts, &|l| logs.lock().unwrap().push(l.to_string())).await.unwrap();
    end(client);
    end(supervisor);
    assert_eq!(std::fs::read_to_string(s.dir.join(CLIENT)).unwrap(), "client newbuild0001");
    assert_eq!(std::fs::read_to_string(s.dir.join("nierw.exe")).unwrap(), "supervisor newbuild0001");
    assert!(logs.lock().unwrap().iter().any(|l| l.starts_with("nierw.exe replaced")), "{:?}", logs.lock().unwrap());
}

#[cfg(windows)]
#[tokio::test]
async fn a_release_a_program_runs_from_is_not_pruned() {
    let s = setup("newbuild0001", "old4", "newbuild0001").await;
    for (i, n) in ["old1", "old2", "old3", "old4"].iter().enumerate() {
        old_release(&s.dir, n, 1000 + i as u64);
    }
    let oldest = s.dir.join("releases").join("old1");
    let program = running_program(&oldest.join("tool.exe"));
    files::set_dir_mtime(&oldest, std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1000)).unwrap();
    common::symlink_dir(Path::new("releases/old4"), &s.dir.join("current"));
    update::apply(&s.opts, &|_| {}).await.unwrap();
    end(program);
    assert_eq!(releases(&s.dir), ["newbuild0001", "old1", "old3", "old4"]);
    assert!(oldest.join(NIER).is_file() && oldest.join("tool.exe").is_file(), "a release in use is kept whole");
}

#[cfg(windows)]
#[tokio::test]
async fn the_copies_earlier_terminal_hosts_ran_from_go_unless_one_still_runs() {
    let s = setup("newbuild0001", "old1", "newbuild0001").await;
    old_release(&s.dir, "old1", 1000);
    common::symlink_dir(Path::new("releases/old1"), &s.dir.join("current"));
    let host = s.dir.join("host");
    for build in ["older", "old1", "newbuild0001"] {
        std::fs::create_dir_all(host.join(build)).unwrap();
        std::fs::write(host.join(build).join(NIER), build).unwrap();
    }
    let program = running_program(&host.join("old1").join("tool.exe"));
    update::apply(&s.opts, &|_| {}).await.unwrap();
    end(program);
    let mut left: Vec<String> = std::fs::read_dir(&host).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    left.sort();
    assert_eq!(left, ["newbuild0001", "old1"]);
    assert!(host.join("old1").join(NIER).is_file(), "a copy in use is kept whole");
}

#[tokio::test]
async fn a_release_file_that_cannot_be_read_is_a_failed_update_with_its_reason() {
    let mut s = setup("new1", "old1", "new1").await;
    s.opts.url = "http://127.0.0.1:1".into();
    std::fs::write(s.dir.join(update::STATE_FILE), serde_json::json!({"state": "running", "build": "", "step": "queued", "at": time::OffsetDateTime::now_utc().unix_timestamp()}).to_string()).unwrap();
    update::apply(&s.opts, &|_| {}).await.unwrap_err();
    let state = update::read_state(&s.dir).unwrap();
    assert_eq!((state.state, state.step.as_str()), (Phase::Failed, "check"));
    assert!(state.error.as_deref().is_some_and(|e| e.contains("Connect")), "{:?}", state.error);
    assert!(!update::in_progress(&s.dir), "uninstall and a new update are allowed again");
}

#[tokio::test]
async fn two_applies_at_once_update_once_and_refuse_the_other() {
    let s = setup("newbuild0001", "old1", "newbuild0001").await;
    old_release(&s.dir, "old1", 1000);
    common::symlink_dir(Path::new("releases/old1"), &s.dir.join("current"));
    let (first, second) = tokio::join!(update::apply(&s.opts, &|_| {}), update::apply(&s.opts, &|_| {}));
    assert_eq!(first.unwrap(), Outcome::Updated { build: "newbuild0001".into() });
    assert_eq!(second.unwrap_err().to_string(), "an update is already running");
    assert_eq!(*s.fake.served.lock().unwrap(), 1);
    assert_eq!(releases(&s.dir), ["newbuild0001", "old1"]);
    assert_eq!(std::fs::read_to_string(s.dir.join("current").join(NIER)).unwrap(), "binary newbuild0001");
    assert_eq!(restart_times(&s.calls).len(), 1);
    assert_eq!(update::read_state(&s.dir).unwrap().state, Phase::Done);
}

#[tokio::test]
async fn while_another_update_holds_the_lock_the_button_and_apply_change_nothing() {
    let s = setup("newbuild0001", "old1", "newbuild0001").await;
    let state = r#"{"state":"done","build":"old1","step":"done","at":1}"#;
    std::fs::write(s.dir.join(update::STATE_FILE), state).unwrap();
    let lock = std::fs::File::create(s.dir.join("update.lock")).unwrap();
    lock.try_lock().unwrap();
    let mut config = nier::config::Config::for_dir(s.dir.parent().unwrap());
    config.update_url = Some(s.opts.url.clone());
    config.update_dir = s.dir.clone();
    config.systemctl_bin = s.opts.systemctl.clone();
    let button = update::start(&config).await.unwrap_err();
    assert!(button.to_string().contains("already running"), "{button}");
    let typed = update::apply(&s.opts, &|_| {}).await.unwrap_err();
    assert_eq!(typed.to_string(), "an update is already running");
    assert_eq!(std::fs::read_to_string(s.dir.join(update::STATE_FILE)).unwrap(), state);
    assert!(releases(&s.dir).is_empty());
    assert!(!s.calls.exists());
    // Not drop alone: a child started by another test still shares the lock until it runs its program.
    lock.unlock().unwrap();
    update::start(&config).await.unwrap();
}
