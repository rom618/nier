mod common;

use common::repo::{Repo, Served, git, rule, rules, start_message, started, switch};
use nier::db::{rules_repo as kept_q, workers as workers_q};
use nier::services::warming::CACHE_TTL_MS;
use nier::services::{rule_texts, rules_source};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn tone() -> Repo {
    Repo::new(json!([{"id": "tone", "title": "Short answers", "file": "rules/tone.md"}])).file("rules/tone.md", "Three lines at most.\n")
}

async fn env_of(repo: &Repo) -> common::Env {
    let folder = repo.path().to_string_lossy().into_owned();
    common::env_with(|c| c.rules_repo = Some(folder)).await
}

async fn plug(env: &common::Env, address: &str) -> (u16, Value) {
    let (status, view) = env.call("POST", "/api/rules/repo", Some(json!({"address": address}))).await;
    (status.as_u16(), view)
}

async fn view(env: &common::Env) -> Value {
    let (status, view) = env.call("GET", "/api/rules", None).await;
    assert_eq!(status, 200, "{view}");
    view
}

fn store(env: &common::Env) -> PathBuf {
    env.state.config.db_path.parent().unwrap().join("rules-repo/git")
}

fn weight(folder: &Path) -> u64 {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    entries.map(|e| if e.path().is_dir() { weight(&e.path()) } else { e.metadata().map_or(0, |m| m.len()) }).sum()
}

/// Bytes that do not compress.
fn noise(bytes: usize) -> Vec<u8> {
    let mut x = 0x2545_f491_4f6c_dd1d_u64;
    (0..bytes / 8).flat_map(|_| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x.to_le_bytes()
    })
    .collect()
}

fn with_noise(repo: Repo, bytes: usize) -> Served {
    std::fs::write(repo.path().join("unlisted.bin"), noise(bytes)).unwrap();
    repo.served()
}

