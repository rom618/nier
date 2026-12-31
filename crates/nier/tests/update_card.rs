mod common;
use common::Env;
use common::updates::*;
use nier::db::update_prompts as db;
use nier::services::buttons;
use nier::services::update_prompts::at_start;
use nier::services::update_prompts::file::parse;
use serde_json::{Value, json};

const VERSION: &str = env!("CARGO_PKG_VERSION");

async fn offered(ids: &[&str]) -> (Env, i64) {
    let mut env = common::env().await;
    let garden = topic(&env, "garden").await;
    later(&env, garden, "water").await;
    later(&env, garden, "prune").await;
    start(&mut env, ids.iter().map(|id| prompt(id)).collect()).await;
    offline(&env, true);
    (env, garden)
}

async fn card(env: &Env, id: &str) -> i64 {
    row(env, id).await.item_id.unwrap()
}

async fn threads(env: &Env) -> Vec<(i64, String)> {
    sqlx::query_as("SELECT th.id, th.title FROM threads th JOIN topic_roles r ON r.topic_id = th.topic_id WHERE r.role = 'update' ORDER BY th.id").fetch_all(&env.state.pool).await.unwrap()
}

#[tokio::test]
async fn an_offered_prompt_has_a_card_in_the_conversation_of_its_version() {
    let (env, _) = offered(&["sort"]).await;
    let row = row(&env, "sort").await;
    assert_eq!(threads(&env).await, [(row.thread_id.unwrap(), format!("Update {VERSION}"))]);
    let (state, blocking, body) = item(&env, row.item_id.unwrap()).await;
    assert_eq!((state.as_str(), blocking), ("open", true));
    assert_eq!(serde_json::from_str::<Value>(&body).unwrap(), json!({"verb": "update-prompt", "id": "sort"}));
    let (_, items) = env.call("GET", "/api/items", None).await;
    let shown = items.as_array().unwrap().iter().find(|i| i["id"] == row.item_id.unwrap()).unwrap();
    assert_eq!((&shown["kind"], &shown["thread_id"]), (&json!("decision"), &json!(row.thread_id)));
    assert_eq!(shown["choices"].as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap()).collect::<Vec<_>>(), ["accept", "later", "skip"]);

    let v = view(&env, "sort").await;
    assert_eq!(v["state"], "offered");
    assert_eq!((&v["title"], &v["why"], &v["found"], &v["subject"]), (&json!("Title sort"), &json!("Why sort"), &json!(2), &json!("item")));
    assert_eq!((&v["may_change"], &v["never_touches"], &v["model"], &v["effort"], &v["prompt"]), (&json!(["tasks"]), &json!("private topics"), &json!("sonnet"), &json!("low"), &json!("Do sort.\n")));
    assert_eq!((&v["thread_id"], &v["item_id"], &v["words"]), (&json!(row.thread_id), &json!(row.item_id), &Value::Null));
}

#[tokio::test]
async fn the_second_card_of_a_version_uses_the_same_conversation() {
    let (env, _) = offered(&["sort", "goals"]).await;
    let (a, b) = (row(&env, "sort").await, row(&env, "goals").await);
    assert_eq!(a.thread_id, b.thread_id);
    assert_ne!(a.item_id, b.item_id);
    assert_eq!(threads(&env).await.len(), 1);
}

#[tokio::test]
async fn a_conversation_with_messages_keeps_its_name_and_a_new_one_is_added() {
    let mut env = common::env().await;
    let garden = topic(&env, "garden").await;
    let update = nier::services::topics::ensure_update(&env.state).await.unwrap();
    let first: i64 = sqlx::query_scalar("SELECT id FROM threads WHERE topic_id = ?").bind(update).fetch_one(&env.state.pool).await.unwrap();
    sqlx::query("INSERT INTO events (thread_id, seq, ts, kind, role, body_json) VALUES (?, 1, 1, 'user_text', 'user', '{}')").bind(first).execute(&env.state.pool).await.unwrap();
    later(&env, garden, "water").await;
    start(&mut env, vec![prompt("sort")]).await;
    let threads = threads(&env).await;
    assert_eq!(threads.iter().map(|t| t.1.clone()).collect::<Vec<_>>(), ["nier-update".to_string(), format!("Update {VERSION}")]);
    assert_eq!(row(&env, "sort").await.thread_id, Some(threads[1].0));
}

