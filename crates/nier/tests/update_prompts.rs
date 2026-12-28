mod common;
use common::Env;
use nier::db::update_prompts as db;
use nier::services::agent::Owner;
use nier::services::agent_keys;
use nier::services::agent_lists::{self, ItemFilter, TopicFilter};
use nier::services::topics;
use nier::services::update_prompts::at_start;
use nier::services::update_prompts::file::{self, FILES, Kind, PromptFile, load, parse};
use nier::services::update_prompts::question::{self, ItemQuestion, Question, TopicQuestion};
use serde_json::{Value, json};

const EXAMPLE: &str = "---
id: later-sort
title: Sort the old Later tasks
why: Replies no longer create tasks by themselves. The old ones stayed.
model: opus
effort: high
may_change: [tasks]
never_touches: what only you can do, imported to-do lines, private topics
replaces: []
when:
  items: {owner: person, kind: later, state: open, imported: false, private: false, before_first_seen: true}
---
The prompt, in Markdown.
";

fn leak(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

fn prompt_with(id: &str, extra: &str, when: &str) -> PromptFile {
    let text = format!("---\nid: {id}\ntitle: Title {id}\nwhy: w\nmodel: sonnet\neffort: low\nmay_change: [tasks]\nnever_touches: n\n{extra}when:\n  {when}\n---\nBody\n");
    parse(leak(format!("2026-01-05-{id}.md")), leak(text)).unwrap()
}

fn prompt(id: &str, extra: &str) -> PromptFile {
    prompt_with(id, extra, "items: {kind: later, state: open, before_first_seen: true}")
}

fn refused(from: &str, to: &str) -> String {
    assert!(EXAMPLE.contains(from), "{from}");
    parse("2026-01-05-later-sort.md", leak(EXAMPLE.replace(from, to))).unwrap_err()
}

#[test]
fn a_full_file_is_read() {
    let file = parse("2026-01-05-later-sort.md", EXAMPLE).unwrap();
    assert_eq!((file.front.id.as_str(), file.front.model.as_str(), file.front.effort.as_str()), ("later-sort", "opus", "high"));
    assert_eq!(file.front.may_change, [Kind::Tasks]);
    assert!(file.front.replaces.is_empty() && file.front.done.is_none());
    assert_eq!(file.body, "The prompt, in Markdown.\n");
    let Question::Items(when) = &file.front.when else { panic!("{:?}", file.front.when) };
    assert_eq!((when.owner, when.kind.as_deref(), when.imported, when.private, when.before_first_seen), (Some(Owner::Person), Some("later"), Some(false), Some(false), true));
    let with_done = parse("2026-01-05-later-sort.md", leak(EXAMPLE.replace("replaces: []\n", "done:\n  topics: {has_goal: false}\n"))).unwrap();
    assert!(matches!(with_done.front.done, Some(Question::Topics(_))));
}

#[test]
fn a_file_with_a_mistake_is_refused() {
    assert!(refused("why:", "colour: red\nwhy:").contains("colour"));
    assert!(refused("may_change: [tasks]", "may_change: [files]").contains("files"));
    assert!(refused("model: opus", "model: gpt-5").contains("gpt-5"));
    assert!(refused("owner: person", "owners: person").contains("owners"));
    assert!(refused("kind: later", "kind: latr").contains("kind must be one of"));
    assert!(refused("id: later-sort", "id: other").contains("named"));
    assert!(parse("later-sort.md", EXAMPLE).unwrap_err().contains("named"));
    assert!(parse("2026-01-05-later-sort.md", "id: later-sort\n").unwrap_err().contains("front matter"));
}

#[test]
fn an_id_is_used_once() {
    let (files, errors) = load(&[("2026-02-01-later-sort.md", EXAMPLE), ("2026-01-05-later-sort.md", EXAMPLE)]);
    assert_eq!(files.iter().map(|f| f.name).collect::<Vec<_>>(), ["2026-01-05-later-sort.md"]);
    assert!(errors.len() == 1 && errors[0].contains("2026-02-01-later-sort.md"), "{errors:?}");
}

#[test]
fn every_embedded_file_parses_and_is_named_after_its_id() {
    let (files, errors) = load(FILES);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!((files.len(), file::all().len()), (FILES.len(), FILES.len()));
}

async fn topic(env: &Env, name: &str, kind: &str) -> i64 {
    let (status, t) = env.call("POST", "/api/topics", Some(json!({"name": name, "kind": kind}))).await;
    assert_eq!(status, 200, "{t}");
    t["id"].as_i64().unwrap()
}

async fn sql(env: &Env, text: &str, id: i64) {
    sqlx::query(sqlx::AssertSqlSafe(text.to_string())).bind(id).execute(&env.state.pool).await.unwrap();
}

async fn item(env: &Env, topic: Option<i64>, kind: &str, text: &str) -> i64 {
    sqlx::query_scalar("INSERT INTO items (kind, text, short, topic_id, owner, created, updated) VALUES (?1, ?2, ?2, ?3, 'person', 1, 1) RETURNING id")
        .bind(kind)
        .bind(text)
        .bind(topic)
        .fetch_one(&env.state.pool)
        .await
        .unwrap()
}

async fn item_ids(env: &Env, f: ItemFilter) -> Vec<i64> {
    agent_lists::item_list(&env.state, &f).await.unwrap().into_iter().map(|i| i.id).collect()
}

async fn topic_names(env: &Env, f: TopicFilter) -> Vec<String> {
    let mut names: Vec<String> = agent_lists::topic_list(&env.state, &f).await.unwrap().into_iter().map(|t| t.name).collect();
    names.sort();
    names
}

async fn get(env: &Env, path: &str) -> Vec<Value> {
    static KEYS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let name = format!("reader-{}", KEYS.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    let key = agent_keys::create(&env.state.pool, &name, "read").await.unwrap();
    let (status, v) = env.call_with("GET", path, None, &[("authorization", &format!("Bearer {key}"))]).await;
    assert_eq!(status, 200, "{path} {v}");
    v.as_array().unwrap().clone()
}

fn ids(rows: &[Value]) -> Vec<i64> {
    rows.iter().map(|r| r["id"].as_i64().unwrap()).collect()
}

#[tokio::test]
async fn each_item_filter_alone_and_together() {
    let env = common::env().await;
    let garden = topic(&env, "garden", "task").await;
    let diary = topic(&env, "diary", "task").await;
    sql(&env, "UPDATE topics SET private = 1 WHERE id = ?", diary).await;
    let plain = item(&env, Some(garden), "later", "water").await;
    let agents = item(&env, Some(garden), "later", "prune").await;
    sql(&env, "UPDATE items SET owner = 'agent' WHERE id = ?", agents).await;
    let check = item(&env, Some(garden), "check", "gate").await;
    let imported = item(&env, Some(garden), "later", "seeds").await;
    sql(&env, "UPDATE items SET source_file = 'todo.md', source_line = 1 WHERE id = ?", imported).await;
    let hidden = item(&env, Some(diary), "later", "secret").await;
    let loose = item(&env, None, "later", "loose").await;
    let closed = item(&env, Some(garden), "later", "done").await;
    sql(&env, "UPDATE items SET state = 'closed' WHERE id = ?", closed).await;
    let newer = item(&env, Some(garden), "later", "newer").await;
    sql(&env, "UPDATE items SET created = 5000 WHERE id = ?", newer).await;
    let open = vec![plain, agents, check, imported, hidden, loose, newer];
    assert_eq!(item_ids(&env, ItemFilter::default()).await, open);
    assert_eq!(item_ids(&env, ItemFilter { owner: Some(Owner::Agent), ..Default::default() }).await, [agents]);
    assert_eq!(item_ids(&env, ItemFilter { imported: Some(true), ..Default::default() }).await, [imported]);
    assert_eq!(item_ids(&env, ItemFilter { imported: Some(false), ..Default::default() }).await, [plain, agents, check, hidden, loose, newer]);
    assert_eq!(item_ids(&env, ItemFilter { private: Some(true), ..Default::default() }).await, [hidden]);
    assert_eq!(item_ids(&env, ItemFilter { private: Some(false), ..Default::default() }).await, [plain, agents, check, imported, loose, newer]);
    assert_eq!(item_ids(&env, ItemFilter { created_before: Some(5000), ..Default::default() }).await, [plain, agents, check, imported, hidden, loose]);
    let all = ItemFilter { state: Some("open".into()), kind: Some("later".into()), owner: Some(Owner::Person), created_before: Some(5000), imported: Some(false), private: Some(false), ..Default::default() };
    assert_eq!(item_ids(&env, all).await, [plain, loose]);
    assert_eq!(ids(&get(&env, "/api/agent/items").await), open);
    assert_eq!(ids(&get(&env, "/api/agent/items?owner=person&kind=later&imported=false&private=false&created_before=5000").await), [plain, loose]);
}

#[tokio::test]
async fn each_topic_filter_alone_and_together() {
    let env = common::env().await;
    topics::ensure_chat(&env.state).await.unwrap();
    topics::ensure_update(&env.state).await.unwrap();
    topics::general(&env.state).await.unwrap();
    topic(&env, "garden", "task").await;
    let diary = topic(&env, "diary", "task").await;
    sql(&env, "UPDATE topics SET private = 1 WHERE id = ?", diary).await;
    let home = topic(&env, "home", "area").await;
    sql(&env, "UPDATE topics SET goal = 'the house' WHERE id = ?", home).await;
    let all = ["Chat", "General", "diary", "garden", "home", "nier-update"];
    assert_eq!(topic_names(&env, TopicFilter::default()).await, all);
    assert_eq!(topic_names(&env, TopicFilter { has_goal: Some(false), ..Default::default() }).await, ["diary", "garden"]);
    assert_eq!(topic_names(&env, TopicFilter { has_goal: Some(true), ..Default::default() }).await, ["home"]);
    assert_eq!(topic_names(&env, TopicFilter { private: Some(true), ..Default::default() }).await, ["diary"]);
    assert_eq!(topic_names(&env, TopicFilter { private: Some(false), ..Default::default() }).await, ["Chat", "General", "garden", "home", "nier-update"]);
    assert_eq!(topic_names(&env, TopicFilter { has_goal: Some(false), private: Some(false), ..Default::default() }).await, ["garden"]);
    let listed = get(&env, "/api/agent/topics").await;
    assert_eq!(listed.len(), all.len());
    assert!(listed.iter().all(|t| t["private"] == (t["name"] == "diary")), "{listed:?}");
    assert_eq!(get(&env, "/api/agent/topics?has_goal=false&private=false").await.len(), 1);
}

#[tokio::test]
async fn the_address_of_a_question_gives_the_same_rows() {
    let env = common::env().await;
    let bed = topic(&env, "herb bed & pots", "task").await;
    let other = topic(&env, "garden", "task").await;
    let first = item(&env, Some(bed), "later", "water").await;
    item(&env, Some(other), "later", "prune").await;
    item(&env, Some(bed), "check", "gate").await;
    let closed = item(&env, Some(bed), "later", "done").await;
    sql(&env, "UPDATE items SET state = 'closed' WHERE id = ?", closed).await;
    let items = |state: Option<&str>| Question::Items(ItemQuestion { topic: Some("herb bed & pots".into()), state: state.map(str::to_string), kind: Some("later".into()), owner: Some(Owner::Person), imported: Some(false), private: Some(false), before_first_seen: true });
    let topics = Question::Topics(TopicQuestion { state: Some("active".into()), has_goal: Some(false), private: Some(false), ..Default::default() });
    for (q, expected) in [(items(None), vec![first]), (items(Some("closed")), vec![closed]), (topics, vec![bed, other])] {
        let mut rows: Vec<i64> = question::rows(&env.state, &q, 100).await.unwrap().into_iter().map(|r| r.id).collect();
        let url = question::url(&q, 100);
        let mut served = ids(&get(&env, &url).await);
        rows.sort();
        served.sort();
        assert_eq!((&rows, &served), (&expected, &expected), "{url}");
    }
}

async fn states(env: &Env) -> Vec<(String, String, i64)> {
    let mut rows: Vec<(String, String, i64)> = db::all(&env.state.pool).await.unwrap().into_iter().map(|r| (r.id, r.state, r.found)).collect();
    rows.sort();
    rows
}

fn row(id: &str, state: &str, found: i64) -> (String, String, i64) {
    (id.into(), state.into(), found)
}

#[tokio::test]
async fn nier_update_is_made_by_the_first_prompt_that_concerns_this_computer_and_then_stays() {
    let env = common::env().await;
    topics::ensure_chat(&env.state).await.unwrap();
    at_start(&env.state, file::all()).await.unwrap();
    at_start(&env.state, &[prompt("idle", "")]).await.unwrap();
    assert_eq!(topic_names(&env, TopicFilter::default()).await, ["Chat"]);
    item(&env, None, "later", "water").await;
    at_start(&env.state, &[prompt("sort", "")]).await.unwrap();
    assert_eq!(topic_names(&env, TopicFilter::default()).await, ["Chat", "nier-update"]);
    sqlx::query("UPDATE update_prompts SET state = 'skipped' WHERE id = 'sort'").execute(&env.state.pool).await.unwrap();
    at_start(&env.state, &[prompt("sort", "")]).await.unwrap();
    assert_eq!(topic_names(&env, TopicFilter::default()).await, ["Chat", "nier-update"]);
}

#[tokio::test]
async fn a_prompt_with_work_is_offered_once() {
    let env = common::env().await;
    let garden = topic(&env, "garden", "task").await;
    item(&env, Some(garden), "later", "water").await;
    item(&env, Some(garden), "later", "prune").await;
    let files = [prompt("sort", "")];
    at_start(&env.state, &files).await.unwrap();
    let seen = db::all(&env.state.pool).await.unwrap()[0].seen;
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    at_start(&env.state, &files).await.unwrap();
    assert_eq!(states(&env).await, [row("sort", "offered", 2)]);
    assert_eq!(db::all(&env.state.pool).await.unwrap()[0].seen, seen);
}

#[tokio::test]
async fn a_prompt_with_nothing_to_do_is_never_offered() {
    let env = common::env().await;
    let files = [prompt("sort", "")];
    at_start(&env.state, &files).await.unwrap();
    assert_eq!(states(&env).await, [row("sort", "unneeded", 0)]);
    let garden = topic(&env, "garden", "task").await;
    item(&env, Some(garden), "later", "water").await;
    at_start(&env.state, &files).await.unwrap();
    assert_eq!(states(&env).await, [row("sort", "unneeded", 0)]);
}

#[tokio::test]
async fn a_replaced_prompt_never_seen_is_not_offered() {
    let env = common::env().await;
    item(&env, None, "later", "water").await;
    at_start(&env.state, &[prompt("old", ""), prompt("new", "replaces: [old]\n")]).await.unwrap();
    assert_eq!(states(&env).await, [row("new", "offered", 1)]);
}

#[tokio::test]
async fn a_replaced_prompt_that_waits_is_closed() {
    for waiting in ["offered", "later"] {
        let env = common::env().await;
        item(&env, None, "later", "water").await;
        at_start(&env.state, &[prompt("old", "")]).await.unwrap();
        let card = item(&env, None, "decision", "the card").await;
        sql(&env, "UPDATE update_prompts SET item_id = ? WHERE id = 'old'", card).await;
        sqlx::query("UPDATE update_prompts SET state = ? WHERE id = 'old'").bind(waiting).execute(&env.state.pool).await.unwrap();
        at_start(&env.state, &[prompt("new", "replaces: [old]\n")]).await.unwrap();
        assert_eq!(states(&env).await, [row("new", "offered", 1), row("old", "replaced", 1)], "{waiting}");
        let closed: (String, Option<String>) = sqlx::query_as("SELECT state, closed_line FROM items WHERE id = ?").bind(card).fetch_one(&env.state.pool).await.unwrap();
        assert_eq!(closed, ("closed".to_string(), Some("replaced by Title new".to_string())), "{waiting}");
    }
}

#[tokio::test]
async fn a_replaced_prompt_that_runs_is_left_to_finish() {
    let env = common::env().await;
    item(&env, None, "later", "water").await;
    at_start(&env.state, &[prompt("old", "")]).await.unwrap();
    sqlx::query("UPDATE update_prompts SET state = 'running' WHERE id = 'old'").execute(&env.state.pool).await.unwrap();
    at_start(&env.state, &[prompt("new", "replaces: [old]\n")]).await.unwrap();
    assert_eq!(states(&env).await, [row("new", "offered", 1), row("old", "running", 1)]);
}

#[tokio::test]
async fn a_question_that_fails_is_asked_again_at_the_next_start() {
    let env = common::env().await;
    let files = [prompt_with("sort", "", "items: {topic: nowhere}"), prompt("other", "")];
    at_start(&env.state, &files).await.unwrap();
    assert_eq!(states(&env).await, [row("other", "unneeded", 0)]);
    let nowhere = topic(&env, "nowhere", "task").await;
    item(&env, Some(nowhere), "later", "water").await;
    at_start(&env.state, &files).await.unwrap();
    assert_eq!(states(&env).await, [row("other", "unneeded", 0), row("sort", "offered", 1)]);
}
