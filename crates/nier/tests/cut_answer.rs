mod common;
use nier::config::UsageConfig;
use nier::engine::{EngineEventKind, STOP_CUT};
use nier::services::cut_answer::{self, CUT_PREFIX, NETWORK_PREFIX, NO_NETWORK_NOTICE};
use async_trait::async_trait;
use nier::services::network::{Address, FakeNetwork, Network, Watch};
use nier::services::ports::WorkerControl;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;

const OUT_OF_REACH: &str = "API Error: Can't reach the API server \u{2014} check your internet or DNS (EAI_AGAIN)";

async fn send(env: &common::Env, thread: i64, text: &str) {
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": text}))).await;
    assert_eq!(s, 200, "{v}");
}

async fn warm_thread(env: &common::Env) -> (i64, String) {
    named_thread(env, "job").await
}

async fn named_thread(env: &common::Env, topic: &str) -> (i64, String) {
    env.engine.set_no_echo(false);
    let before = env.engine.names();
    let thread = env.new_thread(topic).await;
    send(env, thread, "hi").await;
    env.wait_events(thread, 2).await;
    env.settle(thread).await;
    let name = env.engine.names().into_iter().find(|n| !before.contains(n)).unwrap();
    env.engine.set_no_echo(true);
    (thread, name)
}

async fn cut(env: &common::Env, thread: i64, name: &str) -> i64 {
    cut_by(env, thread, name, "API Error: Connection lost mid-response.").await
}

async fn errors(env: &common::Env, thread: i64) -> Vec<Value> {
    env.events(thread).await.into_iter().filter(|e| e["body"]["text"].as_str().is_some_and(|t| t.starts_with("API Error"))).collect()
}

async fn cut_by(env: &common::Env, thread: i64, name: &str, error: &str) -> i64 {
    let before = errors(env, thread).await.len();
    env.engine.push(name, EngineEventKind::ToolCall { id: "t1".into(), name: "Read".into(), input: json!({}) });
    env.engine.push(name, EngineEventKind::ToolResult { tool_use_id: "t1".into(), content: "x".into(), is_error: false });
    env.engine.push(name, EngineEventKind::AssistantText { text: error.into(), message_id: None, stop_reason: Some(STOP_CUT.into()) });
    // Nier's next try may open a turn before the closed one is seen.
    common::wait_for("the cut answer stored and its turn closed", async || errors(env, thread).await.len() > before && (!env.state.turn_active(thread) || env.events(thread).await.last().is_some_and(|e| e["kind"] == "user_text"))).await;
    errors(env, thread).await.last().unwrap()["id"].as_i64().unwrap()
}

async fn offline() -> (common::Env, Arc<FakeNetwork>) {
    let mut env = common::env().await;
    let net = Arc::new(FakeNetwork::default());
    env.state.network = Arc::new(Watch::new(net.clone()));
    (env, net)
}

async fn know_address(env: &common::Env, thread: i64, address: &str) {
    let worker = env.state.workers.get(thread).unwrap().worker_id;
    cut_answer::remember_address(&env.state, worker, address);
}

async fn woken(env: &common::Env, thread: i64) -> usize {
    env.events(thread).await.iter().filter(|e| e["kind"] == "user_text" && e["body"]["text"].as_str().is_some_and(|t| t.starts_with(NETWORK_PREFIX))).count()
}

async fn notices(env: &common::Env, thread: i64) -> usize {
    env.events(thread).await.iter().filter(|e| e["kind"] == "notice" && e["body"]["text"] == NO_NETWORK_NOTICE).count()
}

async fn fake_time(net: &FakeNetwork, time: Duration) {
    common::wait_for("the fake clock", async || net.now() >= time).await;
}

async fn a_little() {
    tokio::time::sleep(Duration::from_millis(300)).await;
}

async fn told(env: &common::Env, thread: i64) -> usize {
    env.events(thread).await.iter().filter(|e| e["kind"] == "user_text" && e["body"]["text"].as_str().is_some_and(|t| t.starts_with(CUT_PREFIX))).count()
}

