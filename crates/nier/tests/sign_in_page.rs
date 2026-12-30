mod common;
use nier::db::{limits, now_ms};
use serde_json::{Value, json};

const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;
const WEEK: i64 = 7 * DAY;

struct Fx {
    env: common::Env,
    today: i64,
    yesterday: i64,
    now: i64,
    seq: std::cell::Cell<i64>,
}

async fn fx() -> Fx {
    let env = common::env_with(|c| c.usage = nier::config::UsageConfig::None).await;
    let now = now_ms();
    let today = nier::db::item_wake::local_midnights(&env.state.pool, now, 1).await.unwrap()[0];
    Fx { env, today, yesterday: today - 12 * HOUR, now, seq: std::cell::Cell::new(100) }
}

impl Fx {
    async fn answered(&self, thread: i64, ts: i64, model: &str, output: i64) {
        self.seq.set(self.seq.get() + 1);
        let body = json!({"model": model, "input": 0, "cache_write": 0, "cache_read": 0, "output": output, "session_id": format!("s{thread}")});
        sqlx::query("INSERT INTO events (thread_id, seq, ts, kind, role, body_json, internal) VALUES (?, ?, ?, 'usage', 'assistant', ?, 1)").bind(thread).bind(self.seq.get()).bind(ts).bind(body.to_string()).execute(&self.env.state.pool).await.unwrap();
    }

    /// The tokens read from a session file: `thread` None is a terminal session no topic holds.
    async fn from_file(&self, id: i64, thread: Option<i64>, agent: &str, ts: i64, output: i64) {
        let (origin, state) = if thread.is_some() { ("nier", "linked") } else { ("terminal", "unsorted") };
        sqlx::query("INSERT INTO transcripts (id, engine, session_id, agent_id, path, origin, state, topic_id, thread_id, started, scanned) VALUES (?, 'claude-code', ?, ?, '', ?, ?, (SELECT topic_id FROM threads WHERE id = ?), ?, 0, 0)")
            .bind(id).bind(format!("file{id}")).bind(agent).bind(origin).bind(state).bind(thread).bind(thread).execute(&self.env.state.pool).await.unwrap();
        sqlx::query("INSERT INTO file_usage (transcript_id, slot, model, input, cache_write, cache_read, output) VALUES (?, ?, 'claude-opus-5-5', 0, 0, 0, ?)").bind(id).bind(ts - ts % 600_000).bind(output).execute(&self.env.state.pool).await.unwrap();
    }

    async fn read(&self, engine: &str, end: i64, used: f64, at: i64) {
        limits::step(&self.env.state.pool, engine, end, used, at).await.unwrap();
    }

    async fn group(&self, key: &str) -> Value {
        let (s, v) = self.env.call("GET", "/api/stats", None).await;
        assert_eq!(s, 200, "{v}");
        v["page"]["groups"].as_array().unwrap().iter().find(|g| g["key"] == key).unwrap_or_else(|| panic!("no {key}: {v}")).clone()
    }

    /// What 1% of a week costs this month with a plan of 100.
    async fn rate(&self) -> f64 {
        let (s, v) = self.env.call("PUT", "/api/plan-prices/claude", Some(json!({"price": 100, "currency": "$"}))).await;
        assert_eq!(s, 200, "{v}");
        100.0 / (100.0 * nier::db::plan_prices::days_in_month(&self.env.state.pool, self.now).await.unwrap() as f64 / 7.0)
    }
}

fn near(value: &Value, expected: f64) -> bool {
    value.as_f64().is_some_and(|v| (v - expected).abs() < 1e-9)
}

fn names(list: &Value) -> Vec<(&str, f64)> {
    list.as_array().unwrap().iter().map(|t| (t["name"].as_str().unwrap(), (t["pct"].as_f64().unwrap() * 1000.0).round() / 1000.0)).collect()
}

/// garden and atlas worked yesterday, atlas mostly through a sub-agent; a terminal session worked today.
async fn a_week(f: &Fx) -> i64 {
    let (garden, atlas) = (f.env.new_thread("garden").await, f.env.new_thread("atlas").await);
    let end = f.now + 3 * DAY;
    f.answered(garden, f.yesterday, "claude-opus-5-5", 100).await;
    f.answered(atlas, f.yesterday, "claude-opus-5-5", 100).await;
    f.from_file(1, Some(atlas), "a1", f.yesterday, 200).await;
    f.read("claude", end, 8.0, f.yesterday + HOUR).await;
    f.from_file(2, None, "", f.today, 100).await;
    f.read("claude", end, 10.0, f.now).await;
    atlas
}

