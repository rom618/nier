mod common;
use nier::engine::codex::wire::{LIMITS_READ, Link, OPT_OUT, Parser};
use nier::engine::parse::LineParser;
use nier::engine::{EngineEventKind, MeterWindow};
use serde_json::{Value, json};

const ACCOUNT: &str = "account/read";

fn heard(asked: Option<&'static str>, line: Value) -> Vec<(Option<String>, Vec<(i64, f64, Option<i64>)>)> {
    let link = Link::default();
    if let Some(method) = asked {
        link.methods.lock().unwrap().insert(7, method);
    }
    Parser::new("s".into(), "w".into(), link)
        .parse_line(&line.to_string())
        .into_iter()
        .map(|e| match e.kind {
            EngineEventKind::Limits { plan, windows } => (plan, windows.into_iter().map(|MeterWindow { minutes, used_pct, resets_at }| (minutes, used_pct, resets_at)).collect()),
            other => panic!("{other:?}"),
        })
        .collect()
}

fn window(minutes: i64, used: i64) -> Value {
    json!({"windowDurationMins": minutes, "usedPercent": used, "resetsAt": 1_800_000_000})
}

const END: Option<i64> = Some(1_800_000_000_000);

#[test]
fn the_week_is_found_by_its_length_first_or_second() {
    for (primary, secondary) in [(window(10_080, 41), window(300, 7)), (window(300, 7), window(10_080, 41))] {
        let result = json!({"id": 7, "result": {"rateLimits": {"primary": window(300, 99)}, "rateLimitsByLimitId": {"codex": {"primary": primary, "secondary": secondary}}}});
        let mut got = heard(Some(LIMITS_READ), result).remove(0).1;
        got.sort_by_key(|w| w.0);
        assert_eq!(got, [(300, 7.0, END), (10_080, 41.0, END)]);
    }
    let without_buckets = json!({"id": 7, "result": {"rateLimits": {"primary": window(10_080, 3)}}});
    assert_eq!(heard(Some(LIMITS_READ), without_buckets), [(None, vec![(10_080, 3.0, END)])]);
}

#[test]
fn an_update_is_sparse_and_another_bucket_s_says_nothing() {
    assert!(!OPT_OUT.contains(&"account/rateLimits/updated"));
    let update = |bucket: Value| json!({"method": "account/rateLimits/updated", "params": {"rateLimits": bucket}});
    assert_eq!(heard(None, update(json!({"limitId": "codex", "secondary": window(10_080, 42), "primary": null}))), [(None, vec![(10_080, 42.0, END)])]);
    assert!(heard(None, update(json!({"planType": "plus"}))).is_empty());
    assert!(heard(None, update(json!({"limitId": "codex_other", "primary": window(10_080, 90)}))).is_empty());
}

#[test]
fn the_account_says_its_plan_or_that_it_is_a_key_and_a_refusal_stays_out_of_the_conversation() {
    let account = |account: Value| json!({"id": 7, "result": {"account": account, "requiresOpenaiAuth": true}});
    assert_eq!(heard(Some(ACCOUNT), account(json!({"type": "apiKey"}))), [(Some("apiKey".into()), vec![])]);
    assert_eq!(heard(Some(ACCOUNT), account(json!({"type": "chatgpt", "planType": "plus", "email": "x"}))), [(Some("plus".into()), vec![])]);
    assert!(heard(Some(ACCOUNT), account(Value::Null)).is_empty());
    for method in [ACCOUNT, LIMITS_READ] {
        assert!(heard(Some(method), json!({"id": 7, "error": {"code": -32600, "message": "chatgpt authentication required"}})).is_empty());
    }
}
