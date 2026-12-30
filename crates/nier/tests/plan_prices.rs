mod common;
use serde_json::{Value, json};

async fn put(env: &common::Env, engine: &str, price: Value, currency: &str) -> (u16, Value) {
    let (s, v) = env.call("PUT", &format!("/api/plan-prices/{engine}"), Some(json!({"price": price, "currency": currency}))).await;
    (s.as_u16(), v)
}

#[tokio::test]
async fn a_typed_price_is_kept_per_engine_and_an_empty_one_removes_it() {
    let env = common::env().await;
    let (s, v) = env.call("GET", "/api/plan-prices", None).await;
    assert_eq!((s.as_u16(), v), (200, json!([])));
    assert_eq!(put(&env, "claude", json!(100), "$").await, (200, json!([{"engine": "claude", "price": 100.0, "currency": "$"}])));
    let (s, v) = put(&env, "codex", json!(20.5), "€").await;
    assert_eq!((s, v.as_array().unwrap().len()), (200, 2));
    assert_eq!(put(&env, "claude", Value::Null, "$").await, (200, json!([{"engine": "codex", "price": 20.5, "currency": "€"}])));
}

#[tokio::test]
async fn a_price_outside_its_bounds_another_currency_or_another_engine_is_refused() {
    let env = common::env().await;
    for (price, currency) in [(json!(0), "$"), (json!(-3), "$"), (json!(10001), "$"), (json!(20), "CHF")] {
        assert_eq!(put(&env, "claude", price.clone(), currency).await.0, 400, "{price} {currency}");
    }
    assert_eq!(put(&env, "pi", json!(20), "$").await.0, 404);
    assert_eq!(env.call("GET", "/api/plan-prices", None).await.1, json!([]));
}