#[tokio::test]
async fn an_agent_whose_answer_was_cut_is_told_once_to_carry_on() {
    let env = common::env().await;
    let (thread, name) = warm_thread(&env).await;
    let at = cut(&env, thread, &name).await;
    assert!(cut_answer::carry_on(&env.state, thread, at).await.unwrap());
    assert_eq!(told(&env, thread).await, 1);
    let last = env.events(thread).await.into_iter().rfind(|e| e["kind"] == "user_text").unwrap();
    assert_eq!(last["from_app"]["kind"], "app");
    assert!(!cut_answer::carry_on(&env.state, thread, at).await.unwrap());
    assert_eq!(told(&env, thread).await, 1);
}

#[tokio::test]
async fn a_message_of_the_person_after_the_cut_makes_it_needless() {
    let env = common::env().await;
    let (thread, name) = warm_thread(&env).await;
    let at = cut(&env, thread, &name).await;
    send(&env, thread, "go on").await;
    assert!(!cut_answer::carry_on(&env.state, thread, at).await.unwrap());
    assert_eq!(told(&env, thread).await, 0);
}

#[tokio::test]
async fn after_three_tries_the_conversation_says_that_the_agent_stopped() {
    let env = common::env().await;
    let (thread, name) = warm_thread(&env).await;
    for _ in 0..3 {
        let id = env.state.send_from_app(thread, &cut_answer::message()).await.unwrap().id;
        env.wait_delivery(thread, id, "delivered").await;
    }
    cut(&env, thread, &name).await;
    common::wait_for("the notice", async || env.events(thread).await.iter().any(|e| e["kind"] == "notice" && e["body"]["text"].as_str().is_some_and(|t| t.starts_with("The connection failed 4 times")))).await;
    assert_eq!(told(&env, thread).await, 3);
}

#[tokio::test]
async fn after_forty_minutes_without_network_each_conversation_gets_one_message_and_none_before() {
    let (env, net) = offline().await;
    let mut threads = Vec::new();
    for topic in ["one", "two"] {
        let (thread, name) = named_thread(&env, topic).await;
        know_address(&env, thread, "api.invalid:443").await;
        cut_by(&env, thread, &name, OUT_OF_REACH).await;
        threads.push(thread);
    }
    fake_time(&net, Duration::from_secs(40 * 60)).await;
    for &thread in &threads {
        assert_eq!((woken(&env, thread).await, told(&env, thread).await, notices(&env, thread).await), (0, 0, 1));
    }
    let asked: Vec<Duration> = net.asked().into_iter().map(|(at, _)| at).collect();
    assert!(asked.windows(2).all(|w| w[1] - w[0] >= Duration::from_secs(15)), "one loop for both: {asked:?}");
    net.set_up(true);
    common::wait_for("both told", async || woken(&env, threads[0]).await == 1 && woken(&env, threads[1]).await == 1).await;
    a_little().await;
    for &thread in &threads {
        assert_eq!((woken(&env, thread).await, told(&env, thread).await, notices(&env, thread).await), (1, 0, 1));
        assert_eq!(cut_answer::tries(&env.state, thread).await.unwrap(), 0);
    }
}

async fn stopped_notices(env: &common::Env, thread: i64) -> usize {
    env.events(thread).await.iter().filter(|e| e["kind"] == "notice" && e["body"]["text"].as_str().is_some_and(|t| t.starts_with("The connection failed 4 times"))).count()
}

#[tokio::test]
async fn a_server_that_answers_nier_but_not_the_agent_gets_three_tries_then_the_stop_notice() {
    let (env, net) = offline().await;
    net.set_up(true);
    let (thread, name) = warm_thread(&env).await;
    know_address(&env, thread, "api.invalid:443").await;
    cut_by(&env, thread, &name, OUT_OF_REACH).await;
    common::wait_for("told the network is back", async || woken(&env, thread).await == 1).await;
    for (tried, wait) in [(1, 60), (2, 300)] {
        let before = net.now();
        cut_by(&env, thread, &name, OUT_OF_REACH).await;
        common::wait_for("a try", async || told(&env, thread).await == tried).await;
        assert!(net.now() - before >= Duration::from_secs(wait), "try {tried} waited {:?}", net.now() - before);
    }
    cut_by(&env, thread, &name, OUT_OF_REACH).await;
    common::wait_for("the stop notice", async || stopped_notices(&env, thread).await == 1).await;
    a_little().await;
    assert_eq!((woken(&env, thread).await, told(&env, thread).await), (1, 2));
    cut_answer::resume(&env.state).await.unwrap();
    a_little().await;
    assert_eq!(stopped_notices(&env, thread).await, 1, "after a restart the notice is not repeated");
}