/// Answers every connection with `said`, or with nothing at all when it is empty.
fn http(said: &'static str) -> (u16, tokio::sync::mpsc::UnboundedReceiver<()>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for mut stream in listener.incoming().flatten() {
            let _ = tx.send(());
            if said.is_empty() {
                held.push(stream);
                continue;
            }
            let _ = stream.read(&mut [0u8; 4096]);
            let _ = stream.write_all(said.as_bytes());
        }
    });
    (port, rx)
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_git_that_does_not_answer_leaves_no_helper_behind() {
    let env = common::env().await;
    let (port, mut arrived) = http("");
    let name = format!("stuck-{}-{port}", std::process::id());
    let address = format!("http://127.0.0.1:{port}/{name}.git");
    let control = async {
        arrived.recv().await.unwrap();
        tokio::time::pause();
        tokio::time::advance(std::time::Duration::from_secs(61)).await;
        tokio::time::resume();
    };
    let ((status, body), ()) = tokio::join!(plug(&env, &address), control);
    assert_eq!(status, 400, "{body}");
    for _ in 0..50 {
        if running(&name) == 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(running(&name), 0, "git or its helper is still running");
}

/// Processes whose command line holds `needle`.
#[cfg(target_os = "linux")]
fn running(needle: &str) -> usize {
    std::fs::read_dir("/proc").unwrap().flatten().filter(|p| std::fs::read(p.path().join("cmdline")).is_ok_and(|c| String::from_utf8_lossy(&c).contains(needle))).count()
}

/// Runs one test again in a process of its own, to read `address` there as Nier would.
#[cfg(unix)]
fn other_nier(test: &str, address: &str, home: &Path) -> std::process::Command {
    let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
    cmd.args(["--exact", test]).env("NIER_TEST_ADDRESS", address).env("NIER_TEST_HOME", home).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    cmd
}

#[cfg(unix)]
async fn read_if_asked() -> bool {
    let Ok(address) = std::env::var("NIER_TEST_ADDRESS") else { return false };
    let home = PathBuf::from(std::env::var("NIER_TEST_HOME").unwrap());
    let _ = nier::services::rules_repo::read_address(&address, &home).await;
    true
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_git_read_ends_by_itself_after_nier_is_killed() {
    if read_if_asked().await {
        return;
    }
    let (port, mut arrived) = http("");
    let name = format!("orphan-{}-{port}", std::process::id());
    let home = tempfile::tempdir().unwrap();
    let store = home.path().to_string_lossy().into_owned();
    let mut nier = other_nier("a_git_read_ends_by_itself_after_nier_is_killed", &format!("http://127.0.0.1:{port}/{name}.git"), home.path()).spawn().unwrap();
    arrived.recv().await.unwrap();
    nier.kill().unwrap();
    nier.wait().unwrap();
    assert!(running(&name) > 0, "git went with Nier: nothing to prove");
    let left = || running(&name) + running(&store);
    for _ in 0..900 {
        if left() == 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(left(), 0, "git still runs a minute and a half after Nier was killed");
}

#[cfg(unix)]
#[tokio::test]
async fn the_persons_ssh_command_is_kept_and_given_its_limits() {
    if read_if_asked().await {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let (script, said) = (dir.path().join("ssh.sh"), dir.path().join("said"));
    std::fs::write(&script, format!("echo \"$@\" >> '{}'\nexit 1\n", said.display())).unwrap();
    let mut nier = other_nier("the_persons_ssh_command_is_kept_and_given_its_limits", "ssh://git@127.0.0.1/rules.git", dir.path());
    assert!(nier.env("GIT_SSH_COMMAND", format!("sh '{}' -F none", script.display())).status().unwrap().success());
    let args = std::fs::read_to_string(said).unwrap();
    for wanted in ["-F none", "BatchMode=yes", "ConnectTimeout=60", "ServerAliveInterval=15", "ServerAliveCountMax=4"] {
        assert!(args.contains(wanted), "{wanted} is not in: {args}");
    }
}

#[tokio::test]
async fn what_a_killed_read_left_is_removed_at_start() {
    let env = common::env().await;
    let left = [store(&env), store(&env).with_file_name("next")];
    left.iter().for_each(|folder| std::fs::create_dir_all(folder.join("objects")).unwrap());
    let follow = rules_source::spawn_follow(env.state.clone());
    for _ in 0..600 {
        if !left.iter().any(|folder| folder.exists()) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    follow.abort();
    assert!(!left.iter().any(|folder| folder.exists()));
}

#[tokio::test]
async fn neither_the_screen_nor_a_conversation_waits_for_a_git_read() {
    let (port, mut arrived) = http("");
    let env = common::env_with(|c| c.rules_repo = Some(format!("http://127.0.0.1:{port}/rules.git"))).await;
    let both = async {
        let now = view(&env).await;
        started(&env, "beds").await;
        now
    };
    let now = tokio::time::timeout(std::time::Duration::from_secs(20), both).await.expect("a git read was waited for");
    assert_eq!((now["repo"]["read_at"].clone(), now["repo"]["error"].clone()), (Value::Null, Value::Null), "{}", now["repo"]);
    assert!(arrived.try_recv().is_err(), "the address was asked");
}

/// Stands before a git server and stops after `bytes` of what it sends, the connection left open.
#[cfg(unix)]
fn stops_after(server: u16, bytes: usize) -> u16 {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut from = std::net::TcpStream::connect(("127.0.0.1", server)).unwrap();
            let (mut up, mut to) = (stream.try_clone().unwrap(), from.try_clone().unwrap());
            std::thread::spawn(move || std::io::copy(&mut up, &mut to));
            std::thread::spawn(move || {
                let (mut left, mut buffer) = (bytes, [0u8; 8192]);
                while left > 0 {
                    let Ok(read @ 1..) = from.read(&mut buffer) else { break };
                    let part = read.min(left);
                    if stream.write_all(&buffer[..part]).is_err() {
                        break;
                    }
                    left -= part;
                }
                if left == 0 {
                    std::thread::park();
                }
                let _ = stream.shutdown(std::net::Shutdown::Write);
            });
        }
    });
    port
}

#[cfg(unix)]
#[tokio::test]
async fn a_download_that_does_not_end_is_said_to_have_taken_too_long() {
    let served = with_noise(tone(), 2 << 20);
    let server = Gate::new(&served);
    let address = format!("http://127.0.0.1:{}/rules.git", stops_after(server.port, 1 << 20));
    let env = common::env().await;
    let objects = store(&env).join("objects");
    let plugging = plug(&env, &address);
    tokio::pin!(plugging);
    let arrived = async {
        while weight(&objects) == 0 {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    };
    tokio::select! {
        out = &mut plugging => panic!("ended before anything arrived: {out:?}"),
        () = arrived => {}
    }
    tokio::time::pause();
    tokio::time::advance(std::time::Duration::from_secs(61)).await;
    tokio::time::resume();
    let (status, body) = plugging.await;
    assert!(status == 400 && body["error"].as_str().is_some_and(|e| e.contains("took too long")), "{status} {body}");
}

#[tokio::test]
async fn a_rule_naming_an_unknown_engine_is_refused() {
    let repo = Repo::new(json!([{"id": "tone", "title": "Short answers", "text": "Three lines.", "engines": ["codx"]}]));
    let env = common::env().await;
    let (status, body) = plug(&env, repo.path().to_str().unwrap()).await;
    assert!(status == 400 && body["error"].as_str().is_some_and(|e| e.contains("codx")), "{status} {body}");
}

#[tokio::test]
async fn a_git_working_copy_that_loses_its_nier_json_says_so() {
    let served = tone().served();
    let env = common::env().await;
    assert_eq!(plug(&env, served.work.path().to_str().unwrap()).await.0, 200);
    std::fs::remove_file(served.work.path().join("nier.json")).unwrap();
    let now = view(&env).await;
    assert!(now["repo"]["error"].as_str().is_some_and(|e| e.contains("no nier.json")), "{}", now["repo"]);
    assert!(started(&env, "beds").await.contains("Three lines at most."));
}

#[tokio::test]
async fn a_folder_read_half_written_keeps_the_last_text_and_says_why() {
    let repo = tone();
    let env = common::env().await;
    assert_eq!(plug(&env, repo.path().to_str().unwrap()).await.0, 200);
    let manifest = repo.path().join("nier.json");
    let whole = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(&manifest, &whole[..whole.len() / 2]).unwrap();
    let now = view(&env).await;
    assert!(now["repo"]["error"].as_str().is_some_and(|e| e.contains("nier.json")), "{}", now["repo"]);
    assert!(started(&env, "beds").await.contains("Three lines at most."));
    std::fs::write(&manifest, whole).unwrap();
    assert_eq!(view(&env).await["repo"]["error"], Value::Null);
}

#[tokio::test]
async fn a_conversation_keeps_the_pages_it_was_given_until_it_ends() {
    let served = Repo::new(json!([{"id": "guides", "title": "Guidelines", "folder": "guidelines", "mode": "on-demand"}]))
        .file("guidelines/soil.md", "# Soil\nTurn it in spring.\n")
        .served();
    let env = common::env().await;
    assert_eq!(plug(&env, &served.address()).await.0, 200);
    let page = |sent: &str| {
        let line = sent.lines().find(|l| l.contains("soil.md)")).unwrap_or_else(|| panic!("no page in: {sent}"));
        PathBuf::from(line.rsplit_once('(').unwrap().1.trim_end_matches(')'))
    };
    let first = page(&started(&env, "beds").await);
    std::fs::write(served.work.path().join("guidelines/soil.md"), "# Soil\nTurn it in autumn.\n").unwrap();
    served.push();
    rules_source::refresh(&env.state).await.unwrap();
    let second = page(&started(&env, "shed").await);
    let holds = |page: &Path, word: &str| std::fs::read_to_string(page).is_ok_and(|text| text.contains(word));
    assert!(holds(&first, "spring") && holds(&second, "autumn"), "{first:?} {second:?}");
    ended_long_ago(&env).await;
    rules_source::refresh(&env.state).await.unwrap();
    assert!(!first.exists() && second.exists(), "{first:?} {second:?}");
}

/// Makes every worker one that ended too long ago for its session to be resumed by a message.
async fn ended_long_ago(env: &common::Env) {
    for worker in workers_q::all_live(&env.state.pool).await.unwrap() {
        last_active_long_ago(env, worker.id).await;
        workers_q::set_state(&env.state.pool, worker.id, "dead").await.unwrap();
    }
}

async fn last_active_long_ago(env: &common::Env, worker: i64) {
    workers_q::touch(&env.state.pool, worker, nier::db::now_ms() - 2 * CACHE_TTL_MS).await.unwrap();
}

/// A repository with one page read on demand, and a conversation given it: its thread, worker and page.
async fn given_a_page(env: &common::Env) -> (Served, i64, i64, PathBuf) {
    let served = Repo::new(json!([{"id": "guides", "title": "Guidelines", "folder": "guidelines", "mode": "on-demand"}]))
        .file("guidelines/soil.md", "# Soil\nTurn it in spring.\n")
        .served();
    assert_eq!(plug(env, &served.address()).await.0, 200);
    let thread = env.new_thread("beds").await;
    let page = page_in(&start_message(env, thread).await);
    let worker = workers_q::live_for_thread(&env.state.pool, thread).await.unwrap().unwrap().id;
    (served, thread, worker, page)
}

fn page_in(sent: &str) -> PathBuf {
    let line = sent.lines().find(|l| l.contains("soil.md)")).unwrap_or_else(|| panic!("no page in: {sent}"));
    PathBuf::from(line.rsplit_once('(').unwrap().1.trim_end_matches(')'))
}

async fn read_a_new_page(env: &common::Env, served: &Served) {
    std::fs::write(served.work.path().join("guidelines/soil.md"), "# Soil\nTurn it in autumn.\n").unwrap();
    served.push();
    rules_source::refresh(&env.state).await.unwrap();
}

#[tokio::test]
async fn a_sleeping_conversation_keeps_its_pages_while_a_message_would_resume_it() {
    let env = common::env().await;
    let (served, _, worker, page) = given_a_page(&env).await;
    workers_q::set_state(&env.state.pool, worker, "dead").await.unwrap();
    read_a_new_page(&env, &served).await;
    assert!(page.exists(), "removed although its session is still warm");
    last_active_long_ago(&env, worker).await;
    rules_source::refresh(&env.state).await.unwrap();
    assert!(!page.exists());
}

#[tokio::test]
async fn a_swapped_conversation_keeps_its_pages_while_its_context_can_be_resumed() {
    let env = common::env_with(|c| c.idle_swap_secs = 0).await;
    let (served, thread, worker, page) = given_a_page(&env).await;
    assert_eq!(nier::services::workers::sweep_once(&env.state, nier::db::now_ms() + 1000).await.swapped, 1);
    last_active_long_ago(&env, worker).await;
    read_a_new_page(&env, &served).await;
    assert!(page.exists(), "removed although Resume full context still offers its session");
    env.call("POST", &format!("/api/threads/{thread}/command"), Some(json!({"name": "clear"}))).await;
    ended_long_ago(&env).await;
    rules_source::refresh(&env.state).await.unwrap();
    assert!(!page.exists());
}

#[tokio::test]
async fn a_worker_found_gone_at_start_counts_as_just_ended() {
    let env = common::env().await;
    let (served, _, worker, page) = given_a_page(&env).await;
    last_active_long_ago(&env, worker).await;
    let name = workers_q::get(&env.state.pool, worker).await.unwrap().unwrap().tmux_name;
    env.state.engine.stop(&nier::engine::WorkerHandle { name }).await.unwrap();
    nier::services::workers::rebuild(&env.state).await.unwrap();
    read_a_new_page(&env, &served).await;
    assert!(page.exists(), "Nier cannot know when it ended while it was away");
}

#[tokio::test]
async fn a_kept_text_changed_on_disk_is_replaced_at_the_next_read() {
    let served = tone().served();
    let env = common::env().await;
    assert_eq!(plug(&env, &served.address()).await.0, 200);
    let text = store(&env).with_file_name("text");
    let version = std::fs::read_dir(&text).unwrap().next().unwrap().unwrap().path();
    let file = version.join("rules/tone.md");
    std::fs::write(&file, "Say anything.\n").unwrap();
    rules_source::refresh(&env.state).await.unwrap();
    let after = view(&env).await;
    assert!(rule(after["rules"].as_array().unwrap(), "repo-tone")["text"].as_str().unwrap().contains("Three lines"), "{after}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "Three lines at most.\n");
    std::fs::remove_file(&file).unwrap();
    rules_source::refresh(&env.state).await.unwrap();
    assert!(file.is_file(), "a lost file comes back");
    assert_eq!(std::fs::read_dir(&text).unwrap().count(), 1);
}

#[tokio::test]
async fn a_git_protocol_address_is_refused_and_says_why() {
    let env = common::env().await;
    let (status, body) = plug(&env, "git://127.0.0.1:1/rules.git").await;
    assert!(status == 400 && body["error"].as_str().is_some_and(|e| e.contains("git://")), "{status} {body}");
}

#[tokio::test]
async fn an_address_stored_with_a_secret_is_neither_used_nor_shown() {
    let (port, mut arrived) = http("");
    let env = common::env().await;
    let address = format!("http:///me:s3cret@127.0.0.1:{port}/rules.git");
    kept_q::put(&env.state.pool, &kept_q::RepoRow { address, content: None, read_at: None, error: None }).await.unwrap();
    assert_eq!(view(&env).await["repo"], Value::Null);
    tokio::time::timeout(std::time::Duration::from_secs(20), rules_source::refresh(&env.state)).await.expect("it was read").unwrap();
    assert!(arrived.try_recv().is_err(), "it was sent to git");
}


#[tokio::test]
async fn a_lock_left_in_the_store_does_not_stop_the_next_read() {
    let served = tone().served();
    let env = common::env().await;
    assert_eq!(plug(&env, &served.address()).await.0, 200);
    std::fs::create_dir_all(store(&env)).unwrap();
    std::fs::write(store(&env).join("shallow.lock"), "").unwrap();
    std::fs::write(served.work.path().join("rules/tone.md"), "Two lines at most.\n").unwrap();
    served.push();
    rules_source::refresh(&env.state).await.unwrap();
    let after = view(&env).await;
    assert_eq!(after["repo"]["error"], Value::Null, "{}", after["repo"]);
    assert!(rule(after["rules"].as_array().unwrap(), "repo-tone")["text"].as_str().unwrap().contains("Two lines"));
}

/// Answers one request over http with git's own `http-backend`.
#[cfg(unix)]
fn serve_git(base: &Path, mut stream: std::net::TcpStream) {
    use std::io::{BufRead, BufReader, Read, Write};
    let mut request = BufReader::new(stream.try_clone().unwrap());
    let mut line = String::new();
    request.read_line(&mut line).unwrap();
    let mut words = line.split_whitespace();
    let (Some(method), Some(target)) = (words.next(), words.next()) else { return };
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let mut backend = std::process::Command::new("git");
    backend.arg("http-backend").env("GIT_PROJECT_ROOT", base).env("GIT_HTTP_EXPORT_ALL", "1");
    backend.env("REQUEST_METHOD", method).env("PATH_INFO", path).env("QUERY_STRING", query);
    let mut length = 0;
    loop {
        let mut header = String::new();
        request.read_line(&mut header).unwrap();
        let Some((name, value)) = header.trim_end().split_once(": ") else { break };
        match name.to_ascii_lowercase().as_str() {
            "content-length" => {
                length = value.parse().unwrap();
                backend.env("CONTENT_LENGTH", value);
            }
            "content-type" => _ = backend.env("CONTENT_TYPE", value),
            "content-encoding" => _ = backend.env("HTTP_CONTENT_ENCODING", value),
            "git-protocol" => _ = backend.env("GIT_PROTOCOL", value),
            _ => {}
        }
    }
    let mut body = vec![0; length];
    request.read_exact(&mut body).unwrap();
    let mut backend = backend.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().unwrap();
    backend.stdin.take().unwrap().write_all(&body).unwrap();
    let said = backend.wait_with_output().unwrap().stdout;
    let cut = said.windows(4).position(|w| w == b"\r\n\r\n").expect("no header from http-backend");
    let headers = String::from_utf8_lossy(&said[..cut]);
    let status = headers.lines().find_map(|l| l.strip_prefix("Status: ")).unwrap_or("200 OK");
    let headers: String = headers.lines().filter(|l| !l.starts_with("Status: ")).map(|l| format!("{l}\r\n")).collect();
    let payload = &said[cut + 4..];
    let _ = write!(stream, "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n", payload.len());
    let _ = stream.write_all(payload);
}

/// A git server that can be made to wait.
#[cfg(unix)]
struct Gate {
    port: u16,
    open: std::sync::Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
    arrived: tokio::sync::mpsc::UnboundedReceiver<()>,
}

#[cfg(unix)]
impl Gate {
    fn new(served: &Served) -> Self {
        let base = served.bare().parent().unwrap().to_path_buf();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, arrived) = tokio::sync::mpsc::unbounded_channel();
        let open = std::sync::Arc::new((std::sync::Mutex::new(true), std::sync::Condvar::new()));
        let gate = open.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let _ = tx.send(());
                let (gate, base) = (gate.clone(), base.clone());
                std::thread::spawn(move || {
                    drop(gate.1.wait_while(gate.0.lock().unwrap(), |open| !*open).unwrap());
                    serve_git(&base, stream);
                });
            }
        });
        Self { port, open, arrived }
    }

    fn address(&self) -> String {
        format!("http://127.0.0.1:{}/rules.git", self.port)
    }

    fn set(&self, open: bool) {
        *self.open.0.lock().unwrap() = open;
        self.open.1.notify_all();
    }
}

