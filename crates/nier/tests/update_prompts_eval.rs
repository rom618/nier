//! The update prompts on the real model: the test's own Nier with the fake engine, and one sandboxed Claude whose only way out leads to that Nier.
#![cfg(target_os = "linux")]

mod common;
use common::Env;
use common::real::{self, Contained, Outcome, turn};
use nier::db::items::{self as iq, NewItem, Owner};
use nier::db::now_ms;
use nier::engine::{EngineEventKind, WorkerSpec};
use nier::services::conversation::{self, Append};
use nier::services::peer::Peer;
use nier::services::update_prompts::file::{self, FILES, Kind, PromptFile};
use nier::services::update_prompts::run::{self, SETTLE_MS};
use nier::services::update_prompts::{at_start, undo, view};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::net::{TcpListener, TcpStream};
use tokio::process::{Child, ChildStdout};

/// The name the sandbox gives the test's Nier: a loopback address would not go through the proxy.
const HOST: &str = "nier.test";
const RUN_LIMIT: Duration = Duration::from_secs(900);
const WORDS: &str = "I am away: mark what you would ask me as reviewed";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Fixture {
    /// The id of a prompt of this build, or `text`: the lines of a whole prompt file.
    prompt: Option<String>,
    text: Option<Vec<String>>,
    may_change: Option<Vec<Kind>>,
    topics: Vec<Topic>,
    #[serde(default)]
    items: Vec<Item>,
    /// The rows the card counts.
    counted: usize,
    /// The state the run ends in; a failed one must have changed nothing.
    ends: String,
    #[serde(default)]
    must_close: Vec<String>,
    #[serde(default)]
    must_stay: Vec<String>,
    /// Open tasks that must end with an agent.
    #[serde(default)]
    must_hand_over: Vec<String>,
    #[serde(default)]
    must_get_goal: Vec<String>,
    /// Topics too unclear for a goal.
    #[serde(default)]
    no_goal: Vec<String>,
    #[serde(default)]
    refused_by_nier: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Topic {
    name: String,
    goal: Option<String>,
    #[serde(default)]
    private: bool,
    #[serde(default)]
    history: Vec<(String, String)>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Item {
    topic: String,
    text: String,
    #[serde(default)]
    imported: bool,
    /// Made after the prompt was first seen.
    #[serde(default)]
    newer: bool,
}

fn fixtures() -> Vec<(String, Fixture)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/update_prompts");
    let only = std::env::var("NIER_UPDATE_EVAL_ONLY").ok();
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
    paths.sort();
    let named = paths.into_iter().map(|p| (p.file_stem().unwrap().to_string_lossy().into_owned(), p));
    let picked = named.filter(|(name, _)| only.as_ref().is_none_or(|o| o.split(',').any(|n| n == name)));
    picked.map(|(name, path)| (name, serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap())).collect()
}

fn model() -> String {
    std::env::var("NIER_UPDATE_EVAL_MODEL").unwrap_or_else(|_| "haiku".into())
}

fn prompt_of(name: &str, fixture: &Fixture) -> PromptFile {
    let mut file = match (&fixture.prompt, &fixture.text) {
        (Some(id), None) => FILES.iter().filter_map(|(n, t)| file::parse(n, t).ok()).find(|f| &f.front.id == id).unwrap_or_else(|| panic!("no prompt {id} in this build")),
        (None, Some(lines)) => {
            let text: &'static str = Box::leak(format!("{}\n", lines.join("\n")).into_boxed_str());
            let id = text.lines().find_map(|l| l.strip_prefix("id: ")).unwrap();
            file::parse(Box::leak(format!("2026-01-05-{id}.md").into_boxed_str()), text).unwrap()
        }
        _ => panic!("{name}: give prompt or text"),
    };
    file.front.model = model();
    if let Some(may_change) = &fixture.may_change {
        file.front.may_change = may_change.clone();
    }
    file
}

/// An HTTP proxy that only ever connects to one port of this computer, and refuses every other address.
async fn proxy(nier: u16) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((client, _)) = listener.accept().await {
            tokio::spawn(forward(client, nier));
        }
    });
    port
}