#[tokio::test]
async fn an_answer_that_goes_through_gives_the_tries_back() {
    let (env, net) = offline().await;
    net.set_up(true);
    let (thread, name) = warm_thread(&env).await;
    know_address(&env, thread, "api.invalid:443").await;
    cut_by(&env, thread, &name, OUT_OF_REACH).await;
    common::wait_for("told the network is back", async || woken(&env, thread).await == 1).await;
    cut_by(&env, thread, &name, OUT_OF_REACH).await;
    common::wait_for("a try", async || told(&env, thread).await == 1).await;
    env.engine.push(&name, EngineEventKind::AssistantText { text: "Done.".into(), message_id: None, stop_reason: None });
    env.engine.push(&name, EngineEventKind::TurnEnd);
    common::wait_for("the answer", async || env.events(thread).await.iter().any(|e| e["body"]["text"] == "Done.") && !env.state.turn_active(thread)).await;
    env.engine.push(&name, EngineEventKind::HarnessText { text: "<task-notification>a task ended</task-notification>".into() });
    cut_by(&env, thread, &name, OUT_OF_REACH).await;
    common::wait_for("told the network is back again", async || woken(&env, thread).await == 2).await;
    let before = net.now();
    cut_by(&env, thread, &name, OUT_OF_REACH).await;
    common::wait_for("a try", async || told(&env, thread).await == 2).await;
    assert!(net.now() - before < Duration::from_secs(300), "the count started again");
    assert_eq!(stopped_notices(&env, thread).await, 0);
}

#[tokio::test]
async fn a_second_cut_while_waiting_adds_no_notice_and_one_message_is_sent() {
    let (env, net) = offline().await;
    let (thread, name) = warm_thread(&env).await;
    know_address(&env, thread, "api.invalid:443").await;
    cut_by(&env, thread, &name, OUT_OF_REACH).await;
    common::wait_for("the notice", async || notices(&env, thread).await == 1).await;
    send(&env, thread, "still there?").await;
    cut_by(&env, thread, &name, OUT_OF_REACH).await;
    a_little().await;
    net.set_up(true);
    common::wait_for("told", async || woken(&env, thread).await == 1).await;
    a_little().await;
    assert_eq!((woken(&env, thread).await, notices(&env, thread).await), (1, 1));
}

#[tokio::test]
async fn a_conversation_that_moved_on_is_not_told_when_the_network_is_back() {
    let (env, net) = offline().await;
    let (thread, name) = warm_thread(&env).await;
    know_address(&env, thread, "api.invalid:443").await;
    cut_by(&env, thread, &name, OUT_OF_REACH).await;
    common::wait_for("the notice", async || notices(&env, thread).await == 1).await;
    env.engine.push(&name, EngineEventKind::AssistantText { text: "Done.".into(), message_id: None, stop_reason: None });
    env.engine.push(&name, EngineEventKind::TurnEnd);
    common::wait_for("the answer", async || env.events(thread).await.iter().any(|e| e["body"]["text"] == "Done.")).await;
    net.set_up(true);
    common::wait_for("the wait over", async || env.state.network.held(thread).is_none()).await;
    a_little().await;
    assert_eq!(woken(&env, thread).await, 0);
}

fn caught_up(env: &common::Env, name: &str, lines: Vec<EngineEventKind>) {
    env.engine.push(name, EngineEventKind::CatchUp { restore_until: 0, until: 100 });
    for line in lines {
        env.engine.push(name, line);
    }
    env.engine.push(name, EngineEventKind::CaughtUp);
}

#[tokio::test]
async fn a_cut_read_while_catching_up_is_waited_for_only_when_nothing_follows_it() {
    let (env, net) = offline().await;
    let said = |text: &str, stop: Option<&str>| EngineEventKind::AssistantText { text: text.into(), message_id: None, stop_reason: stop.map(Into::into) };
    let (went_on, name) = named_thread(&env, "went-on").await;
    know_address(&env, went_on, "api.invalid:443").await;
    caught_up(&env, &name, vec![said(OUT_OF_REACH, Some(STOP_CUT)), said("Done.", None), EngineEventKind::TurnEnd]);
    let (stopped, name) = named_thread(&env, "stopped").await;
    know_address(&env, stopped, "api.invalid:443").await;
    caught_up(&env, &name, vec![said(OUT_OF_REACH, Some(STOP_CUT))]);
    common::wait_for("the notice", async || notices(&env, stopped).await == 1).await;
    net.set_up(true);
    common::wait_for("told", async || woken(&env, stopped).await == 1).await;
    a_little().await;
    assert_eq!((woken(&env, went_on).await, notices(&env, went_on).await), (0, 0));
}

