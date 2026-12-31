mod common;
use common::Env;
use common::updates::*;
use nier::services::agent::{self, Owner};
use nier::services::agent_keys;
use nier::services::item_wait::WaitIn;
use serde_json::{Value, json};

const RUN: &str = "agent:update:1";

async fn post(env: &Env, path: &str, body: Value) -> (u16, Value) {
    let (status, v) = env.call("POST", path, Some(body)).await;
    (status.as_u16(), v)
}

async fn as_agent(env: &Env, path: &str, body: Value) -> (u16, Value) {
    let token = match agent_keys::create(&env.state.pool, "writer", "write").await {
        Ok(token) => token,
        Err(_) => {
            agent_keys::revoke(&env.state.pool, "writer").await.unwrap();
            agent_keys::create(&env.state.pool, "writer", "write").await.unwrap()
        }
    };
    let (status, v) = env.call_with("POST", path, Some(body), &[("authorization", &format!("Bearer {token}"))]).await;
    (status.as_u16(), v)
}

async fn info(env: &Env, topic: i64) -> (Option<String>, Option<String>) {
    sqlx::query_as("SELECT goal, notes FROM topics WHERE id = ?").bind(topic).fetch_one(&env.state.pool).await.unwrap()
}

async fn logged(env: &Env) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM sort_applied WHERE action = 'topic_info'").fetch_one(&env.state.pool).await.unwrap()
}

#[tokio::test]
async fn a_goal_is_logged_and_undone() {
    let env = common::env().await;
    let garden = topic(&env, "garden").await;
    let (status, out) = as_agent(&env, &format!("/api/agent/topics/{garden}/info"), json!({"goal": "grow food", "notes": "north bed"})).await;
    assert_eq!((status, &out["changed"]), (200, &json!(true)), "{out}");
    let id = out["id"].as_i64().unwrap();
    assert!(out["hint"].as_str().unwrap().contains(&format!("/api/agent/undo/{id}")));
    let (status, again) = as_agent(&env, &format!("/api/agent/topics/{garden}/info"), json!({"goal": "grow food"})).await;
    assert_eq!((status, &again["changed"], &again["id"]), (200, &json!(false), &Value::Null), "{again}");
    assert_eq!(logged(&env).await, 1);
    let (status, undone) = as_agent(&env, &format!("/api/agent/undo/{id}"), json!({"dry_run": false})).await;
    assert_eq!(status, 200, "{undone}");
    assert_eq!(info(&env, garden).await, (None, None));
}

#[tokio::test]
async fn a_goal_changed_since_is_left_and_a_rename_does_not_block() {
    let env = common::env().await;
    let garden = topic(&env, "garden").await;
    let path = format!("/api/agent/topics/{garden}/info");
    let first = as_agent(&env, &path, json!({"goal": "grow food"})).await.1["id"].as_i64().unwrap();
    let renamed = as_agent(&env, &format!("/api/agent/topics/{garden}/rename"), json!({"name": "beds", "dry_run": false})).await;
    assert_eq!(renamed.0, 200, "{}", renamed.1);
    let preview = as_agent(&env, &format!("/api/agent/undo/{first}"), json!({})).await;
    assert_eq!(preview.0, 200, "{}", preview.1);
    let (status, person) = env.call("PATCH", &format!("/api/topics/{garden}"), Some(json!({"goal": "grow flowers"}))).await;
    assert_eq!(status, 200, "{person}");
    let (status, v) = as_agent(&env, &format!("/api/agent/undo/{first}"), json!({"dry_run": false})).await;
    assert_eq!((status, v["error"].as_str()), (409, Some("the goal of beds was changed since; undo refused")));
    assert_eq!(info(&env, garden).await.0.as_deref(), Some("grow flowers"));
}

struct Run {
    env: Env,
    garden: i64,
    tasks: Vec<i64>,
}

async fn snapshot(env: &Env) -> Vec<(i64, String, String, String, Option<i64>)> {
    sqlx::query_as("SELECT id, state, text, owner, topic_id FROM items WHERE kind = 'later' ORDER BY id").fetch_all(&env.state.pool).await.unwrap()
}

