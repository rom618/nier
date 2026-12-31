mod common;
use common::Env;
use common::updates::*;
use nier::db::items::{self as iq, NewItem, Owner};
use nier::db::{now_ms, update_runs};
use nier::services::agent;
use nier::services::agent_keys;
use nier::services::item_wait::WaitIn;
use nier::services::peer::{Peer, SessionEnv, Verdict};
use nier::services::topic_change::{self, Change};
use nier::services::topics::InfoPatch;
use nier::services::update_prompts::run::{self, SETTLE_MS};
use nier::services::update_prompts::undo;
use nier::services::workers::token_hash;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

const RUN: &str = "agent:update:1";
const DAY: i64 = 24 * 3600 * 1000;

/// Process 41 runs in the session of the update conversation's worker, process 42 in an ordinary one.
struct Sessions;

impl SessionEnv for Sessions {
    fn worker_token(&self, pid: u32) -> Option<String> {
        Some(format!("token-{pid}"))
    }
}

struct Rig {
    env: Env,
    garden: i64,
    shed: i64,
    tasks: Vec<i64>,
    thread: i64,
    key: String,
}

async fn thread_of(env: &Env, topic: i64) -> i64 {
    sqlx::query_scalar("SELECT min(id) FROM threads WHERE topic_id = ?").bind(topic).fetch_one(&env.state.pool).await.unwrap()
}

async fn add_worker(env: &Env, thread: i64, id: i64) -> String {
    sqlx::query("INSERT INTO workers (id, thread_id, engine, tmux_name, token_hash, state, started, last_activity) VALUES (?, ?, 'fake', ?, ?, 'warm', 1, 1)")
        .bind(id)
        .bind(thread)
        .bind(format!("nier-{id}"))
        .bind(token_hash(&format!("token-{id}")))
        .execute(&env.state.pool)
        .await
        .unwrap();
    agent_keys::create_for_worker(&env.state.pool, id).await.unwrap()
}

async fn rig(prompts: &[&str]) -> Rig {
    let mut env = common::env().await;
    env.state.sessions = Arc::new(Sessions);
    let (garden, shed) = (topic(&env, "garden").await, topic(&env, "shed").await);
    let tasks = vec![later(&env, garden, "water").await, later(&env, garden, "prune").await];
    let files = prompts.iter().map(|id| if *id == "goals" { prompt_of(id, "goals", "", "topics: {has_goal: false}") } else { prompt(id) }).collect();
    start(&mut env, files).await;
    let thread = row(&env, prompts[0]).await.thread_id.unwrap();
    let key = add_worker(&env, thread, 41).await;
    Rig { env, garden, shed, tasks, thread, key }
}

impl Rig {
    async fn open_run(&self, prompt: &str) {
        set_state(&self.env, prompt, "accepted").await;
        let (subject, ids) = if prompt == "sort" { ("item", self.tasks.clone()) } else { ("topic", vec![self.garden, self.shed]) };
        update_runs::start(&self.env.state.pool, prompt, self.thread, subject, &ids, 1).await.unwrap().unwrap();
    }

    async fn call(&self, key: &str, path: &str, body: Value) -> (u16, Value) {
        let (status, v) = self.env.call_with("POST", path, Some(body), &[("authorization", &format!("Bearer {key}"))]).await;
        (status.as_u16(), v)
    }

    async fn from(&self, pid: u32, key: &str, path: &str, body: Value) -> (u16, Value) {
        let peer = Peer::fixed(Verdict::Agent { pid, pane_comm: "claude".into() });
        let (status, v) = self.env.call_from("POST", path, Some(body), &[("authorization", &format!("Bearer {key}"))], Some(peer)).await;
        (status.as_u16(), v)
    }

    async fn woken(&self, id: i64) -> Option<i64> {
        sqlx::query_scalar("SELECT woken_at FROM items WHERE id = ?").bind(id).fetch_one(&self.env.state.pool).await.unwrap()
    }

    async fn todo(&self, text: &str) -> i64 {
        let n = NewItem { kind: "later".into(), short: text.into(), text: text.into(), topic_id: Some(self.garden), owner: Owner::Agent, ..Default::default() };
        iq::insert(&self.env.state.pool, &n, 1).await.unwrap().id
    }