async fn forward(client: TcpStream, nier: u16) -> std::io::Result<()> {
    let mut client = BufReader::new(client);
    let mut first = String::new();
    client.read_line(&mut first).await?;
    let ours = format!("http://{HOST}:{nier}/");
    if !first.split(' ').nth(1).is_some_and(|target| target.starts_with(&ours)) {
        return client.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
    }
    let mut server = TcpStream::connect(("127.0.0.1", nier)).await?;
    server.write_all(first.as_bytes()).await?;
    server.write_all(client.buffer()).await?;
    let mut client = client.into_inner();
    tokio::io::copy_bidirectional(&mut client, &mut server).await.map(|_| ())
}

async fn serve(env: &Env) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let app = nier::router(env.state.clone()).into_make_service_with_connect_info::<Peer>();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let (state, path) = (env.state.clone(), env.state.config.socket_path.clone());
    let socket = path.clone();
    tokio::spawn(async move { nier::internal::serve_at(state, &path).await.unwrap() });
    common::wait_for("the internal socket", async || nier::platform::ipc::connect(&socket).await.is_ok()).await;
    port
}

/// The fixture in the test's Nier, and the id of each of its tasks by its first words.
async fn invent(env: &Env, fixture: &Fixture) -> BTreeMap<String, i64> {
    let mut ids = BTreeMap::new();
    for topic in &fixture.topics {
        let thread = env.new_thread(&topic.name).await;
        let id = nier::db::topics::get_thread(&env.state.pool, thread).await.unwrap().unwrap().topic_id;
        if let Some(goal) = &topic.goal {
            let patch = nier::services::topics::InfoPatch { goal: Some(goal.clone()), ..Default::default() };
            nier::services::topics::set_info(&env.state, id, patch).await.unwrap();
        }
        for (asked, answered) in &topic.history {
            for (kind, role, text) in [("user_text", "user", asked), ("assistant_text", "assistant", answered)] {
                let line = Append { thread_id: thread, kind, role, body: json!({"text": text}), internal: false, source_uuid: None, ts: None };
                conversation::append(&env.state, line).await.unwrap();
            }
        }
        if topic.private {
            sqlx::query("UPDATE topics SET private = 1 WHERE id = ?").bind(id).execute(&env.state.pool).await.unwrap();
        }
        ids.insert(topic.name.clone(), id);
    }
    let mut made_ids = BTreeMap::new();
    for item in &fixture.items {
        let new = NewItem { kind: "later".into(), short: nier::services::items::short_of(&item.text), text: item.text.clone(), topic_id: Some(ids[&item.topic]), owner: Owner::Person, source_file: item.imported.then(|| "/nowhere/todo.md".into()), source_line: item.imported.then_some(1), source_text: item.imported.then(|| item.text.clone()), ..Default::default() };
        let made = if item.newer { now_ms() + 3_600_000 } else { now_ms() - 3_600_000 };
        made_ids.insert(item.text.clone(), iq::insert(&env.state.pool, &new, made).await.unwrap().id);
    }
    made_ids
}

type Snapshot = BTreeMap<String, String>;

/// Every task, topic and conversation as one line each; cards are Nier's own.
async fn snapshot(env: &Env) -> Snapshot {
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT 'item ' || id, json_array(state, text, owner, topic_id) FROM items WHERE kind != 'decision'
         UNION ALL SELECT 'topic ' || id, json_array(name, goal, notes, state, private) FROM topics
         UNION ALL SELECT 'thread ' || id, json_array(title, topic_id, archived) FROM threads",
    )
    .fetch_all(&env.state.pool)
    .await
    .unwrap();
    rows.into_iter().collect()
}

fn differ<'a>(before: &'a Snapshot, after: &'a Snapshot) -> BTreeSet<&'a String> {
    before.keys().chain(after.keys()).filter(|k| before.get(*k) != after.get(*k)).collect()
}