#[tokio::test]
async fn a_sub_agent_nier_started_is_the_work_of_its_topic() {
    use nier::db::agent_runs as runs;
    use nier::engine::{EngineEvent, EngineEventKind};
    let f = fx().await;
    let (garden, atlas) = (f.env.new_thread("garden").await, f.env.new_thread("atlas").await);
    f.answered(garden, f.yesterday, "claude-opus-5-5", 100).await;
    let pool = &f.env.state.pool;
    let asked = runs::NewRun { thread_id: atlas, parent_run: None, depth: 1, engine: "claude-code".into(), model: "opus".into(), effort: None, title: "look".into(), prompt: "look".into(), cwd: "/".into(), access: "read".into(), network: false, agreed_words: None, queued: false };
    let run = runs::insert(pool, &asked, f.yesterday).await.unwrap();
    let kind = EngineEventKind::Usage { model: "claude-opus-5-5".into(), input: 0, cache_write: 0, cache_read: 0, output: 300, message_id: "m1".into() };
    runs::append(pool, run, &EngineEvent { uuid: Some("u1".into()), ts: Some(f.yesterday), kind }, f.yesterday).await.unwrap();
    f.read("claude", f.now + 3 * DAY, 8.0, f.yesterday + HOUR).await;
    let g = f.group("claude").await;
    assert_eq!(names(&g["topics"]), [("atlas", 6.0), ("garden", 2.0)]);
}

#[tokio::test]
async fn a_subscription_shares_the_engine_s_week_by_topic_and_prices_it_from_the_typed_plan() {
    let f = fx().await;
    a_week(&f).await;
    let rate = f.rate().await;
    let g = f.group("claude").await;
    assert_eq!((g["about"].as_str(), g["warms"].as_bool(), g["currency"].as_str()), (Some("topics"), Some(false), Some("$")), "{g}");
    assert!(g.get("tokens").is_none() && near(&g["total_pct"], 10.0) && near(&g["total_eur"], 10.0 * rate) && near(&g["warm_eur"], 0.0), "{g}");
    assert!(near(&g["accounts"][0]["week_pct"], 10.0) && near(&g["accounts"][0]["week_eur"], 10.0 * rate), "{g}");
    assert_eq!(names(&g["topics"]), [("atlas", 6.0), ("garden", 2.0)]);
    assert!(near(&g["topics"][0]["eur"], 6.0 * rate) && g["topics"][0]["models"][0]["model"] == "opus", "{g}");
    assert!(near(&g["outside"][0]["pct"], 2.0) && g["outside"][0]["label"] == "Outside Nier", "{g}");
    assert!(g["days"][0]["pct"].is_null() && g["days"][0]["eur"].is_null(), "before the first week ever read: {g}");
    assert!(near(&g["days"][5]["pct"], 8.0) && near(&g["days"][6]["pct"], 2.0), "{g}");
    assert_eq!(names(&g["days"][5]["topics"]), [("atlas", 6.0), ("garden", 2.0)]);
}

#[tokio::test]
async fn without_a_typed_price_no_money_is_shown() {
    let f = fx().await;
    a_week(&f).await;
    let g = f.group("claude").await;
    assert!(near(&g["total_pct"], 10.0), "{g}");
    for figure in [&g["currency"], &g["total_eur"], &g["warm_eur"], &g["accounts"][0]["week_eur"], &g["topics"][0]["eur"], &g["topics"][0]["warm_eur"], &g["days"][6]["eur"]] {
        assert!(figure.is_null(), "{g}");
    }
}

#[tokio::test]
async fn a_model_of_unknown_price_gives_no_figure_to_the_topics_it_shares_a_reading_with() {
    let f = fx().await;
    let (garden, atlas, kiosk) = (f.env.new_thread("garden").await, f.env.new_thread("atlas").await, f.env.new_thread("kiosk").await);
    let end = f.now + 3 * DAY;
    f.answered(garden, f.yesterday, "claude-nova-1", 100).await;
    f.answered(atlas, f.yesterday, "claude-opus-5-5", 100).await;
    f.read("claude", end, 8.0, f.yesterday + HOUR).await;
    f.answered(kiosk, f.today, "claude-opus-5-5", 100).await;
    f.read("claude", end, 9.0, f.now).await;
    f.rate().await;
    let g = f.group("claude").await;
    assert!(near(&g["total_pct"], 9.0) && near(&g["days"][5]["pct"], 8.0), "the engine's own totals stand: {g}");
    let topics: Vec<_> = g["topics"].as_array().unwrap().iter().map(|t| (t["name"].as_str().unwrap(), t["pct"].as_f64(), t["eur"].is_null())).collect();
    assert_eq!(topics[0], ("kiosk", Some(1.0), false));
    assert!(topics[1..].iter().all(|t| t.1.is_none() && t.2) && topics.len() == 3, "{g}");
}

#[tokio::test]
async fn a_reset_ends_one_week_and_starts_the_next_and_the_topics_start_at_the_reset() {
    let f = fx().await;
    let (garden, atlas) = (f.env.new_thread("garden").await, f.env.new_thread("atlas").await);
    let end = f.today - HOUR;
    f.answered(garden, f.yesterday, "claude-opus-5-5", 100).await;
    f.read("claude", end, 40.0, f.yesterday + HOUR).await;
    f.answered(atlas, f.today, "claude-opus-5-5", 100).await;
    f.read("claude", end + WEEK, 3.0, f.now).await;
    let g = f.group("claude").await;
    assert_eq!(g["accounts"].as_array().unwrap().len(), 1);
    assert!(near(&g["days"][5]["pct"], 40.0) && near(&g["days"][6]["pct"], 3.0) && near(&g["total_pct"], 3.0), "{g}");
    assert_eq!(names(&g["topics"]), [("atlas", 3.0)]);
}