    async fn line(&self, id: i64) -> (String, String, String, Option<i64>) {
        sqlx::query_as("SELECT state, text, owner, not_before FROM items WHERE id = ?").bind(id).fetch_one(&self.env.state.pool).await.unwrap()
    }
}

fn past() -> Value {
    json!("2000-01-01")
}

#[tokio::test]
async fn a_task_a_run_creates_or_hands_over_wakes_no_agent_by_itself() {
    let r = rig(&["sort"]).await;
    r.open_run("sort").await;
    let body = json!({"topic": r.garden.to_string(), "kind": "later", "text": "run this", "owner": "agent", "not_before": past()});
    let (status, made) = r.call(&r.key, "/api/agent/items", body).await;
    assert_eq!(status, 200, "{made}");
    let made = made["item"]["id"].as_i64().unwrap();
    assert!(r.woken(made).await.is_some(), "a task made by a run is already woken");
    let (status, v) = r.call(&r.key, &format!("/api/agent/items/{}/owner", r.tasks[0]), json!({"owner": "agent"})).await;
    assert_eq!(status, 200, "{v}");
    let (status, v) = r.call(&r.key, &format!("/api/agent/items/{}/update", r.tasks[0]), json!({"not_before": past()})).await;
    assert_eq!(status, 200, "{v}");
    assert!(r.woken(r.tasks[0]).await.is_some());
    assert_eq!(nier::services::item_alarm::tick(&r.env.state, now_ms() + DAY).await.unwrap(), 0);
}

#[tokio::test]
async fn a_run_does_not_reschedule_a_to_do_it_did_not_count() {
    let r = rig(&["sort"]).await;
    let theirs = r.todo("sweep").await;
    r.open_run("sort").await;
    let body = json!({"topic": r.garden.to_string(), "kind": "later", "text": "sweep", "owner": "agent", "not_before": past()});
    let (status, v) = r.call(&r.key, "/api/agent/items", body).await;
    assert_eq!(status, 403, "{v}");
    assert_eq!(r.line(theirs).await.3, None);
}

#[tokio::test]
async fn undoing_a_runs_change_wakes_no_agent() {
    let mut r = rig(&["sort"]).await;
    let todo = r.todo("sweep").await;
    sqlx::query("UPDATE items SET not_before = 1000, woken_at = 1000 WHERE id = ?").bind(todo).execute(&r.env.state.pool).await.unwrap();
    r.tasks.push(todo);
    r.open_run("sort").await;
    let (status, v) = r.call(&r.key, &format!("/api/agent/items/{todo}/update"), json!({"not_before": "2028-06-01"})).await;
    assert_eq!(status, 200, "{v}");
    topic_change::undo(&r.env.state, v["id"].as_i64().unwrap(), false).await.unwrap();
    assert_eq!(r.line(todo).await.3, Some(1000));
    assert!(r.woken(todo).await.is_some());
}

#[tokio::test]
async fn the_update_worker_keeps_its_limit_with_any_key_and_other_agents_keep_their_rights() {
    let r = rig(&["sort"]).await;
    let elsewhere = later(&r.env, r.shed, "rake").await;
    let ordinary = add_worker(&r.env, thread_of(&r.env, r.garden).await, 42).await;
    let by_hand = agent_keys::create(&r.env.state.pool, "by-hand", "write").await.unwrap();
    let close = |id: i64| format!("/api/agent/items/{id}/close");
    for key in [&by_hand, &ordinary] {
        let (status, v) = r.from(41, key, &close(r.tasks[0]), json!({"dry_run": true})).await;
        assert_eq!(status, 403, "no run: {v}");
    }
    r.open_run("sort").await;
    let (status, v) = r.from(41, &ordinary, &close(elsewhere), json!({})).await;
    assert_eq!(status, 403, "{v}");
    let (status, v) = r.from(41, &by_hand, &close(r.tasks[0]), json!({})).await;
    assert_eq!(status, 200, "{v}");
    let actor: String = sqlx::query_scalar("SELECT actor FROM sort_applied ORDER BY id DESC LIMIT 1").fetch_one(&r.env.state.pool).await.unwrap();
    assert_eq!(actor, RUN);
    let (status, v) = r.from(42, &by_hand, &close(elsewhere), json!({})).await;
    assert_eq!(status, 200, "an ordinary agent with a key made by hand: {v}");
}