#[tokio::test]
async fn a_start_after_a_stop_between_the_row_and_the_item_gives_the_card() {
    let (env, _) = offered(&["sort"]).await;
    sqlx::query("UPDATE update_prompts SET item_id = NULL, thread_id = NULL").execute(&env.state.pool).await.unwrap();
    sqlx::query("DELETE FROM items WHERE kind = 'decision'").execute(&env.state.pool).await.unwrap();
    at_start(&env.state, env.state.update_prompts).await.unwrap();
    let first = card(&env, "sort").await;
    at_start(&env.state, env.state.update_prompts).await.unwrap();
    assert_eq!(card(&env, "sort").await, first);
    set_state(&env, "sort", "later").await;
    sqlx::query("UPDATE update_prompts SET item_id = NULL").execute(&env.state.pool).await.unwrap();
    at_start(&env.state, env.state.update_prompts).await.unwrap();
    assert_eq!(item(&env, card(&env, "sort").await).await.1, false);
}

#[tokio::test]
async fn a_replaced_prompt_closes_its_card() {
    let (mut env, _) = offered(&["old"]).await;
    let old = card(&env, "old").await;
    start(&mut env, vec![prompt("old"), prompt_of("new", "tasks", "replaces: [old]\n", ITEMS)]).await;
    assert_eq!(item(&env, old).await.0, "closed");
    assert_eq!(item(&env, card(&env, "new").await).await.0, "open");
    assert_eq!(views(&env).await.iter().map(|v| v["id"].clone()).collect::<Vec<_>>(), [json!("new")]);
    assert_eq!(answer(&env, "old", "accept", None).await.0, 409);
}

#[tokio::test]
async fn every_answer_in_every_state() {
    let table: &[(&str, [Option<&str>; 4])] = &[
        ("offered", [Some("accepted"), Some("later"), Some("skipped"), None]),
        ("later", [Some("accepted"), Some("later"), Some("skipped"), None]),
        ("accepted", [None, Some("later"), Some("skipped"), None]),
        ("running", [None, None, None, Some("failed")]),
        ("failed", [Some("accepted"), None, Some("skipped"), None]),
        ("skipped", [Some("accepted"), None, None, None]),
        ("done", [None, None, None, None]),
    ];
    let (env, _) = offered(&["sort"]).await;
    for (from, cells) in table {
        for (choice, to) in ["accept", "later", "skip", "stop"].into_iter().zip(cells) {
            let card = card(&env, "sort").await;
            sqlx::query("UPDATE update_runs SET ended = 2, result = 'done' WHERE ended IS NULL").execute(&env.state.pool).await.unwrap();
            if *from == "running" {
                sqlx::query("INSERT INTO update_runs (prompt_id, thread_id, started) SELECT id, thread_id, 1 FROM update_prompts WHERE id = 'sort'").execute(&env.state.pool).await.unwrap();
            }
            sqlx::query("UPDATE items SET state = 'open', blocking = 1, closed_line = NULL, closed_by = NULL WHERE id = ?").bind(card).execute(&env.state.pool).await.unwrap();
            set_state(&env, "sort", from).await;
            let (status, v) = answer(&env, "sort", choice, None).await;
            let now = row(&env, "sort").await.state;
            match to {
                Some(to) => {
                    assert_eq!((status, now.as_str()), (200, *to), "{from} {choice} {v}");
                    assert_eq!(v["state"], *to, "{from} {choice}");
                }
                None => assert_eq!((status, now.as_str()), (409, *from), "{from} {choice} {v}"),
            }
            if let Some(to) = to {
                let (state, blocking, _) = item(&env, self::card(&env, "sort").await).await;
                match *to {
                    "accepted" | "skipped" => assert_eq!(state, "closed", "{from} {choice}"),
                    "later" => assert_eq!((state.as_str(), blocking), ("open", false), "{from} {choice}"),
                    _ => {}
                }
            }
        }
    }
}

#[tokio::test]
async fn an_unknown_prompt_and_words_too_long_are_refused() {
    let (env, _) = offered(&["sort"]).await;
    assert_eq!(answer(&env, "nowhere", "accept", None).await.0, 404);
    assert_eq!(answer(&env, "sort", "accept", Some(&"x".repeat(2001))).await.0, 400);
    assert_eq!(row(&env, "sort").await.state, "offered");
    assert_eq!(answer(&env, "sort", "accept", Some(&"é".repeat(2000))).await.0, 200);
}

#[tokio::test]
async fn words_are_kept_until_other_words_are_given() {
    let (env, _) = offered(&["sort"]).await;
    let (_, v) = answer(&env, "sort", "later", Some("  keep the garden  ")).await;
    assert_eq!(v["words"], "keep the garden");
    let (_, v) = answer(&env, "sort", "accept", None).await;
    assert_eq!(v["words"], "keep the garden");
    let (_, v) = answer(&env, "sort", "later", Some("")).await;
    assert_eq!(v["words"], Value::Null);
}

