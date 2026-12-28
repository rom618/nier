use nier::services::stats::parse_route;
use nier::services::usage::{HttpJson, JsonApi};

#[tokio::test]
#[ignore = "reads the real meter; run with NIER_METER_URL=<url> NIER_LIVE_SESSION=<session id> cargo test --test meter_live -- --ignored --nocapture"]
async fn the_real_meter_route_maps_a_live_session() {
    let Ok(session) = std::env::var("NIER_LIVE_SESSION") else {
        println!("NIER_LIVE_SESSION not set, nothing checked");
        return;
    };
    let url = std::env::var("NIER_METER_URL").expect("NIER_METER_URL");
    let key = std::path::PathBuf::from(std::env::var("HOME").unwrap()).join(".config/nier/meter-key");
    let meter = HttpJson::new("meter", &url, nier::config::KeySource::File { path: key, private: false });
    let body = meter.get(&format!("/api/agent/usage/route?sessions={session}")).await.expect("meter route answers");
    let routes = parse_route(&body);
    let info = routes.get(&session).expect("the session is in the answer");
    println!("mapped: {info:?}");
    assert!(info.reason.is_some(), "known reason expected: {info:?}");

    let now = nier::db::now_ms();
    let mut newer = 0.0;
    for days_ago in 0..7 {
        let from = now - (days_ago + 1) * 86_400_000;
        let body = meter.get(&format!("/api/agent/usage/sessions?ids={session}&from={from}")).await.expect("the sessions route answers");
        let points = body.pointer("/sessions/0/points").and_then(serde_json::Value::as_f64).unwrap_or(0.0);
        println!("points since {} days ago: {points}", days_ago + 1);
        assert!(points >= newer, "usage since an older time holds usage since a newer one, the day table relies on it");
        newer = points;
    }
    println!("totals: {:?}", meter.get(&format!("/api/agent/usage/totals?from={}", now - 86_400_000)).await);
}