/// Plugs a repository, holds its next read, runs `meanwhile`, then lets the read end.
#[cfg(unix)]
async fn during_a_refresh(env: &common::Env, meanwhile: (&str, Option<Value>)) -> Value {
    let served = tone().served();
    let mut gate = Gate::new(&served);
    let (status, body) = plug(env, &gate.address()).await;
    assert_eq!(status, 200, "{body}");
    while gate.arrived.try_recv().is_ok() {}
    gate.set(false);
    let state = env.state.clone();
    let refresh = tokio::spawn(async move { rules_source::refresh(&state).await });
    gate.arrived.recv().await.unwrap();
    let (status, body) = env.call(meanwhile.0, "/api/rules/repo", meanwhile.1).await;
    assert_eq!(status, 200, "{body}");
    gate.set(true);
    refresh.await.unwrap().unwrap();
    view(env).await
}

#[cfg(unix)]
#[tokio::test]
async fn an_unplug_during_a_refresh_stays() {
    let env = common::env().await;
    let after = during_a_refresh(&env, ("DELETE", None)).await;
    assert_eq!(after["repo"], Value::Null, "{}", after["repo"]);
}

#[cfg(unix)]
#[tokio::test]
async fn a_repository_plugged_during_a_refresh_stays() {
    let other = Repo::raw(&json!({"format": 1, "name": "shed-rules", "rules": []}).to_string());
    let env = common::env().await;
    let after = during_a_refresh(&env, ("POST", Some(json!({"address": other.path().to_str().unwrap()})))).await;
    assert_eq!(after["repo"]["name"], "shed-rules", "{}", after["repo"]);
}