/// Five tasks and a finished run of the prompt "sort": 3 closes, 1 handed over, 1 reworded, 1 added, and the goal of the topic.
async fn finished_run() -> Run {
    let mut env = common::env().await;
    let garden = topic(&env, "garden").await;
    let mut tasks = Vec::new();
    for text in ["water", "prune", "weed", "seed", "mow"] {
        tasks.push(later(&env, garden, text).await);
    }
    start(&mut env, vec![prompt("sort")]).await;
    let thread = row(&env, "sort").await.thread_id.unwrap();
    sqlx::query("INSERT INTO update_runs (id, prompt_id, thread_id, started) VALUES (1, 'sort', ?, 1)").bind(thread).execute(&env.state.pool).await.unwrap();
    set_state(&env, "sort", "done").await;
    for id in &tasks[..3] {
        agent::item_close(&env.state, *id, None, RUN, false).await.unwrap();
    }
    agent::item_owner(&env.state, tasks[3], Owner::Agent, Some(thread), RUN, false).await.err();
    agent::item_update(&env.state, tasks[4], Some("mow the lawn"), None, &WaitIn::default(), None, RUN, false).await.unwrap();
    agent::item_update(&env.state, tasks[4], Some("mow the whole lawn"), None, &WaitIn::default(), None, RUN, false).await.unwrap();
    agent::item_create(&env.state, "garden", "later", "rake", Owner::Person, None, &WaitIn::default(), RUN, false).await.unwrap();
    agent::topic_info(&env.state, "garden", nier::services::topics::InfoPatch { goal: Some("grow food".into()), ..Default::default() }, RUN, false).await.unwrap();
    sqlx::query("UPDATE update_runs SET ended = 2, result = 'done'").execute(&env.state.pool).await.unwrap();
    Run { env, garden, tasks }
}

fn counts(v: &Value) -> Vec<(String, i64)> {
    let mut out: Vec<(String, i64)> = v.as_array().unwrap().iter().map(|c| (c["action"].as_str().unwrap().to_string(), c["count"].as_i64().unwrap())).collect();
    out.sort();
    out
}

#[tokio::test]
async fn the_list_of_changes_names_each_task_without_its_number() {
    let run = finished_run().await;
    agent::item_owner(&run.env.state, run.tasks[3], Owner::Agent, None, RUN, false).await.unwrap();
    let (_, changes) = run.env.call("GET", "/api/update-prompts/sort/changes", None).await;
    let lines: Vec<&str> = changes.as_array().unwrap().iter().map(|c| c["summary"].as_str().unwrap()).collect();
    for line in ["Closed: water", "Closed: prune", "Closed: weed", "Given to the agent: seed"] {
        assert!(lines.contains(&line), "{line}: {lines:?}");
    }
}

#[tokio::test]
async fn one_undo_puts_every_change_of_a_prompt_back() {
    let run = finished_run().await;
    let env = &run.env;
    agent::item_create(&env.state, "garden", "later", "outside the run", Owner::Person, None, &WaitIn::default(), "agent:worker-9", false).await.unwrap();
    let (_, changes) = env.call("GET", "/api/update-prompts/sort/changes", None).await;
    let n = changes.as_array().unwrap().len();
    assert!(changes[0]["summary"].as_str().unwrap().contains("goal"), "newest first: {changes}");
    let v = view(env, "sort").await;
    assert_eq!((&v["run"]["standing"], &v["run"]["undone"], &v["run"]["result"]), (&json!(n), &Value::Null, &json!("done")));

    let (status, preview) = post(env, "/api/update-prompts/sort/undo", json!({"dry_run": true})).await;
    assert_eq!((status, preview["undone"].as_array().unwrap().len(), &preview["refused"]), (200, n, &json!([])), "{preview}");
    assert_eq!(logged(env).await, 1);
    assert_eq!(view(env, "sort").await["run"]["standing"], n);

    let (status, out) = post(env, "/api/update-prompts/sort/undo", json!({"dry_run": false})).await;
    assert_eq!((status, out["undone"].as_array().unwrap().len(), &out["refused"]), (200, n, &json!([])), "{out}");
    assert_eq!(counts(&out["changes"]), counts(&v["run"]["changes"]));
    let after = snapshot(env).await;
    for (i, id) in run.tasks.iter().enumerate() {
        let text = ["water", "prune", "weed", "seed", "mow"][i];
        assert_eq!(after.iter().find(|r| r.0 == *id).unwrap(), &(*id, "open".into(), text.into(), "person".into(), Some(run.garden)));
    }
    assert_eq!(after.iter().find(|r| r.2 == "rake").unwrap().1, "dismissed");
    assert_eq!(after.iter().find(|r| r.2 == "outside the run").unwrap().1, "open");
    assert_eq!(info(env, run.garden).await.0, None);
    let v = view(env, "sort").await;
    assert_eq!((&v["state"], &v["run"]["standing"]), (&json!("undone"), &json!(0)));
    assert!(v["run"]["undone"].is_i64());
    assert_eq!(row(env, "sort").await.state, "skipped");
    assert_eq!(post(env, "/api/update-prompts/sort/undo", json!({"dry_run": false})).await.0, 409);
}