#[tokio::test]
async fn a_start_repairs_a_run_cut_between_its_end_and_the_card() {
    for (result, state) in [("done", "done"), ("failed", "failed")] {
        let r = rig(&["sort"]).await;
        r.open_run("sort").await;
        sqlx::query("UPDATE update_runs SET ended = 2, result = ?").bind(result).execute(&r.env.state.pool).await.unwrap();
        sqlx::query("UPDATE items SET state = 'closed' WHERE id = ?").bind(row(&r.env, "sort").await.item_id).execute(&r.env.state.pool).await.unwrap();
        run::resume(&r.env.state, now_ms()).await.unwrap();
        assert_eq!(row(&r.env, "sort").await.state, state);
        if state == "failed" {
            let card = row(&r.env, "sort").await.item_id.unwrap();
            let choices: String = sqlx::query_scalar("SELECT choices_json FROM items WHERE id = ? AND state = 'open'").bind(card).fetch_one(&r.env.state.pool).await.unwrap();
            assert!(choices.contains("Run again"), "{choices}");
        }
    }
    let r = rig(&["sort"]).await;
    set_state(&r.env, "sort", "failed").await;
    sqlx::query("UPDATE items SET state = 'closed' WHERE id = ?").bind(row(&r.env, "sort").await.item_id).execute(&r.env.state.pool).await.unwrap();
    run::resume(&r.env.state, now_ms()).await.unwrap();
    assert_eq!(item(&r.env, row(&r.env, "sort").await.item_id.unwrap()).await.0, "open");
}

async fn sent(env: &Env, thread: i64) -> Vec<String> {
    env.events(thread).await.iter().filter_map(|e| e["body"]["text"].as_str()).filter(|t| t.starts_with("Update of Nier: ")).map(str::to_string).collect()
}

async fn accept(env: &Env, thread: i64) {
    let (status, v) = answer(env, "sort", "accept", None).await;
    assert_eq!(status, 200, "{v}");
    answered(env, thread).await;
}

async fn answered(env: &Env, thread: i64) {
    env.settle(thread).await;
    env.idle(thread).await;
}

/// No worker runs any more, as after a restart of the computer.
async fn gone(env: &mut Env) {
    sqlx::query("UPDATE workers SET state = 'dead'").execute(&env.state.pool).await.unwrap();
    env.state.workers = Arc::new(nier::services::workers::Registry::default());
}

#[tokio::test]
async fn a_prompt_that_never_reached_the_agent_is_sent_again_in_full() {
    let mut env = rig_without_worker().await;
    let thread = row(&env, "sort").await.thread_id.unwrap();
    accept(&env, thread).await;
    sqlx::query("UPDATE events SET body_json = json_set(body_json, '$.delivery', 'failed') WHERE id = (SELECT checked_event FROM update_runs)").execute(&env.state.pool).await.unwrap();
    gone(&mut env).await;
    run::resume(&env.state, now_ms()).await.unwrap();
    answered(&env, thread).await;
    let messages = sent(&env, thread).await;
    assert!(messages.len() == 2 && messages[1].contains("\nDo sort.\n") && messages[1].contains("only for the 2 rows"), "{messages:?}");
}

async fn rig_without_worker() -> Env {
    let mut env = common::env().await;
    let garden = topic(&env, "garden").await;
    later(&env, garden, "water").await;
    later(&env, garden, "prune").await;
    start(&mut env, vec![prompt("sort")]).await;
    env
}

#[tokio::test]
async fn a_restart_without_network_tells_the_agent_once_it_is_back() {
    let mut env = rig_without_worker().await;
    let thread = row(&env, "sort").await.thread_id.unwrap();
    accept(&env, thread).await;
    gone(&mut env).await;
    offline(&env, true);
    run::resume(&env.state, now_ms()).await.unwrap();
    assert_eq!(sent(&env, thread).await.len(), 1);
    offline(&env, false);
    run::tick(&env.state, now_ms()).await.unwrap();
    answered(&env, thread).await;
    let messages = sent(&env, thread).await;
    assert!(messages.len() == 2 && messages[1].contains("Nier restarted"), "{messages:?}");
}