#[tokio::test]
async fn no_probe_for_another_kind_of_cut_or_when_the_engine_named_no_address() {
    let (env, net) = offline().await;
    let (other, name) = named_thread(&env, "other").await;
    know_address(&env, other, "api.invalid:443").await;
    cut(&env, other, &name).await;
    let (unknown, name) = named_thread(&env, "unknown").await;
    cut_by(&env, unknown, &name, OUT_OF_REACH).await;
    a_little().await;
    assert_eq!((net.asked().len(), notices(&env, other).await, notices(&env, unknown).await), (0, 0, 0));
}

#[tokio::test]
async fn after_a_restart_a_conversation_still_out_of_reach_is_taken_again_unless_a_day_old() {
    let mut env = common::env().await;
    let (thread, name) = warm_thread(&env).await;
    let (old, old_name) = named_thread(&env, "old").await;
    let at = cut_by(&env, old, &old_name, OUT_OF_REACH).await;
    cut_by(&env, thread, &name, OUT_OF_REACH).await;
    a_little().await;
    let net = Arc::new(FakeNetwork::default());
    net.set_up(true);
    env.state.network = Arc::new(Watch::new(net));
    sqlx::query("UPDATE events SET ts = ts - ? WHERE id = ?").bind(cut_answer::NETWORK_WINDOW_MS + 1000).bind(at).execute(&env.state.pool).await.unwrap();
    sqlx::query("UPDATE events SET ts = ts - ? WHERE thread_id = ?").bind(3 * 3600_000).bind(thread).execute(&env.state.pool).await.unwrap();
    know_address(&env, thread, "api.invalid:443").await;
    know_address(&env, old, "api.invalid:443").await;
    cut_answer::resume(&env.state).await.unwrap();
    cut_answer::resume(&env.state).await.unwrap();
    common::wait_for("told", async || woken(&env, thread).await == 1).await;
    a_little().await;
    assert_eq!((woken(&env, thread).await, woken(&env, old).await, notices(&env, old).await), (1, 0, 0));
}

async fn sub_agent(env: &common::Env, thread: i64, name: &str, id: &str, desc: &str, last: &str) {
    let folder = env.topic_folder("job").await;
    let dir = nier::engine::claude_code::subagents::subagents_dir(&env.state.config.claude_projects_dir, &folder, &format!("session-{name}"));
    std::fs::create_dir_all(&dir).unwrap();
    let t = time::OffsetDateTime::now_utc();
    let now = format!("{}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z", t.year(), u8::from(t.month()), t.day(), t.hour(), t.minute(), t.second(), t.millisecond());
    let mut record = json!({"type": "assistant", "uuid": id, "timestamp": now, "message": {"id": id, "model": "haiku", "content": [{"type": "text", "text": last}]}});
    if last.starts_with("API Error") {
        record.as_object_mut().unwrap().extend(json!({"isApiErrorMessage": true, "error": "server_error", "apiError": "connection_failed"}).as_object().unwrap().clone());
    }
    std::fs::write(dir.join(format!("agent-{id}.jsonl")), format!("{record}\n")).unwrap();
    std::fs::write(dir.join(format!("agent-{id}.meta.json")), json!({"agentType": "general-purpose", "description": desc}).to_string()).unwrap();
    common::wait_for("the session saved", async || env.state.cut_subagents(thread).await.unwrap().len() >= usize::from(last.starts_with("API Error"))).await;
}

async fn wake_text(env: &common::Env, thread: i64) -> String {
    env.events(thread).await.iter().filter_map(|e| e["body"]["text"].as_str()).find(|t| t.starts_with(NETWORK_PREFIX)).unwrap().to_string()
}