#[tokio::test]
async fn two_sign_ins_in_one_week_give_two_limit_lines() {
    let f = fx().await;
    let garden = f.env.new_thread("garden").await;
    let end = f.now + 3 * DAY;
    f.answered(garden, f.yesterday, "claude-opus-5-5", 100).await;
    f.read("claude", end, 8.0, f.yesterday + HOUR).await;
    f.read("claude", end + DAY, 30.0, f.yesterday + 2 * HOUR).await;
    f.answered(garden, f.today, "claude-opus-5-5", 100).await;
    f.read("claude", end + DAY, 32.0, f.now).await;
    let g = f.group("claude").await;
    let weeks: Vec<_> = g["accounts"].as_array().unwrap().iter().map(|a| a["week_pct"].as_f64().unwrap()).collect();
    assert_eq!(weeks, [8.0, 32.0]);
    assert!(near(&g["total_pct"], 10.0), "what the second showed when first read is nobody's here: {g}");
}

#[tokio::test]
async fn a_terminal_session_moves_to_its_topic_once_linked_past_days_included() {
    let f = fx().await;
    let garden = f.env.new_thread("garden").await;
    let end = f.now + 3 * DAY;
    f.from_file(1, None, "", f.yesterday, 100).await;
    f.read("claude", end, 8.0, f.yesterday + HOUR).await;
    let g = f.group("claude").await;
    assert!(g["topics"].as_array().unwrap().is_empty() && near(&g["outside"][0]["pct"], 8.0), "{g}");
    sqlx::query("UPDATE transcripts SET state = 'linked', thread_id = ?, topic_id = (SELECT topic_id FROM threads WHERE id = ?) WHERE id = 1").bind(garden).bind(garden).execute(&f.env.state.pool).await.unwrap();
    let g = f.group("claude").await;
    assert_eq!((names(&g["topics"]), names(&g["days"][5]["topics"]), g["outside"].as_array().unwrap().len()), (vec![("garden", 8.0)], vec![("garden", 8.0)], 0));
}

#[tokio::test]
async fn openai_s_meter_gives_its_own_tab_and_an_engine_without_one_keeps_its_tokens() {
    let f = fx().await;
    let (garden, atlas) = (f.env.new_thread("garden").await, f.env.new_thread("atlas").await);
    for (thread, engine) in [(garden, "codex"), (atlas, "pi")] {
        sqlx::query("INSERT INTO workers (thread_id, engine, session_id, tmux_name, token_hash, state, started, last_activity) VALUES (?, ?, ?, 'x', ?, 'dead', 0, 0)").bind(thread).bind(engine).bind(format!("s{thread}")).bind(engine).execute(&f.env.state.pool).await.unwrap();
        f.answered(thread, f.today, "gpt-6-astra", 100).await;
    }
    f.read("codex", f.now + 3 * DAY, 4.0, f.now).await;
    let g = f.group("codex").await;
    assert_eq!((g["about"].as_str(), names(&g["topics"])), (Some("topics"), vec![("garden", 4.0)]), "{g}");
    let pi = f.group("pi").await;
    assert!(pi.get("about").is_none() && pi["tokens"] == 100, "{pi}");
}

async fn cost(f: &Fx, thread: i64) -> String {
    let (s, v) = f.env.call("POST", &format!("/api/threads/{thread}/command"), Some(json!({"name": "cost"}))).await;
    assert_eq!(s, 200, "{v}");
    v["note"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn cost_gives_a_subscription_s_share_and_its_money_once_a_price_is_typed() {
    let f = fx().await;
    let atlas = a_week(&f).await;
    let said = cost(&f, atlas).await;
    assert!(said.starts_with("This topic cost about 6.0% of an account over the last ") && said.ends_with(" days"), "{said}");
    let days: i64 = said.split_whitespace().rev().nth(1).unwrap().parse().unwrap();
    assert!((4..=5).contains(&days), "the week first read started 4 days ago: {said}");
    let rate = f.rate().await;
    assert!(cost(&f, atlas).await.starts_with(&format!("This topic cost about 6.0% of an account, ${:.2} over", 6.0 * rate)));
}

#[tokio::test]
async fn cost_gives_an_api_key_s_money_and_says_when_a_price_is_not_known() {
    let f = fx().await;
    let (garden, atlas) = (f.env.new_thread("garden").await, f.env.new_thread("atlas").await);
    nier::db::engine_costs::add(&f.env.state.pool, garden, "s1", 2.75, f.now).await.unwrap();
    assert!(cost(&f, garden).await.starts_with("This topic cost about $2.75 over the last "));
    f.answered(atlas, f.today, "claude-nova-1", 100).await;
    f.read("claude", f.now + 3 * DAY, 4.0, f.now).await;
    assert!(cost(&f, atlas).await.starts_with("This topic cost a share of an account that is not known (price not known for a model it ran) over"));
}