#[tokio::test]
async fn a_reminder_sent_without_its_id_kept_is_not_sent_again() {
    let env = rig_without_worker().await;
    let thread = row(&env, "sort").await.thread_id.unwrap();
    accept(&env, thread).await;
    let first: i64 = sqlx::query_scalar("SELECT checked_event FROM update_runs").fetch_one(&env.state.pool).await.unwrap();
    run::tick(&env.state, now_ms() + SETTLE_MS).await.unwrap();
    answered(&env, thread).await;
    sqlx::query("UPDATE update_runs SET checked_event = ?, tries = 0").bind(first).execute(&env.state.pool).await.unwrap();
    run::tick(&env.state, now_ms() + SETTLE_MS).await.unwrap();
    answered(&env, thread).await;
    assert_eq!(sent(&env, thread).await.len(), 2);
    let tries: i64 = sqlx::query_scalar("SELECT tries FROM update_runs").fetch_one(&env.state.pool).await.unwrap();
    assert_eq!(tries, 1);
}

#[tokio::test]
async fn a_change_and_its_line_of_the_log_are_one_write() {
    let r = rig(&["sort"]).await;
    let env = &r.env;
    let (status, t) = env.call("POST", "/api/topics", Some(json!({"name": "home", "kind": "area"}))).await;
    assert_eq!(status, 200, "{t}");
    let second = env.call("POST", "/api/topics", Some(json!({"name": "attic", "kind": "task", "parent_topic": t["id"]}))).await.1;
    let attic = second["threads"][1]["id"].as_i64().unwrap();
    agent::item_close(&env.state, r.tasks[1], None, "agent:worker-9", false).await.unwrap();
    r.open_run("sort").await;
    sqlx::query("CREATE TRIGGER no_log BEFORE INSERT ON sort_applied BEGIN SELECT RAISE(ABORT, 'no log'); END").execute(&env.state.pool).await.unwrap();
    let (task, closed) = (r.tasks[0], r.tasks[1]);
    let before = (r.line(task).await, r.line(closed).await);
    let count = async || sqlx::query_scalar::<_, i64>("SELECT count(*) FROM items").fetch_one(&env.state.pool).await.unwrap();
    let items = count().await;
    let actor = "agent:worker-9";
    assert!(agent::item_close(&env.state, task, None, actor, false).await.is_err());
    assert!(agent::item_reopen(&env.state, closed, None, actor, false).await.is_err());
    assert!(agent::item_update(&env.state, task, Some("other words"), None, &WaitIn::default(), None, actor, false).await.is_err());
    assert!(agent::item_owner(&env.state, task, Owner::Agent, None, actor, false).await.is_err());
    assert!(agent::item_create(&env.state, "garden", "later", "rake", Owner::Person, None, &WaitIn::default(), actor, false).await.is_err());
    assert!(topic_change::thread_ops::move_thread(&env.state, attic, r.shed, actor, false).await.is_err());
    assert_eq!((r.line(task).await, r.line(closed).await, count().await), (before.0, before.1, items));
    let names = async || sqlx::query_as::<_, (String, String, i64)>("SELECT (SELECT name FROM topics WHERE id = ?1), title, archived FROM threads WHERE id = ?2").bind(r.shed).bind(attic).fetch_one(&env.state.pool).await.unwrap();
    let kept = names().await;
    let home = t["id"].as_i64().unwrap();
    assert!(topic_change::apply(&env.state, r.shed, Change::Rename("barn".into()), actor, None, false).await.is_err());
    assert!(topic_change::thread_ops::rename_thread(&env.state, attic, "loft", actor, false).await.is_err());
    assert!(topic_change::apply(&env.state, home, Change::ArchiveThread { thread_id: attic, archived: true }, actor, None, false).await.is_err());
    assert_eq!(names().await, kept);
    let topic: i64 = sqlx::query_scalar("SELECT topic_id FROM threads WHERE id = ?").bind(attic).fetch_one(&env.state.pool).await.unwrap();
    assert_eq!(json!(topic), t["id"]);
}

#[tokio::test]
async fn undo_waits_while_the_run_is_checked() {
    let r = rig(&["sort"]).await;
    r.open_run("sort").await;
    agent::item_close(&r.env.state, r.tasks[0], None, RUN, false).await.unwrap();
    sqlx::query("UPDATE update_runs SET ended = 2, result = 'done'").execute(&r.env.state.pool).await.unwrap();
    set_state(&r.env, "sort", "done").await;
    let held = r.env.state.update_tick.lock().await;
    assert!(tokio::time::timeout(Duration::from_millis(500), undo::undo(&r.env.state, "sort", false)).await.is_err());
    drop(held);
    assert_eq!(undo::undo(&r.env.state, "sort", false).await.unwrap().undone.len(), 1);
}