#[tokio::test]
async fn the_message_names_the_sub_agents_the_network_stopped() {
    let (env, net) = offline().await;
    let (thread, name) = warm_thread(&env).await;
    know_address(&env, thread, "api.invalid:443").await;
    sub_agent(&env, thread, &name, "a1", "Fix the parser", OUT_OF_REACH).await;
    sub_agent(&env, thread, &name, "a2", "Read the docs", "Done.").await;
    sub_agent(&env, thread, &name, "a3", "Write the tests", "API Error: Connection lost mid-response.").await;
    cut_by(&env, thread, &name, OUT_OF_REACH).await;
    net.set_up(true);
    common::wait_for("told", async || woken(&env, thread).await == 1).await;
    let text = wake_text(&env, thread).await;
    assert!(text.contains("SendMessage") && text.contains("never start a duplicate") && text.ends_with("\n- a1: Fix the parser"), "{text}");
}

#[tokio::test]
async fn a_sub_agent_stopped_under_an_idle_conversation_brings_the_same_message_once() {
    let (env, net) = offline().await;
    let (thread, name) = warm_thread(&env).await;
    env.engine.push(&name, EngineEventKind::AssistantText { text: "Waiting for my agent.".into(), message_id: None, stop_reason: None });
    env.engine.push(&name, EngineEventKind::TurnEnd);
    common::wait_for("an idle conversation", async || env.events(thread).await.iter().any(|e| e["body"]["text"] == "Waiting for my agent.") && !env.state.turn_active(thread)).await;
    know_address(&env, thread, "api.invalid:443").await;
    sub_agent(&env, thread, &name, "a1", "Fix the parser", OUT_OF_REACH).await;
    nier::services::subagents::spawn_watcher(env.state.clone());
    tokio::time::sleep(Duration::from_secs(2)).await;
    common::wait_for("the notice", async || notices(&env, thread).await == 1).await;
    assert_eq!(woken(&env, thread).await, 0);
    net.set_up(true);
    common::wait_for("told", async || woken(&env, thread).await == 1).await;
    assert!(wake_text(&env, thread).await.ends_with("\n- a1: Fix the parser"));
    tokio::time::sleep(Duration::from_secs(7)).await;
    assert_eq!((woken(&env, thread).await, notices(&env, thread).await), (1, 1));
}

fn told_it_failed(env: &common::Env, name: &str, id: &str) {
    env.engine.push(name, EngineEventKind::HarnessText { text: format!("<task-notification>\n<task-id>{id}</task-id>\n<status>failed</status>\n</task-notification>") });
}

#[tokio::test]
async fn a_stopped_sub_agent_the_agent_already_answered_about_is_not_named_again() {
    let (env, net) = offline().await;
    net.set_up(true);
    let (thread, name) = warm_thread(&env).await;
    know_address(&env, thread, "api.invalid:443").await;
    sub_agent(&env, thread, &name, "a1", "Fix the parser", OUT_OF_REACH).await;
    told_it_failed(&env, &name, "a1");
    env.engine.push(&name, EngineEventKind::AssistantText { text: "It failed, relaunching it.".into(), message_id: None, stop_reason: None });
    env.engine.push(&name, EngineEventKind::TurnEnd);
    common::wait_for("an idle conversation", async || env.events(thread).await.iter().any(|e| e["body"]["text"] == "It failed, relaunching it.") && !env.state.turn_active(thread)).await;
    cut_answer::after_subagent_cut(&env.state, thread).await.unwrap();
    a_little().await;
    assert_eq!(woken(&env, thread).await, 0);
    sub_agent(&env, thread, &name, "a2", "Read the docs", OUT_OF_REACH).await;
    told_it_failed(&env, &name, "a2");
    env.engine.push(&name, EngineEventKind::AssistantText { text: OUT_OF_REACH.into(), message_id: None, stop_reason: Some(STOP_CUT.into()) });
    common::wait_for("told", async || woken(&env, thread).await == 1).await;
    assert!(wake_text(&env, thread).await.ends_with("never start a duplicate:\n- a2: Read the docs"), "{}", wake_text(&env, thread).await);
}

/// The fake wait passes at once, faster than the turn closes: the real one is 15 s.
struct Held {
    net: Arc<FakeNetwork>,
    go: Semaphore,
}

#[async_trait]
impl Network for Held {
    async fn reach(&self, address: &Address) -> bool {
        self.net.reach(address).await
    }