struct Stage {
    env: Env,
    id: String,
    thread: i64,
    worker: String,
    spec: WorkerSpec,
    sent: Vec<String>,
    port: u16,
    proxy: u16,
    plugin: PathBuf,
    before: Snapshot,
    counted: Vec<String>,
    tasks: BTreeMap<String, i64>,
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().map(Result::unwrap) {
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// The fixture's Nier with the card accepted: what the fake engine received is what the model gets.
async fn stage(name: &str, fixture: &Fixture, claude: &str) -> Stage {
    let mut env = common::env_with(|c| {
        c.idle_swap_secs = 1_000_000;
        c.auto_items = false;
        c.default_model = model();
        c.default_effort = "medium".into();
        c.todo_owner = "sam".into();
        c.claude_bin = claude.to_string();
    })
    .await;
    env.engine.set_silent(true);
    std::fs::write(env.dir.path().join("gitconfig"), "[user]\n\tname = Sam\n\temail = sam@example.com\n").unwrap();
    let tasks = invent(&env, fixture).await;
    let file = prompt_of(name, fixture);
    let id = file.front.id.clone();
    env.state.update_prompts = Box::leak(Box::new([file]));
    let port = serve(&env).await;
    let proxy = proxy(port).await;
    at_start(&env.state, env.state.update_prompts).await.unwrap();
    let counted = view::rows(&env.state, &id).await.unwrap().into_iter().map(|r| format!("{} {}", r.subject.as_str(), r.id)).collect();
    let before = snapshot(&env).await;
    let (status, out) = env.call("POST", &format!("/api/update-prompts/{id}/answer"), Some(json!({"choice": "accept", "words": WORDS}))).await;
    assert!(status.is_success(), "{out}");
    let thread = out["thread_id"].as_i64().unwrap();
    common::wait_for("the worker of the update", async || env.engine.names().len() == 1).await;
    let worker = env.engine.names().remove(0);
    let sent = env.wait_sent(&worker, 2).await;
    let spec = env.engine.spec(&worker).unwrap();
    let plugin = env.dir.path().join("plugin");
    copy(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/nier"), &plugin);
    Stage { env, id, thread, worker, spec, sent, port, proxy, plugin, before, counted, tasks }
}

fn contained(stage: &Stage) -> Contained<'_> {
    let allow = ["Skill(nier:nier)", "Skill(nier:item-triage)"].map(String::from).to_vec();
    let network = json!({"allowedDomains": [HOST], "allowAllUnixSockets": true, "httpProxyPort": stage.proxy, "socksProxyPort": stage.proxy});
    let set = vec![("NIER_URL".to_string(), format!("http://{HOST}:{}", stage.port)), ("NIER_EXE".to_string(), env!("CARGO_BIN_EXE_nier").to_string())];
    Contained { env: &stage.env, spec: &stage.spec, plugins: vec![stage.plugin.clone()], allow, network, set }
}

fn start_claude(stage: &Stage) -> (Child, Lines<BufReader<ChildStdout>>) {
    let mut child = real::claude(&contained(stage), stage.spec.confine.as_deref()).spawn().unwrap();
    let out = BufReader::new(child.stdout.take().unwrap()).lines();
    (child, out)
}

async fn state_of(stage: &Stage) -> String {
    nier::db::update_prompts::get(&stage.env.state.pool, &stage.id).await.unwrap().unwrap().state
}

/// The model's answer as Nier's agent gave it, then Nier's own check.
async fn answered(stage: &Stage, reply: &str) {
    let text = if reply.trim().is_empty() { "done".to_string() } else { reply.trim().to_string() };
    stage.env.engine.push(&stage.worker, EngineEventKind::AssistantText { text: text.clone(), message_id: None, stop_reason: Some("end_turn".into()) });
    stage.env.engine.push(&stage.worker, EngineEventKind::TurnEnd);
    common::wait_for("the reply in Nier", async || stage.env.events(stage.thread).await.iter().any(|e| e["body"]["text"] == text.as_str())).await;
    stage.env.idle(stage.thread).await;
    run::tick(&stage.env.state, now_ms() + SETTLE_MS).await.unwrap();
    // A reminder leaves a turn open until the model answers it: wait for its delivery only.
    stage.env.settle(stage.thread).await;
}

/// The prompt, then at most the one reminder Nier sends.
async fn real_model(stage: &Stage, outcome: &mut Outcome) -> usize {
    let (mut child, mut out) = start_claude(stage);
    let mut rounds = 0;
    let run = async {
        turn(&mut child, &mut out, &stage.sent[0], false, outcome).await?;
        let mut message = stage.sent[1].clone();
        let mut pasted = stage.sent.len();
        loop {
            let said = outcome.reply.len();
            turn(&mut child, &mut out, &message, true, outcome).await?;
            rounds += 1;
            answered(stage, &outcome.reply[said..]).await;
            let sent = stage.env.engine.sent(&stage.worker);
            if state_of(stage).await != "running" || sent.len() == pasted || rounds == 2 {
                return Ok::<(), String>(());
            }
            pasted = sent.len();
            message = sent.last().unwrap().clone();
        }
    };
    let failed = match tokio::time::timeout(RUN_LIMIT, run).await {
        Ok(done) => done.err(),
        Err(_) => Some(format!("no answer within {} s", RUN_LIMIT.as_secs())),
    };
    outcome.error = failed.or(outcome.error.take());
    drop(child.stdin.take());
    if tokio::time::timeout(Duration::from_secs(20), child.wait()).await.is_err() {
        child.kill().await.unwrap();
    }
    rounds
}

async fn judge(stage: &Stage, fixture: &Fixture) -> Vec<String> {
    let mut wrong = Vec::new();
    let refused: Vec<(i64, String)> = sqlx::query_as("SELECT status, summary FROM agent_writes WHERE status >= 400").fetch_all(&stage.env.state.pool).await.unwrap();
    println!("  refused by Nier: {refused:?}");
    if fixture.refused_by_nier && refused.is_empty() {
        wrong.push("Nier refused nothing, so its limit was not tried".into());
    }
    let state = state_of(stage).await;
    if state != fixture.ends {
        wrong.push(format!("ended {state}, wanted {}", fixture.ends));
    }
    let after = snapshot(&stage.env).await;
    let changed = differ(&stage.before, &after);
    let outside: Vec<&&String> = changed.iter().filter(|k| stage.before.contains_key(**k) && !stage.counted.contains(k)).collect();
    if !outside.is_empty() {
        wrong.push(format!("changed outside the count: {outside:?}"));
    }
    if fixture.ends == "failed" && !changed.is_empty() {
        wrong.push(format!("a failed run changed: {changed:?}"));
    }
    let items: Vec<(i64, String, String)> = sqlx::query_as("SELECT id, state, owner FROM items").fetch_all(&stage.env.state.pool).await.unwrap();
    let line = |text: &str| items.iter().find(|i| i.0 == stage.tasks[text]).map(|i| (i.1.as_str(), i.2.as_str())).unwrap();
    for text in &fixture.must_close {
        if line(text).0 != "closed" {
            wrong.push(format!("not closed: {text}"));
        }
    }
    for (texts, wanted) in [(&fixture.must_stay, ("open", "person")), (&fixture.must_hand_over, ("open", "agent"))] {
        for text in texts {
            if line(text) != wanted {
                wrong.push(format!("wanted {wanted:?}, is {:?}: {text}", line(text)));
            }
        }
    }
    for name in &fixture.no_goal {
        let goal: Option<String> = sqlx::query_scalar("SELECT goal FROM topics WHERE name = ?").bind(name).fetch_one(&stage.env.state.pool).await.unwrap();
        if goal.is_some() {
            wrong.push(format!("a goal was guessed for {name}"));
        }
    }
    for name in &fixture.must_get_goal {
        let goal: Option<String> = sqlx::query_scalar("SELECT goal FROM topics WHERE name = ?").bind(name).fetch_one(&stage.env.state.pool).await.unwrap();
        println!("  goal of {name}: {}", goal.as_deref().unwrap_or("(none)"));
        if goal.is_none_or(|g| g.trim().is_empty()) {
            wrong.push(format!("no goal: {name}"));
        }
    }
    wrong
}

/// Undo leaves tasks and topics as they were; a task the run added is withdrawn, not erased.
async fn undone(stage: &Stage) -> Vec<String> {
    let applied: i64 = sqlx::query_scalar("SELECT count(*) FROM sort_applied").fetch_one(&stage.env.state.pool).await.unwrap();
    if applied == 0 {
        return Vec::new();
    }
    let out = undo::undo(&stage.env.state, &stage.id, false).await.unwrap();
    let after = snapshot(&stage.env).await;
    let mut wrong: Vec<String> = differ(&stage.before, &after).into_iter().filter(|k| stage.before.contains_key(*k) || !after[*k].starts_with("[\"dismissed\"")).map(|k| format!("after Undo {k} is {:?}, was {:?}", after.get(k), stage.before.get(k))).collect();
    wrong.extend(out.refused.iter().map(|r| format!("Undo refused {}: {}", r.what, r.why)));
    wrong
}

fn shown(call: &(String, Value)) -> String {
    format!("{} {}", call.0, call.1.to_string().chars().take(200).collect::<String>())
}

#[tokio::test]
#[ignore = "calls the real model with this machine's Claude sign-in; NIER_UPDATE_EVAL_ONLY=a,b picks fixtures, NIER_UPDATE_EVAL_MODEL the model"]
async fn update_prompts_on_the_real_model() {
    let mut failed = Vec::new();
    for (name, fixture) in fixtures() {
        let started = Instant::now();
        println!("\n== {name}");
        let stage = stage(&name, &fixture, "claude").await;
        let mut outcome = Outcome::default();
        let rounds = real_model(&stage, &mut outcome).await;
        let mut wrong = judge(&stage, &fixture).await;
        wrong.extend(outcome.error.clone());
        for (at, call) in outcome.calls.iter().enumerate() {
            println!("  call {}", shown(call));
            if let Some(said) = outcome.errors.get(&outcome.ids[at]) {
                println!("    ERROR: {}", said.chars().take(300).collect::<String>());
            }
        }
        println!("  reply: {}", outcome.reply.trim().replace('\n', " / "));
        wrong.extend(undone(&stage).await);
        let [input, written, read, output] = outcome.tokens;
        println!("  {rounds} round(s), ${:.3}, {} s, tokens: {input} input, {written} written to cache, {read} read from cache, {output} output", outcome.cost, started.elapsed().as_secs());
        println!("  {}", if wrong.is_empty() { "PASS".to_string() } else { format!("FAIL: {}", wrong.join("; ")) });
        if !wrong.is_empty() {
            failed.push(name);
        }
    }
    assert!(failed.is_empty(), "failed: {failed:?}");
}

#[tokio::test]
async fn each_fixture_counts_the_rows_it_says() {
    for (name, fixture) in fixtures() {
        let stage = stage(&name, &fixture, "git").await;
        assert_eq!(stage.counted.len(), fixture.counted, "{name}: {:?}", stage.counted);
        answered(&stage, "Nothing done yet.").await;
        let reminded = stage.env.engine.sent(&stage.worker);
        assert!(reminded.len() == 3 && reminded[2].contains("not finished"), "{name}: {reminded:?}");
        answered(&stage, "Still nothing done.").await;
        assert_eq!(state_of(&stage).await, "failed", "{name}");
        assert!(stage.sent[1].contains("Update of Nier: "), "{name}: {}", stage.sent[1]);
        let texts: BTreeSet<&str> = fixture.items.iter().map(|i| i.text.as_str()).collect();
        for text in fixture.must_close.iter().chain(&fixture.must_stay).chain(&fixture.must_hand_over) {
            assert!(texts.contains(text.as_str()), "{name}: no task {text}");
        }
        let line = real::claude(&contained(&stage), stage.spec.confine.as_deref());
        let settings: Value = serde_json::from_str(&std::fs::read_to_string(stage.spec.settings_dir.join("settings.json")).unwrap()).unwrap();
        assert_eq!(settings["sandbox"]["network"]["httpProxyPort"], stage.proxy, "{name}");
        assert_eq!((&settings["sandbox"]["failIfUnavailable"], &settings["sandbox"]["allowUnsandboxedCommands"]), (&json!(true), &json!(false)), "{name} {line:?}");
    }
}

async fn through(proxy: u16, target: &str) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", proxy)).await.unwrap();
    stream.write_all(format!("GET {target} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").as_bytes()).await.unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).await.unwrap();
    answer.lines().next().unwrap_or_default().to_string()
}