#[tokio::test]
async fn a_goal_typed_meanwhile_is_not_overwritten() {
    let r = rig(&["goals"]).await;
    r.open_run("goals").await;
    sqlx::query("UPDATE topics SET goal = 'mine' WHERE id = ?").bind(r.garden).execute(&r.env.state.pool).await.unwrap();
    let written = agent::topic_info(&r.env.state, &r.garden.to_string(), InfoPatch { goal: Some("theirs".into()), ..Default::default() }, RUN, false).await;
    assert!(written.is_err());
    let goal: Option<String> = sqlx::query_scalar("SELECT goal FROM topics WHERE id = ?").bind(r.garden).fetch_one(&r.env.state.pool).await.unwrap();
    assert_eq!(goal.as_deref(), Some("mine"));
}

#[tokio::test]
async fn a_change_in_flight_is_refused_once_the_run_is_stopped_or_the_topic_private() {
    let r = rig(&["sort"]).await;
    r.open_run("sort").await;
    sqlx::query("UPDATE topics SET private = 1 WHERE id = ?").bind(r.garden).execute(&r.env.state.pool).await.unwrap();
    assert!(agent::item_close(&r.env.state, r.tasks[0], None, RUN, false).await.is_err(), "private");
    sqlx::query("UPDATE topics SET private = 0").execute(&r.env.state.pool).await.unwrap();
    sqlx::query("UPDATE update_runs SET ended = 2, result = 'stopped'").execute(&r.env.state.pool).await.unwrap();
    assert!(agent::item_close(&r.env.state, r.tasks[0], None, RUN, false).await.is_err(), "stopped");
    assert_eq!(r.line(r.tasks[0]).await.0, "open");
}

#[tokio::test]
async fn the_preview_judges_each_kind_of_change_of_a_topic() {
    let r = rig(&["goals"]).await;
    r.open_run("goals").await;
    let env = &r.env;
    topic_change::apply(&env.state, r.garden, Change::Rename("beds".into()), RUN, None, false).await.unwrap();
    agent::topic_info(&env.state, &r.garden.to_string(), InfoPatch { goal: Some("grow".into()), ..Default::default() }, RUN, false).await.unwrap();
    sqlx::query("UPDATE update_runs SET ended = 2, result = 'done'").execute(&env.state.pool).await.unwrap();
    set_state(env, "goals", "done").await;
    let (status, v) = env.call("PATCH", &format!("/api/topics/{}", r.garden), Some(json!({"goal": "mine"}))).await;
    assert_eq!(status, 200, "{v}");
    let preview = undo::undo(&env.state, "goals", true).await.unwrap();
    assert_eq!((preview.undone.len(), preview.refused.len()), (1, 1), "{preview:?}");
}

struct NoSessions;

impl SessionEnv for NoSessions {
    fn worker_token(&self, _pid: u32) -> Option<String> {
        None
    }

    fn reads_sessions(&self) -> bool {
        false
    }
}

#[tokio::test]
async fn where_sessions_cannot_be_read_an_agent_takes_no_other_key_during_a_run() {
    let mut r = rig(&["sort"]).await;
    r.env.state.sessions = Arc::new(NoSessions);
    let by_hand = agent_keys::create(&r.env.state.pool, "by-hand", "write").await.unwrap();
    let close = format!("/api/agent/items/{}/close", r.tasks[0]);
    let dry = || json!({"dry_run": true});
    assert_eq!(r.from(42, &by_hand, &close, dry()).await.0, 200, "no run");
    r.open_run("sort").await;
    let (status, v) = r.from(42, &by_hand, &close, dry()).await;
    assert_eq!((status, v["error"].as_str()), (403, Some("an update is running: use NIER_AGENT_KEY")));
    assert_eq!(r.from(41, &r.key, &close, dry()).await.0, 200, "a worker's key");
    assert_eq!(r.call(&by_hand, &close, dry()).await.0, 200, "the person's own shell");
}

#[derive(Default)]
struct Counted(AtomicUsize);

impl SessionEnv for Counted {
    fn worker_token(&self, _pid: u32) -> Option<String> {
        self.0.fetch_add(1, Ordering::SeqCst);
        None
    }
}