#[tokio::test]
async fn what_was_changed_since_is_named_and_a_second_undo_finishes() {
    let run = finished_run().await;
    let env = &run.env;
    let mowed = run.tasks[4];
    sqlx::query("UPDATE items SET text = 'mine' WHERE id = ?").bind(mowed).execute(&env.state.pool).await.unwrap();
    let (_, preview) = post(env, "/api/update-prompts/sort/undo", json!({})).await;
    assert_eq!(preview["refused"].as_array().unwrap().len(), 1, "{preview}");
    let (status, out) = post(env, "/api/update-prompts/sort/undo", json!({"dry_run": false})).await;
    assert_eq!(status, 200, "{out}");
    assert_eq!(out["refused"].as_array().unwrap().len(), 1, "{out}");
    assert_eq!(out["refused"][0]["what"], "mow the whole lawn");
    assert_eq!((&out["refused"][0]["by"], &out["refused"][0]["why"]), (&json!("unknown"), &json!(format!("item {mowed} changed since"))), "{out}");
    let v = view(env, "sort").await;
    assert_eq!((&v["state"], &v["run"]["standing"], &v["run"]["undone"]), (&json!("done"), &json!(2), &Value::Null));
    assert_eq!(snapshot(env).await.iter().filter(|r| r.1 == "closed").count(), 0);

    sqlx::query("UPDATE items SET text = 'mow the whole lawn' WHERE id = ?").bind(mowed).execute(&env.state.pool).await.unwrap();
    let (status, out) = post(env, "/api/update-prompts/sort/undo", json!({"dry_run": false})).await;
    assert_eq!((status, out["undone"].as_array().unwrap().len(), &out["refused"]), (200, 2, &json!([])), "{out}");
    assert_eq!(view(env, "sort").await["state"], "undone");
}

#[tokio::test]
async fn a_run_still_open_is_not_undone() {
    let run = finished_run().await;
    sqlx::query("UPDATE update_runs SET ended = NULL, result = NULL").execute(&run.env.state.pool).await.unwrap();
    assert_eq!(post(&run.env, "/api/update-prompts/sort/undo", json!({"dry_run": false})).await.0, 409);
    assert_eq!(post(&run.env, "/api/update-prompts/nowhere/undo", json!({"dry_run": false})).await.0, 404);
}

#[tokio::test]
async fn a_refusal_says_who_changed_it_when_that_can_be_told() {
    let run = finished_run().await;
    let env = &run.env;
    let dismissed = post(env, &format!("/api/items/{}/dismiss", run.tasks[4]), json!({})).await;
    assert_eq!(dismissed.0, 200, "{}", dismissed.1);
    agent::item_reopen(&env.state, run.tasks[0], None, "agent:worker-9", false).await.unwrap();
    let (status, goal) = env.call("PATCH", &format!("/api/topics/{}", run.garden), Some(json!({"goal": "mine"}))).await;
    assert_eq!(status, 200, "{goal}");
    sqlx::query("UPDATE items SET state = 'closed', closed_by = 'agent' WHERE short = 'rake'").execute(&env.state.pool).await.unwrap();
    let (_, preview) = post(env, "/api/update-prompts/sort/undo", json!({})).await;
    let mut who: Vec<(String, String)> = preview["refused"].as_array().unwrap().iter().map(|r| (r["what"].as_str().unwrap().to_string(), r["by"].as_str().unwrap().to_string())).collect();
    who.sort();
    assert_eq!(who, [("garden", "you"), ("mow the whole lawn", "you"), ("rake", "agent"), ("water", "agent")].map(|(w, b)| (w.to_string(), b.to_string())), "{preview}");
}