/// A repository read from a git address, so what is kept of it is not read again on its own.
async fn kept(change: impl Fn(&str) -> String) -> (common::Env, Served) {
    let served = tone().served();
    let env = common::env().await;
    assert_eq!(plug(&env, &served.address()).await.0, 200);
    let mut row = kept_q::get(&env.state.pool).await.unwrap().unwrap();
    row.content = Some(change(&row.content.unwrap()));
    kept_q::put(&env.state.pool, &row).await.unwrap();
    (env, served)
}

#[tokio::test]
async fn rules_kept_with_a_field_missing_still_load() {
    let (env, _served) = kept(|content| {
        let mut content: Value = serde_json::from_str(content).unwrap();
        for field in ["tick", "why", "main"] {
            content["repo"]["rules"][0].as_object_mut().unwrap().remove(field);
        }
        content.as_object_mut().unwrap().remove("changed");
        content.to_string()
    })
    .await;
    assert_eq!(rule(&rules(&env).await, "repo-tone")["title"], "Short answers");
    assert!(started(&env, "beds").await.contains("## Topic"));
}

#[tokio::test]
async fn rules_kept_that_cannot_be_read_are_said_and_read_again() {
    let (env, _served) = kept(|_| "{\"repo\": 3".to_string()).await;
    let now = view(&env).await;
    assert!(now["repo"]["error"].as_str().is_some_and(|e| e.contains("read again")), "{}", now["repo"]);
    assert!(started(&env, "beds").await.contains("## Topic"));
    rules_source::refresh(&env.state).await.unwrap();
    assert_eq!(rule(&rules(&env).await, "repo-tone")["title"], "Short answers");
    let mut row = kept_q::get(&env.state.pool).await.unwrap().unwrap();
    row.content = Some("not json".into());
    kept_q::put(&env.state.pool, &row).await.unwrap();
    assert_eq!(env.call("DELETE", "/api/rules/repo", None).await.0, 200);
}