#[tokio::test]
async fn no_caller_is_looked_up_without_a_live_update_worker() {
    let mut r = rig(&["sort"]).await;
    let asked = Arc::new(Counted::default());
    r.env.state.sessions = asked.clone();
    let by_hand = agent_keys::create(&r.env.state.pool, "by-hand", "write").await.unwrap();
    let close = format!("/api/agent/items/{}/close", r.tasks[0]);
    assert_eq!(r.from(42, &by_hand, &close, json!({"dry_run": true})).await.0, 200);
    assert_eq!(asked.0.load(Ordering::SeqCst), 1);
    sqlx::query("UPDATE workers SET state = 'dead' WHERE id = 41").execute(&r.env.state.pool).await.unwrap();
    assert_eq!(r.from(42, &by_hand, &close, json!({"dry_run": true})).await.0, 200);
    assert_eq!(asked.0.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_task_a_run_closes_wakes_no_agent_waiting_on_it() {
    let r = rig(&["sort"]).await;
    let waits = async |after: &[i64]| {
        let n = NewItem { kind: "later".into(), short: "paint".into(), text: "paint".into(), topic_id: Some(r.shed), owner: Owner::Agent, ..Default::default() };
        let id = iq::insert(&r.env.state.pool, &n, 1).await.unwrap().id;
        for before in after {
            sqlx::query("INSERT INTO item_links (item_id, after_id) VALUES (?, ?)").bind(id).bind(before).execute(&r.env.state.pool).await.unwrap();
        }
        id
    };
    let (one, both) = (waits(&[r.tasks[0]]).await, waits(&[r.tasks[0], r.tasks[1]]).await);
    r.open_run("sort").await;
    let close = |id: i64| format!("/api/agent/items/{id}/close");
    let (status, first) = r.call(&r.key, &close(r.tasks[0]), json!({})).await;
    assert_eq!(status, 200, "{first}");
    assert!(r.woken(one).await.is_some());
    assert!(r.woken(both).await.is_none(), "it still waits for the other task");
    let (status, v) = r.call(&r.key, &close(r.tasks[1]), json!({})).await;
    assert_eq!(status, 200, "{v}");
    assert!(r.woken(both).await.is_some());
    assert_eq!(nier::services::item_alarm::tick(&r.env.state, now_ms() + DAY).await.unwrap(), 0);
    topic_change::undo(&r.env.state, first["id"].as_i64().unwrap(), false).await.unwrap();
    assert_eq!(r.woken(one).await, None, "it waits again");
    assert!(r.woken(both).await.is_some(), "the other close stands");
}

#[tokio::test]
async fn a_run_creates_no_task_for_the_person() {
    let r = rig(&["sort"]).await;
    r.open_run("sort").await;
    let body = json!({"topic": r.garden.to_string(), "kind": "later", "text": "read the summary", "owner": "person"});
    let (status, v) = r.call(&r.key, "/api/agent/items", body).await;
    assert_eq!(status, 403, "{v}");
}

#[tokio::test]
async fn a_goal_of_a_run_is_200_characters_at_most() {
    let r = rig(&["goals"]).await;
    r.open_run("goals").await;
    let path = format!("/api/agent/topics/{}/info", r.garden);
    let (status, v) = r.call(&r.key, &path, json!({"goal": "é".repeat(201)})).await;
    assert_eq!(status, 400, "{v}");
    let (status, v) = r.call(&r.key, &path, json!({"goal": "é".repeat(200)})).await;
    assert_eq!(status, 200, "{v}");
}

#[tokio::test]
async fn a_row_is_marked_with_the_body_the_nier_client_sends() {
    let r = rig(&["sort"]).await;
    r.open_run("sort").await;
    let kept = async || sqlx::query_scalar::<_, i64>("SELECT count(*) FROM update_reviewed").fetch_one(&r.env.state.pool).await.unwrap();
    let body = |dry: bool| json!({"subject": "item", "id": r.tasks[0], "reason": "only you can do it", "dry_run": dry});
    let (status, v) = r.call(&r.key, "/api/agent/update/reviewed", body(true)).await;
    assert_eq!((status, v["left"].as_u64(), kept().await), (200, Some(2), 0), "{v}");
    let (status, v) = r.call(&r.key, "/api/agent/update/reviewed", body(false)).await;
    assert_eq!((status, v["left"].as_u64(), kept().await), (200, Some(1), 1), "{v}");
}