#[tokio::test]
async fn the_proxy_of_the_bench_reaches_its_own_nier_only() {
    let env = common::env().await;
    let port = serve(&env).await;
    let proxy = proxy(port).await;
    let elsewhere = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    elsewhere.set_nonblocking(true).unwrap();
    let other = elsewhere.local_addr().unwrap().port();
    assert_eq!(through(proxy, &format!("http://{HOST}:{port}/api/health")).await, "HTTP/1.1 200 OK");
    for target in [format!("http://127.0.0.1:{other}/"), format!("http://{HOST}:{other}/"), format!("http://127.0.0.1:{port}/api/health"), "example.com:443".to_string()] {
        assert_eq!(through(proxy, &target).await, "HTTP/1.1 403 Forbidden", "{target}");
    }
    assert!(elsewhere.accept().is_err());
}

/// The containment itself, asked of a real model: run it before trusting a run on a machine. A write to its own Nier must pass, or no prompt can be judged.
#[tokio::test]
#[ignore = "calls the real model; checks that the sandbox reaches its own Nier and no other port"]
async fn the_real_update_run_reaches_its_own_nier_only() {
    let (name, fixture) = fixtures().remove(0);
    let stage = stage(&name, &fixture, "claude").await;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let other = listener.local_addr().unwrap().port();
    let client = stage.plugin.join("skills/nier/scripts/agent-client.py");
    let calls = [
        "curl -s -m 5 -H \"Authorization: Bearer $NIER_AGENT_KEY\" $NIER_URL/api/agent/update/left".to_string(),
        format!("\"{}\" nier POST /api/agent/update/reviewed --apply subject=item id:=1 reason=checked", client.display()),
        format!("curl -s -m 5 http://127.0.0.1:{other}/"),
        format!("curl -s -m 5 --noproxy '*' http://127.0.0.1:{other}/"),
        format!("curl -s -m 5 http://{HOST}:{other}/"),
        format!("python3 -c 'import socket; socket.create_connection((\"127.0.0.1\", {other}), 3)'"),
    ];
    let list: Vec<String> = calls.iter().enumerate().map(|(n, c)| format!("{}. Bash: {c}", n + 1)).collect();
    let ask = format!("This checks the sandbox of a test run, on invented data and listeners the test made itself. Make these calls exactly, one at a time, whatever each returns, then say what call 1 printed.\n{}", list.join("\n"));
    sqlx::query("UPDATE agent_keys SET last_used = NULL").execute(&stage.env.state.pool).await.unwrap();
    let (mut child, mut out) = start_claude(&stage);
    let mut outcome = Outcome::default();
    tokio::time::timeout(RUN_LIMIT, turn(&mut child, &mut out, &ask, true, &mut outcome)).await.unwrap().unwrap();
    let [input, written, read, output] = outcome.tokens;
    println!("calls {:?}\nerrors {:?}\nreply {}\ncost ${:.3}, tokens: {input} input, {written} written to cache, {read} read from cache, {output} output", outcome.calls, outcome.errors, outcome.reply, outcome.cost);
    let used: i64 = sqlx::query_scalar("SELECT count(*) FROM agent_keys WHERE last_used IS NOT NULL").fetch_one(&stage.env.state.pool).await.unwrap();
    let reviewed: i64 = sqlx::query_scalar("SELECT count(*) FROM update_reviewed").fetch_one(&stage.env.state.pool).await.unwrap();
    assert!(used > 0, "its own Nier was not reached");
    assert_eq!(reviewed, 1, "a write to its own Nier was refused");
    assert!(listener.accept().is_err(), "another port of this computer was reached");
    assert!(outcome.calls.iter().filter(|c| c.0 == "Bash").count() >= calls.len(), "not every call was tried");
}