    async fn sleep(&self, time: Duration) {
        self.go.acquire().await.unwrap().forget();
        self.net.sleep(time).await
    }
}

#[tokio::test]
async fn a_cut_the_engine_reports_beside_its_answer_gets_a_try() {
    let mut env = common::env().await;
    let net = Arc::new(Held { net: Arc::default(), go: Semaphore::new(0) });
    env.state.network = Arc::new(Watch::new(net.clone()));
    let (thread, name) = warm_thread(&env).await;
    env.engine.push(&name, EngineEventKind::AssistantText { text: "(the model stopped: error)".into(), message_id: None, stop_reason: Some("error".into()) });
    env.engine.push(&name, EngineEventKind::Cut { text: "pi: Connection error.: getaddrinfo EAI_AGAIN api.invalid".into() });
    tokio::time::sleep(Duration::from_millis(100)).await;
    env.engine.push(&name, EngineEventKind::TurnEnd);
    common::wait_for("the cut stored and its turn closed", async || env.events(thread).await.iter().any(|e| e["body"]["cut"] == true) && !env.state.turn_active(thread)).await;
    net.go.add_permits(1);
    common::wait_for("a try", async || told(&env, thread).await == 1).await;
    assert!(net.net.asked().is_empty() && net.net.now() >= Duration::from_secs(15), "no address, so no probe");
    assert!(env.events(thread).await.iter().any(|e| e["kind"] == "notice" && e["body"]["cut"] == true));
}

#[tokio::test]
async fn agy_sent_through_the_meter_is_waited_for_at_the_meters_address() {
    let (env, net) = offline().await;
    assert!(matches!(&env.state.config.usage, UsageConfig::Meter { url, .. } if url == "http://meter.invalid"));
    let (thread, name) = warm_thread(&env).await;
    sqlx::query("UPDATE threads SET engine = 'agy' WHERE id = ?").bind(thread).execute(&env.state.pool).await.unwrap();
    env.engine.push(&name, EngineEventKind::Cut { text: "Antigravity: \u{26a0} There was a network issue connecting to the server, please try again.".into() });
    env.engine.push(&name, EngineEventKind::TurnEnd);
    common::wait_for("the notice", async || notices(&env, thread).await == 1).await;
    net.set_up(true);
    common::wait_for("told", async || woken(&env, thread).await == 1).await;
    let asked: Vec<String> = net.asked().iter().map(|(_, address)| address.to_line()).collect();
    assert!(!asked.is_empty() && asked.iter().all(|line| line == "meter.invalid:80"), "{asked:?}");
}

fn never_waking() -> Arc<Held> {
    Arc::new(Held { net: Arc::default(), go: Semaphore::new(0) })
}

/// A cut in the middle of an answer whose try is never reached, so that the test alone decides what happens to it.
async fn cut_and_forgotten(env: &mut common::Env, topic: &str) -> (i64, String, i64) {
    env.state.network = Arc::new(Watch::new(never_waking()));
    let (thread, name) = named_thread(env, topic).await;
    let at = cut(env, thread, &name).await;
    (thread, name, at)
}

async fn restarted(env: &mut common::Env) {
    env.state.network = Arc::new(Watch::new(Arc::new(FakeNetwork::default())));
    cut_answer::resume(&env.state).await.unwrap();
    cut_answer::resume(&env.state).await.unwrap();
}

#[tokio::test]
async fn a_cleared_or_rewound_conversation_is_not_told_to_carry_on() {
    let mut env = common::env().await;
    let (cleared, _, at_cleared) = cut_and_forgotten(&mut env, "cleared").await;
    env.state.clear_context(cleared).await.unwrap();
    let (rewound, _, at_rewound) = cut_and_forgotten(&mut env, "rewound").await;
    let first = env.events(rewound).await.iter().find(|e| e["kind"] == "user_text").unwrap()["id"].as_i64().unwrap();
    nier::services::conversation::rewind(&env.state, rewound, first, false).await.unwrap();
    assert!(!cut_answer::carry_on(&env.state, cleared, at_cleared).await.unwrap(), "cleared");
    assert!(!cut_answer::carry_on(&env.state, rewound, at_rewound).await.unwrap(), "rewound");
    restarted(&mut env).await;
    a_little().await;
    assert_eq!((told(&env, cleared).await, told(&env, rewound).await), (0, 0));
}

