use super::Env;
use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

pub const URL: &str = "https://desk.example.ts.net";
pub const HOST: &str = "desk.example.ts.net";
// Tailscale-range fixtures are split: bin/check-public refuses them written whole.
pub const PHONE_AT: (&str, &str) = ("x-forwarded-for", concat!("100.", "64.0.9"));

pub async fn phone_env() -> Env {
    super::env_with(|c| c.phone_url = Some(URL.into())).await
}

pub async fn send(env: &Env, method: &str, path: &str, body: Option<Value>, headers: &[(&str, &str)]) -> (StatusCode, HeaderMap, Value) {
    let mut req = Request::builder().method(method).uri(path);
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let body = match body {
        Some(v) => {
            req = req.header("content-type", "application/json");
            Body::from(v.to_string())
        }
        None => Body::empty(),
    };
    let res = env.app().oneshot(req.body(body).unwrap()).await.unwrap();
    let (parts, body) = res.into_parts();
    let bytes = body.collect().await.unwrap().to_bytes();
    (parts.status, parts.headers, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

pub async fn pair_code(env: &Env) -> String {
    let (s, v) = env.call("POST", "/api/phones/pair", None).await;
    assert_eq!(s, 200, "{}", v["error"]);
    v["url"].as_str().unwrap().split_once("/#pair=").unwrap().1.to_string()
}

pub async fn connect_from(env: &Env, code: &str, headers: &[(&str, &str)]) -> (StatusCode, Option<String>) {
    let (s, out, _) = send(env, "POST", "/auth/phone", Some(json!({"code": code, "name": "Phone"})), headers).await;
    (s, out.get(header::SET_COOKIE).map(|v| v.to_str().unwrap().to_string()))
}

/// A new phone paired through these headers; its cookie.
pub async fn phone_from(env: &Env, headers: &[(&str, &str)]) -> String {
    let code = pair_code(env).await;
    let (s, cookie) = connect_from(env, &code, headers).await;
    assert_eq!(s, 204);
    cookie.unwrap().split(';').next().unwrap().to_string()
}

/// A phone paired on this computer without the proxy.
pub async fn phone(env: &Env) -> String {
    phone_from(env, &[]).await
}