#[tokio::test]
async fn a_plugged_folder_that_disappears_is_said() {
    let repo = tone();
    let env = common::env().await;
    assert_eq!(plug(&env, repo.path().to_str().unwrap()).await.0, 200);
    drop(repo);
    let now = view(&env).await;
    assert!(now["repo"]["error"].as_str().is_some_and(|e| e.contains("Nothing found")), "{}", now["repo"]);
    assert_eq!(rule(now["rules"].as_array().unwrap(), "repo-tone")["title"], "Short answers");
}

#[tokio::test]
async fn a_rule_for_one_engine_replaces_only_there_and_says_so() {
    let repo = Repo::new(json!([{"id": "asking", "title": "Questions", "text": "Look first.", "replaces": "nier/questions", "engines": ["codex"]}]));
    let env = env_of(&repo).await;
    let listed = rules(&env).await;
    let habit = rule(&listed, rule_texts::QUESTIONS);
    assert_eq!((habit["on"].as_bool(), habit["replaced_by"].as_str(), habit["engines"].clone()), (Some(true), Some("garden-rules"), json!(["Codex"])), "{habit}");
    assert_eq!(rule(&listed, "repo-asking")["engines"], json!(["Codex"]));
    let shipped = rule_texts::habits().iter().find(|r| r.id == rule_texts::QUESTIONS).unwrap().text;
    assert!(started(&env, "beds").await.contains(shipped));
}