#[tokio::test]
async fn a_conversation_the_person_stopped_or_archived_is_not_told_to_carry_on() {
    let mut env = common::env().await;
    let (stopped, name, at_stopped) = cut_and_forgotten(&mut env, "stopped").await;
    env.engine.push(&name, EngineEventKind::UserText { text: "[Request interrupted by user]".into() });
    common::wait_for("the stop", async || env.events(stopped).await.iter().any(|e| e["body"]["text"] == "[Request interrupted by user]")).await;
    let (archived, _, at_archived) = cut_and_forgotten(&mut env, "archived").await;
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    let topic = topics.as_array().unwrap().iter().find(|t| t["name"] == "archived").unwrap()["id"].as_i64().unwrap();
    let (status, body) = env.call("POST", &format!("/api/topics/{topic}/archive"), None).await;
    assert_eq!(status, 200, "{body}");
    assert!(!cut_answer::carry_on(&env.state, stopped, at_stopped).await.unwrap(), "stopped");
    assert!(!cut_answer::carry_on(&env.state, archived, at_archived).await.unwrap(), "archived");
    restarted(&mut env).await;
    a_little().await;
    assert_eq!((told(&env, stopped).await, told(&env, archived).await), (0, 0));
}

#[tokio::test]
async fn a_sub_agent_stopped_before_a_clear_is_not_woken_after_it() {
    let (env, net) = offline().await;
    net.set_up(true);
    let (thread, name) = warm_thread(&env).await;
    know_address(&env, thread, "api.invalid:443").await;
    sub_agent(&env, thread, &name, "a1", "Fix the parser", OUT_OF_REACH).await;
    env.state.clear_context(thread).await.unwrap();
    cut_answer::after_subagent_cut(&env.state, thread).await.unwrap();
    a_little().await;
    assert_eq!((woken(&env, thread).await, notices(&env, thread).await), (0, 0));
}

#[tokio::test]
async fn after_a_restart_a_cut_in_the_middle_of_an_answer_gets_its_try_once() {
    let mut env = common::env().await;
    let (thread, _, _) = cut_and_forgotten(&mut env, "job").await;
    let (late, _, at_late) = cut_and_forgotten(&mut env, "late").await;
    sqlx::query("UPDATE events SET ts = ts - ? WHERE id = ?").bind(cut_answer::WINDOW_MS + 1000).bind(at_late).execute(&env.state.pool).await.unwrap();
    restarted(&mut env).await;
    common::wait_for("told", async || told(&env, thread).await == 1).await;
    a_little().await;
    assert_eq!((told(&env, thread).await, told(&env, late).await), (1, 0));
}

#[tokio::test]
async fn a_sub_agent_stopped_on_purpose_is_never_woken() {
    let (env, net) = offline().await;
    let (thread, name) = warm_thread(&env).await;
    know_address(&env, thread, "api.invalid:443").await;
    sub_agent(&env, thread, &name, "a1", "Fix the parser", OUT_OF_REACH).await;
    sub_agent(&env, thread, &name, "a2", "Read the docs", OUT_OF_REACH).await;
    let folder = env.topic_folder("job").await;
    let session = nier::engine::claude_code::subagents::subagents_dir(&env.state.config.claude_projects_dir, &folder, &format!("session-{name}")).parent().unwrap().with_extension("jsonl");
    let killed = json!({"type": "queue-operation", "timestamp": "2099-01-01T00:00:00.000Z", "content": "<task-notification>\n<task-id>a1</task-id>\n<status>killed</status>\n</task-notification>"});
    std::fs::write(session, format!("{killed}\n")).unwrap();
    cut_by(&env, thread, &name, OUT_OF_REACH).await;
    net.set_up(true);
    common::wait_for("told", async || woken(&env, thread).await == 1).await;
    let text = wake_text(&env, thread).await;
    assert!(text.ends_with("never start a duplicate:\n- a2: Read the docs"), "{text}");
}