#[tokio::test]
async fn two_answers_at_once_give_one() {
    let (env, _) = offered(&["sort"]).await;
    for _ in 0..20 {
        set_state(&env, "sort", "offered").await;
        let (a, b) = tokio::join!(answer(&env, "sort", "accept", None), answer(&env, "sort", "accept", None));
        let mut statuses = [a.0, b.0];
        statuses.sort();
        assert_eq!(statuses, [200, 409], "{a:?} {b:?}");
    }
}

#[tokio::test]
async fn the_row_in_the_rail_does_what_the_card_does() {
    let (env, _) = offered(&["sort"]).await;
    let card = card(&env, "sort").await;
    let path = format!("/api/items/{card}/answer");
    let (status, v) = env.call("POST", &path, Some(json!({"choice": "later"}))).await;
    assert_eq!((status.as_u16(), &v["state"], &v["blocking"]), (200, &json!("open"), &json!(false)));
    assert_eq!(row(&env, "sort").await.state, "later");
    let (status, v) = env.call("POST", &path, Some(json!({"note": "keep the garden"}))).await;
    assert_eq!(status, 400, "{v}");
    let (status, v) = env.call("POST", &path, Some(json!({"choice": "accept", "note": "keep the garden"}))).await;
    assert_eq!((status.as_u16(), &v["state"]), (200, &json!("closed")), "{v}");
    assert_eq!(view(&env, "sort").await["words"], "keep the garden");
    assert_eq!(env.call("POST", &path, Some(json!({"choice": "skip"}))).await.0, 409);

    let (env, _) = offered(&["sort"]).await;
    let card = self::card(&env, "sort").await;
    let (status, v) = env.call("POST", &format!("/api/items/{card}/dismiss"), None).await;
    assert_eq!((status.as_u16(), &v["state"]), (200, &json!("closed")), "{v}");
    assert_eq!(row(&env, "sort").await.state, "skipped");
}

#[tokio::test]
async fn the_rows_of_a_card_are_what_the_question_finds_now() {
    let (env, garden) = offered(&["sort"]).await;
    let new = later(&env, garden, "newer").await;
    sqlx::query("UPDATE items SET created = ? WHERE id = ?").bind(i64::MAX).bind(new).execute(&env.state.pool).await.unwrap();
    let (status, rows) = env.call("GET", "/api/update-prompts/sort/rows", None).await;
    assert_eq!(status, 200, "{rows}");
    assert_eq!(rows.as_array().unwrap().iter().map(|r| (r["subject"].as_str().unwrap().to_string(), r["label"].as_str().unwrap().to_string())).collect::<Vec<_>>(), [("item".to_string(), "water".to_string()), ("item".to_string(), "prune".to_string())]);
    sqlx::query("UPDATE items SET state = 'closed' WHERE text = 'water'").execute(&env.state.pool).await.unwrap();
    assert_eq!(view(&env, "sort").await["found"], 1);
    assert_eq!(env.call("GET", "/api/update-prompts/nowhere/rows", None).await.0, 404);
}

#[tokio::test]
async fn private_topics_are_never_in_a_question() {
    let mut env = common::env().await;
    let diary = topic(&env, "diary").await;
    later(&env, diary, "secret").await;
    sqlx::query("UPDATE topics SET private = 1 WHERE id = ?").bind(diary).execute(&env.state.pool).await.unwrap();
    start(&mut env, vec![prompt("sort"), prompt_of("goals", "goals", "", "topics: {has_goal: false}")]).await;
    assert_eq!(row(&env, "sort").await.state, "unneeded");
    let (_, rows) = env.call("GET", "/api/update-prompts/goals/rows", None).await;
    assert_eq!(rows, json!([]));
}

#[test]
fn a_file_asks_only_for_what_nier_can_limit_and_undo() {
    let file = |may_change: &str, extra: &str, when: &str| {
        let text = format!("---\nid: a\ntitle: t\nwhy: w\nmodel: sonnet\neffort: low\nmay_change: [{may_change}]\nnever_touches: n\n{extra}when:\n  {when}\n---\nBody\n");
        parse("2026-01-05-a.md", leak(text)).map(|_| ())
    };
    assert!(file("tasks", "", ITEMS).is_ok());
    assert!(file("goals, topics, threads", "", "topics: {has_goal: false}").is_ok());
    for kind in ["sessions", "messages"] {
        assert!(file(kind, "", ITEMS).unwrap_err().contains(kind));
    }
    for kind in ["goals", "topics", "threads"] {
        assert!(file(kind, "", ITEMS).unwrap_err().contains("items"), "{kind}");
    }
    assert!(file("tasks", "done:\n  topics: {has_goal: false}\n", ITEMS).unwrap_err().contains("done"));
    assert!(file("tasks", "", "items: {private: true}").unwrap_err().contains("private"));
    assert!(file("goals", "", "topics: {private: true}").unwrap_err().contains("private"));
}