#[tokio::test]
async fn a_rule_for_sub_agents_is_shown_as_replacing() {
    let repo = Repo::new(json!([{"id": "show", "title": "Show", "text": "Show it.", "replaces": "nier/show-first", "for": ["subagents"]}]));
    let env = env_of(&repo).await;
    let listed = rules(&env).await;
    let habit = rule(&listed, rule_texts::SHOW_FIRST);
    assert_eq!((habit["on"].as_bool(), habit["replaced_by"].as_str()), (Some(false), Some("garden-rules")), "{habit}");
}

#[tokio::test]
async fn an_address_holding_a_password_or_a_token_is_refused() {
    let env = common::env().await;
    for address in ["https://me:s3cret@127.0.0.1:1/rules.git", "HTTP://s3cret@127.0.0.1:1/rules.git", "https://me:pa/s3cret@127.0.0.1:1/rules.git", "ssh://me:s3cret@127.0.0.1:1/rules.git", "http:///me:s3cret@127.0.0.1:1/rules.git", "https://127.0.0.1:1/rules.git?private_token=s3cret"] {
        let (status, body) = plug(&env, address).await;
        let said = body["error"].as_str().unwrap();
        assert!(status == 400 && said.contains("git's own sign-in") && !said.contains("s3cret"), "{address}: {said}");
    }
    assert!(kept_q::get(&env.state.pool).await.unwrap().is_none());
    let (_, body) = plug(&env, "ssh://git@127.0.0.1:1/rules.git").await;
    assert!(!body["error"].as_str().unwrap().contains("git's own sign-in"), "{body}");
}