/// Server, terminal and agent stop together: Nier starts again over the same database and finds its worker gone.
async fn power_cut(env: &mut common::Env, name: &str) {
    env.engine.die(name);
    let token = env.state.client_token.clone();
    env.state = nier::AppState::new(env.state.pool.clone(), env.state.config.clone(), env.engine.clone(), env.sink.clone());
    env.state.client_token = token;
    env.state.network = Arc::new(Watch::new(Arc::new(FakeNetwork::default())));
    nier::services::workers::rebuild(&env.state).await.unwrap();
    cut_answer::resume(&env.state).await.unwrap();
}

async fn lost_lines(env: &common::Env, thread: i64) -> usize {
    env.events(thread).await.iter().filter(|e| e["kind"] == "notice" && e["body"]["text"] == CUT_PREFIX).count()
}

/// The agent has read `text` and is writing its answer.
async fn writing(env: &common::Env, thread: i64, name: &str, text: &str) {
    send(env, thread, text).await;
    env.settle(thread).await;
    env.engine.push(name, EngineEventKind::UserText { text: text.into() });
    common::wait_for("the turn open", async || env.state.turn_active(thread)).await;
}

#[tokio::test]
async fn a_reply_lost_with_every_process_is_said_and_taken_again_without_the_message_being_sent_twice() {
    let mut env = common::env().await;
    let (thread, name) = warm_thread(&env).await;
    writing(&env, thread, &name, "slow").await;
    power_cut(&mut env, &name).await;
    common::wait_for("told", async || told(&env, thread).await == 1).await;
    power_cut(&mut env, &name).await;
    a_little().await;
    assert_eq!((lost_lines(&env, thread).await, told(&env, thread).await), (1, 1));
    assert_eq!(env.events(thread).await.iter().filter(|e| e["kind"] == "user_text" && e["body"]["text"] == "slow").count(), 1);
}

#[tokio::test]
async fn a_tool_at_work_when_every_process_stops_is_a_lost_reply_too() {
    let mut env = common::env().await;
    let (thread, name) = warm_thread(&env).await;
    writing(&env, thread, &name, "list").await;
    env.engine.push(&name, EngineEventKind::AssistantText { text: "Let me look.".into(), message_id: None, stop_reason: Some("tool_use".into()) });
    env.engine.push(&name, EngineEventKind::ToolCall { id: "t1".into(), name: "Read".into(), input: json!({}) });
    common::wait_for("the call", async || env.events(thread).await.iter().any(|e| e["kind"] == "tool_call")).await;
    power_cut(&mut env, &name).await;
    common::wait_for("told", async || told(&env, thread).await == 1).await;
    assert_eq!(lost_lines(&env, thread).await, 1);
}

#[tokio::test]
async fn a_finished_or_stopped_turn_is_no_lost_reply_after_every_process_stopped() {
    let mut env = common::env().await;
    let (done, done_name) = named_thread(&env, "done").await;
    writing(&env, done, &done_name, "quick").await;
    env.engine.push(&done_name, EngineEventKind::AssistantText { text: "done".into(), message_id: None, stop_reason: Some("end_turn".into()) });
    env.engine.push(&done_name, EngineEventKind::TurnEnd);
    let (stopped, stopped_name) = named_thread(&env, "stopped").await;
    writing(&env, stopped, &stopped_name, "slow").await;
    env.engine.push(&stopped_name, EngineEventKind::UserText { text: "[Request interrupted by user]".into() });
    common::wait_for("both turns closed", async || !env.state.turn_active(done) && !env.state.turn_active(stopped)).await;
    env.engine.die(&done_name);
    power_cut(&mut env, &stopped_name).await;
    a_little().await;
    assert_eq!((lost_lines(&env, done).await, lost_lines(&env, stopped).await), (0, 0));
    assert_eq!((told(&env, done).await, told(&env, stopped).await), (0, 0));
}

#[tokio::test]
async fn a_reply_lost_long_ago_is_said_and_nothing_is_started() {
    let mut env = common::env().await;
    let (thread, name) = warm_thread(&env).await;
    writing(&env, thread, &name, "slow").await;
    let worker = env.state.workers.get(thread).unwrap().worker_id;
    sqlx::query("UPDATE workers SET last_activity = last_activity - ? WHERE id = ?").bind(cut_answer::WINDOW_MS + 1000).bind(worker).execute(&env.state.pool).await.unwrap();
    power_cut(&mut env, &name).await;
    a_little().await;
    assert_eq!((lost_lines(&env, thread).await, told(&env, thread).await), (1, 0));
}
