#![cfg(target_os = "linux")]
mod common;
use common::capture::{launch, none_left};
use nier::cli::mcp;
use nier::cli::uclient::{InternalCaller, SocketCaller};
use nier::services::capture::container;
use nier::services::workers::token_hash;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

struct Rig {
    env: common::Env,
    thread: i64,
    caller: SocketCaller,
}

/// Nier's socket with one worker, captures on or off, and the given `docker`.
async fn rig(on: bool, docker: &str) -> Rig {
    let docker = docker.to_string();
    let env = common::env_with(move |c| {
        c.capture = on;
        c.docker_bin = docker;
    })
    .await;
    let thread = env.new_thread("alpha").await;
    sqlx::query("INSERT INTO workers (id, thread_id, engine, tmux_name, token_hash, state, started, last_activity) VALUES (1, ?, 'fake', 'nier-1', ?, 'warm', 1, 1)")
        .bind(thread)
        .bind(token_hash("tok-alpha"))
        .execute(&env.state.pool)
        .await
        .unwrap();
    let socket = env.state.config.socket_path.clone();
    let (state, path) = (env.state.clone(), socket.clone());
    tokio::spawn(async move { nier::internal::serve_at(state, &path).await.unwrap() });
    common::wait_for("the socket", async || socket.exists()).await;
    Rig { caller: SocketCaller { socket, token: "tok-alpha".into() }, env, thread }
}

async fn ask(caller: &dyn InternalCaller, method: &str, params: Value) -> Value {
    mcp::handle(&json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}), caller).await.unwrap()["result"].take()
}

async fn capture(rig: &Rig, arguments: Value) -> Value {
    ask(&rig.caller, "tools/call", json!({"name": "capture", "arguments": arguments})).await
}

async fn listed(caller: &dyn InternalCaller) -> Vec<String> {
    ask(caller, "tools/list", json!({})).await["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect()
}

fn text(result: &Value) -> &str {
    result["content"][0]["text"].as_str().unwrap()
}

async fn folder(rig: &Rig) -> std::path::PathBuf {
    rig.env.topic_folder("alpha").await
}

#[tokio::test]
async fn the_tool_is_listed_only_when_captures_are_on() {
    let off = rig(false, "false").await;
    assert!(!listed(&off.caller).await.contains(&"capture".to_string()));
    let refused = capture(&off, json!({"page": "http://localhost:1", "name": "a"})).await;
    assert_eq!((refused["isError"].as_bool(), text(&refused)), (Some(true), "Captures are off."));
    let on = rig(true, "/nonexistent/docker").await;
    assert!(listed(&on.caller).await.contains(&"capture".to_string()));
    let refused = capture(&on, json!({"page": "http://localhost:1", "name": "a"})).await;
    assert_eq!(text(&refused), "Needs Docker, which is not installed.");
    let stranger = SocketCaller { socket: on.caller.socket.clone(), token: "nope".into() };
    assert_eq!(stranger.call("POST", "/internal/capture", Some(json!({}))).await.unwrap().0, 401);
    assert!(!listed(&stranger).await.iter().any(|t| t == "capture" || t.starts_with("agent_")));
}

/// A `docker` whose containers never answer, each logged when it starts.
async fn mute_docker() -> (tempfile::TempDir, Rig, String) {
    let dir = tempfile::tempdir().unwrap();
    let script = format!("case \"$1\" in\ninfo) echo '29.9.3|/|[]' ;;\nrun) echo run >> {}/runs; exec sleep 60 ;;\nesac", dir.path().display());
    let program = common::fake_program(dir.path(), "docker", &script);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let page = format!("http://{}/", listener.local_addr().unwrap());
    std::mem::forget(listener);
    let rig = rig(true, &program.display().to_string()).await;
    (dir, rig, page)
}

#[tokio::test]
async fn two_captures_run_at_once_and_the_third_waits() {
    let (dir, rig, page) = mute_docker().await;
    let rig = Arc::new(rig);
    let runs = || std::fs::read_to_string(dir.path().join("runs")).unwrap_or_default().lines().count();
    let call = || {
        let (rig, page) = (rig.clone(), page.clone());
        tokio::spawn(async move {
            let areas = nier::services::topic_files::areas_of(&rig.env.state, rig.thread_topic().await).await.unwrap();
            let request = nier::services::capture::request::parse(&json!({"page": page, "name": "a"}), &areas).unwrap();
            nier::services::capture::take(&rig.env.state, &areas, request).await.map(drop)
        })
    };
    let (first, second) = (call(), call());
    common::wait_for("two containers", async || runs() == 2).await;
    let third = call();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(runs(), 2);
    first.abort();
    common::wait_for("the third container", async || runs() == 3).await;
    second.abort();
    third.abort();
}

impl Rig {
    async fn thread_topic(&self) -> i64 {
        nier::db::topics::get_thread(&self.env.state.pool, self.thread).await.unwrap().unwrap().topic_id
    }
}

#[tokio::test]
async fn a_change_is_pictured_before_and_after_and_names_never_repeat() {
    if launch("tool").is_none() {
        return;
    }
    let rig = rig(true, "docker").await;
    let site = rig.env.state.config.scratch_dir.join(rig.thread_topic().await.to_string()).join("work/site");
    std::fs::create_dir_all(&site).unwrap();
    std::fs::write(site.join("my page.html"), "<meta charset=utf-8><button>Old</button>").unwrap();
    let ask = |when: &str| json!({"page": "work/site/my page.html", "name": "save-button", "when": when});
    let alone = capture(&rig, ask("after")).await;
    assert!(alone["isError"] == false && !text(&alone).contains("Before:"), "{alone}");
    let before = capture(&rig, ask("before")).await;
    std::fs::write(site.join("my page.html"), "<meta charset=utf-8><button>New</button>").unwrap();
    let (first, second) = (capture(&rig, ask("after")).await, capture(&rig, ask("after")).await);
    let path = |result: &Value| text(result).lines().nth(1).unwrap().to_string();
    for result in [&before, &first, &second] {
        assert_eq!(result["content"][1]["mimeType"], "image/jpeg");
        assert!(text(result).starts_with("1 picture saved:\nout/captures/save-button-") && text(result).contains("Final address: /my%20page.html.") && text(result).contains("Taken in Chromium "), "{}", text(result));
        assert!(std::fs::read(folder(&rig).await.join(path(result))).unwrap().starts_with(b"\x89PNG"));
    }
    assert!(text(&first).contains(&format!("Before: {}", path(&before))), "{}", text(&first));
    assert_ne!(path(&first), path(&second));
    let broke = capture(&rig, json!({"page": "work/site/my page.html", "name": "gone", "steps": [{"click": "#save"}]})).await;
    assert!(text(&broke).starts_with("Step 1: nothing matches `#save` after 5 s.\n") && broke["content"][1]["type"] == "image", "{}", text(&broke));
    assert!(!std::fs::read_dir(folder(&rig).await.join("out/captures")).unwrap().any(|f| f.unwrap().file_name().to_string_lossy().starts_with("gone")));
    none_left(&container::instance(&rig.env.state.config.db_path)).await;
}

/// A `docker` whose container is a browser of a few lines: it asks its proxy for an outside address, then answers the control protocol.
async fn small_browser(ends_at: Option<&str>, errors: usize) -> (tempfile::TempDir, Rig, Value) {
    let dir = tempfile::tempdir().unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let page = format!("http://{}/", listener.local_addr().unwrap());
    std::mem::forget(listener);
    let browser = r#"port=$(printf '%s' "$*" | sed -n 's/.*--proxy-server=http:\/\/127\.0\.0\.1:\([0-9]*\).*/\1/p')
if [ -n "$port" ]; then
  exec 3<>/dev/tcp/127.0.0.1/$port
  printf 'CONNECT outside.example:443 HTTP/1.1\r\n\r\n' >&3
  cat <&3 >/dev/null
  exec 3>&-
fi
while IFS= read -r -d '' message; do
  [[ $message =~ \"id\":([0-9]+) ]] && id=${BASH_REMATCH[1]}
  result='{}'
  case $message in
    *'"Browser.getVersion"'*) result='{"product":"Chrome/1.0"}' ;;
    *'"Target.attachToTarget"'*) result='{"sessionId":"s"}' ;;
    *'"Page.navigate"'*)
      printf '{"method":"Page.loadEventFired","sessionId":"s","params":{}}\0'
      for ((n = 0; n < ERRORS; n++)); do printf '{"method":"Runtime.exceptionThrown","sessionId":"s","params":{"exceptionDetails":{"text":"boom %d"}}}\0' "$n"; done ;;
    *location.href*) result='{"result":{"value":"ENDS_AT"}}' ;;
    *'"Runtime.evaluate"'*) result='{"result":{"value":true}}' ;;
    *'"Page.captureScreenshot"'*) result='{"data":"iVBORw0KGgo="}' ;;
  esac
  printf '{"id":%s,"result":%s}\0' "$id" "$result"