#[tokio::test]
async fn a_file_gone_from_the_build_keeps_its_title_and_cannot_be_accepted() {
    let (mut env, _) = offered(&["sort"]).await;
    start(&mut env, Vec::new()).await;
    let v = view(&env, "sort").await;
    assert_eq!((&v["title"], &v["state"], &v["prompt"], &v["subject"]), (&json!("Title sort"), &json!("offered"), &json!(""), &Value::Null));
    let (status, v) = answer(&env, "sort", "accept", None).await;
    assert_eq!((status, v["error"].as_str()), (409, Some("this version of Nier no longer has this update")));
    assert_eq!(answer(&env, "sort", "skip", None).await.0, 200);
}

#[tokio::test]
async fn an_agent_has_no_button_for_an_update() {
    let (env, _) = offered(&["sort"]).await;
    let thread = row(&env, "sort").await.thread_id.unwrap();
    sqlx::query("INSERT INTO workers (id, thread_id, engine, tmux_name, token_hash, state, started, last_activity) VALUES (1, ?, 'fake', 'nier-1', 'x', 'warm', 1, 1)").bind(thread).execute(&env.state.pool).await.unwrap();
    let worker = nier::db::workers::live_for_thread(&env.state.pool, thread).await.unwrap().unwrap();
    let refused = buttons::press(&env.state, &worker, "update-prompt", "accept", Some(json!({"id": "sort"}))).await;
    assert!(refused.unwrap_err().to_string().starts_with("unknown verb"));
    assert_eq!(db::all(&env.state.pool).await.unwrap()[0].state, "offered");
}

#[tokio::test]
async fn a_paired_phone_answers_a_card_like_the_computer() {
    let mut env = common::phone::phone_env().await;
    let garden = topic(&env, "garden").await;
    later(&env, garden, "water").await;
    start(&mut env, vec![prompt("sort")]).await;
    offline(&env, true);
    let cookie = common::phone::phone(&env).await;
    let headers: &[(&str, &str)] = &[("cookie", &cookie), ("host", common::phone::HOST), ("origin", common::phone::URL)];
    let call = async |method: &str, path: &str, body: Option<Value>| {
        let (status, _, v) = common::phone::send(&env, method, path, body, headers).await;
        (status.as_u16(), v)
    };
    assert_eq!(call("GET", "/api/update-prompts", None).await.0, 200);
    assert_eq!(call("GET", "/api/update-prompts/sort/rows", None).await.0, 200);
    let answer = "/api/update-prompts/sort/answer";
    let (status, v) = call("POST", answer, Some(json!({"choice": "accept", "words": "/clear"}))).await;
    assert_eq!(status, 403, "{v}");
    assert_eq!(row(&env, "sort").await.state, "offered");
    for (choice, to) in [("later", "later"), ("accept", "accepted"), ("skip", "skipped"), ("accept", "accepted")] {
        let (status, v) = call("POST", answer, Some(json!({"choice": choice, "words": "keep the garden"}))).await;
        assert_eq!((status, &v["state"]), (200, &json!(to)), "{v}");
    }
    set_state(&env, "sort", "running").await;
    sqlx::query("INSERT INTO update_runs (prompt_id, thread_id, started) SELECT id, thread_id, 1 FROM update_prompts").execute(&env.state.pool).await.unwrap();
    assert_eq!(call("POST", answer, Some(json!({"choice": "stop"}))).await.0, 200);
    set_state(&env, "sort", "offered").await;
    sqlx::query("UPDATE items SET state = 'open', blocking = 1 WHERE id = ?").bind(card(&env, "sort").await).execute(&env.state.pool).await.unwrap();
    let path = format!("/api/items/{}/answer", card(&env, "sort").await);
    assert_eq!(call("POST", &path, Some(json!({"choice": "accept"}))).await.0, 200);
    assert_eq!(row(&env, "sort").await.state, "accepted");
}

#[tokio::test]
async fn a_card_shows_the_condition_of_its_prompt() {
    let mut env = common::env().await;
    let home = topic(&env, "home").await;
    later(&env, home, "water").await;
    start(&mut env, vec![prompt_of("sort", "tasks", "condition: only with proof\n", ITEMS), prompt("plain")]).await;
    assert_eq!((view(&env, "sort").await["condition"].as_str(), view(&env, "plain").await["condition"].as_str()), (Some("only with proof"), Some("")));
}
