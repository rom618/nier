mod common;
use nier::db::workers as workers_q;
use nier::error::ServiceError;
use nier::services::buttons;
use nier::services::conversation::{self, Append};
use serde_json::{Value, json};

struct Rig {
    env: common::Env,
    from: i64,
    target: i64,
    topic: i64,
    event: i64,
}

async fn say(env: &common::Env, thread: i64, text: &str) -> i64 {
    conversation::append(&env.state, Append { thread_id: thread, kind: "assistant_text", role: "assistant", body: json!({"text": text}), internal: false, source_uuid: None, ts: None }).await.unwrap();
    env.events(thread).await.last().unwrap()["id"].as_i64().unwrap()
}

async fn topic_of(env: &common::Env, thread: i64) -> i64 {
    nier::db::topics::get_thread(&env.state.pool, thread).await.unwrap().unwrap().topic_id
}

async fn rig() -> Rig {
    let env = common::env().await;
    let from = env.new_thread("asker").await;
    env.call("POST", &format!("/api/threads/{from}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(from, 2).await;
    env.settle(from).await;
    let target = env.new_thread("service-accounts").await;
    let event = say(&env, target, "the accounts are in the vault").await;
    let topic = topic_of(&env, target).await;
    Rig { env, from, target, topic, event }
}

impl Rig {
    async fn press(&self, data: Value) -> Result<Value, ServiceError> {
        let worker = workers_q::live_for_thread(&self.env.state.pool, self.from).await.unwrap().unwrap();
        buttons::press(&self.env.state, &worker, "open-topic", "The conversation is there", Some(data)).await
    }

    async fn shown(&self) -> Value {
        self.env.events(self.from).await.into_iter().rfind(|e| e["kind"] == "button").unwrap()["body"].clone()
    }

    async fn open_after(&self, data: Value) -> Value {
        let out = self.press(data).await.unwrap();
        assert_eq!(out, json!({"shown": true, "item_id": null}));
        self.shown().await["open"].clone()
    }

    async fn refused(&self, data: Value, says: &str) {
        let before = self.env.events(self.from).await.len();
        let err = self.press(data.clone()).await.unwrap_err();
        assert!(matches!(err, ServiceError::BadRequest(_)) && err.to_string().contains(says), "{data}: {err}");
        assert_eq!(self.env.events(self.from).await.len(), before, "{data}");
    }

    async fn no_item(&self) {
        let (_, items) = self.env.call("GET", "/api/items?all=true", None).await;
        assert!(items.as_array().unwrap().is_empty(), "{items}");
    }
}

#[tokio::test]
async fn the_topic_is_given_by_id_or_by_exact_name() {
    let r = rig().await;
    let want = json!({"topic_id": r.topic, "topic": "service-accounts"});
    assert_eq!(r.open_after(json!({"topic": r.topic})).await, want);
    assert_eq!(r.open_after(json!({"topic": r.topic.to_string()})).await, want);
    assert_eq!(r.open_after(json!({"topic": "service-accounts"})).await, want);
    let body = r.shown().await;
    assert_eq!((body["verb"].as_str(), body["blocking"].as_bool(), body.get("item_id")), (Some("open-topic"), Some(false), None));
    r.no_item().await;
}

#[tokio::test]
async fn a_thread_or_a_message_narrows_the_target() {
    let r = rig().await;
    let title = nier::db::topics::get_thread(&r.env.state.pool, r.target).await.unwrap().unwrap().title;
    let thread = json!({"topic_id": r.topic, "topic": "service-accounts", "thread_id": r.target, "thread": title});
    assert_eq!(r.open_after(json!({"topic": r.topic, "thread": r.target})).await, thread);
    let mut event = thread.clone();
    event["event_id"] = json!(r.event);
    assert_eq!(r.open_after(json!({"topic": r.topic, "event": r.event})).await, event);
    r.no_item().await;
}

#[tokio::test]
async fn a_wrong_target_is_refused_and_nothing_is_stored() {
    let r = rig().await;
    let elsewhere = say(&r.env, r.from, "another topic").await;
    r.refused(json!({}), "data.topic is required for open-topic").await;
    r.refused(json!({"topic": "nowhere"}), "data.topic nowhere is not a topic; topic_list gives the ids").await;
    r.refused(json!({"topic": true}), "data.topic must be a topic id or exact name").await;
    r.refused(json!({"topic": r.topic, "thread": r.from}), "data.thread").await;
    r.refused(json!({"topic": r.topic, "thread": 9999}), "data.thread").await;
    r.refused(json!({"topic": r.topic, "thread": "soon"}), "data.thread must be a number").await;
    r.refused(json!({"topic": r.topic, "event": elsewhere}), "data.event").await;
    r.refused(json!({"topic": r.topic, "event": 9999}), "data.event").await;
    r.no_item().await;
}