done
"#;
    std::fs::write(dir.path().join("browser.sh"), browser.replace("ERRORS", &errors.to_string()).replace("ENDS_AT", ends_at.unwrap_or(&page))).unwrap();
    let script = format!("case \"$1\" in\ninfo) echo '29.9.3|/|[]' ;;\nrun) exec bash {}/browser.sh \"$@\" ;;\nesac", dir.path().display());
    let program = common::fake_program(dir.path(), "docker", &script);
    let rig = rig(true, &program.display().to_string()).await;
    let result = capture(&rig, json!({"page": page, "name": "out"})).await;
    (dir, rig, result)
}

#[tokio::test]
async fn what_the_page_asked_outside_this_computer_is_named_in_the_result() {
    let (_dir, _rig, result) = small_browser(None, 0).await;
    assert_eq!(result["isError"], false, "{result}");
    assert!(text(&result).contains("1 address outside this computer refused: outside.example:443."), "{}", text(&result));
}

#[tokio::test]
async fn a_page_that_ends_outside_this_computer_gives_no_picture() {
    let (_dir, rig, result) = small_browser(Some("http://203.0.113.5/"), 0).await;
    assert_eq!(result["isError"], true, "{result}");
    assert!(text(&result).starts_with("The page left this computer") && text(&result).contains("http://203.0.113.5/") && text(&result).contains("outside.example:443"), "{}", text(&result));
    let saved = std::fs::read_dir(folder(&rig).await.join("out/captures")).map(|d| d.count()).unwrap_or(0);
    assert_eq!(saved, 0);
}

#[tokio::test]
async fn a_page_that_says_too_much_has_its_lists_cut_and_it_is_said() {
    let (_dir, _rig, result) = small_browser(None, 200).await;
    assert!(text(&result).contains("50 errors reported by the page") && text(&result).contains("The page said more than Nier keeps"), "{}", text(&result));
}