#[tokio::test]
async fn only_the_listed_files_are_downloaded() {
    let served = with_noise(tone(), 2 << 20);
    git(&served.bare(), &["config", "uploadpack.allowFilter", "true"]);
    let env = common::env().await;
    let (status, body) = plug(&env, &served.address()).await;
    assert_eq!(status, 200, "{body}");
    assert!(weight(&store(&env)) < 256 << 10, "{} bytes downloaded", weight(&store(&env)));
    assert!(started(&env, "beds").await.contains("Three lines at most."));
}

#[tokio::test]
async fn a_repository_too_big_to_download_is_refused() {
    let served = with_noise(tone(), 51 << 20);
    let env = common::env().await;
    let (status, body) = plug(&env, &served.address()).await;
    assert!(status == 400 && body["error"].as_str().is_some_and(|e| e.contains("50 MB")), "{status} {body}");
    assert!(weight(&store(&env)) < 256 << 10, "the refused download is left on disk");
}

#[tokio::test]
async fn a_wrong_address_is_said_in_plain_words() {
    let env = common::env().await;
    let said = async |address: String| {
        let (status, body) = plug(&env, &address).await;
        let said = body["error"].as_str().unwrap().to_string();
        assert!(status == 400 && !said.contains("fatal"), "{said}");
        said
    };
    for address in ["/nowhere/garden-rules", "file:///nowhere/garden-rules.git"] {
        let got = said(address.into()).await;
        assert!(got.contains("Nothing found"), "{got}");
    }
    let plain = Repo::raw("{}").file("notes.md", "hello");
    std::fs::remove_file(plain.path().join("nier.json")).unwrap();
    let got = said(plain.served().address()).await;
    assert!(got.contains("Not a rules repository"), "{got}");
    let (port, _arrived) = http("HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"x\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    let got = said(format!("http://127.0.0.1:{port}/rules.git")).await;
    assert!(got.contains("No access"), "{got}");
    let got = said("http://127.0.0.1:1/rules.git".into()).await;
    assert!(got.contains("No answer"), "{got}");
}

#[tokio::test]
async fn on_demand_pages_can_be_read_without_asking() {
    let repo = Repo::new(json!([
        {"id": "guides", "title": "Guidelines", "folder": "guidelines", "mode": "on-demand"},
        {"id": "always", "title": "Always", "folder": "always"},
    ]))
    .file("guidelines/soil.md", "# Soil\nWhen to turn it.\n")
    .file("always/water.md", "# Water\nIn the evening.\n");
    let env = env_of(&repo).await;
    let thread = env.new_thread("beds").await;
    start_message(&env, thread).await;
    let worker = workers_q::live_for_thread(&env.state.pool, thread).await.unwrap().unwrap();
    let allowed = env.engine.spec(&worker.tmux_name).unwrap().allow_rules;
    let folder = std::fs::canonicalize(repo.path()).unwrap().join("guidelines");
    let wanted = format!("Read(/{}/**)", nier::util::winpath::posix(&folder.to_string_lossy()));
    assert_eq!(allowed.iter().filter(|r| r.starts_with("Read(")).collect::<Vec<_>>(), [&wanted]);
}

#[test]
fn the_rules_repository_migration_takes_a_free_number() {
    let names: Vec<String> = std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/migrations")).unwrap().map(|f| f.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert!(names.iter().any(|n| n == "0067_rules_repo.sql") && !names.iter().any(|n| n.starts_with("0060_")), "{names:?}");
}

/// How many times the windows were told to read the rules again.
fn told(rx: &mut tokio::sync::broadcast::Receiver<nier::services::stream::StreamMsg>) -> usize {
    std::iter::from_fn(|| rx.try_recv().ok()).filter(|msg| msg.name() == "rules").count()
}

#[tokio::test]
async fn the_windows_are_told_after_a_read_a_change_and_an_unplug() {
    let served = tone().served();
    let env = common::env().await;
    let mut rx = env.state.bus.subscribe();
    assert_eq!(plug(&env, &served.address()).await.0, 200);
    assert!(told(&mut rx) > 0, "plugged");
    rules_source::refresh(&env.state).await.unwrap();
    assert!(told(&mut rx) > 0, "read again");
    assert_eq!(switch(&env, "repo-tone", false).await, 200);
    assert!(told(&mut rx) > 0, "a box changed");
    assert_eq!(env.call("DELETE", "/api/rules/repo", None).await.0, 200);
    assert!(told(&mut rx) > 0, "unplugged");
    let folder = tone();
    assert_eq!(plug(&env, folder.path().to_str().unwrap()).await.0, 200);
    told(&mut rx);
    view(&env).await;
    view(&env).await;
    assert_eq!(told(&mut rx), 0, "a screen that reads a folder again must not ask itself to read it again");
    std::fs::write(folder.path().join("rules/tone.md"), "Two lines at most.\n").unwrap();
    view(&env).await;
    assert!(told(&mut rx) > 0, "the folder changed");
}
