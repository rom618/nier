use super::uclient::InternalCaller;
use serde_json::{Value, json};

pub fn hook_output(answer: &Value) -> Option<Value> {
    let allow = answer.get("allow")?.as_bool()?;
    let mut decision = json!({"behavior": if allow { "allow" } else { "deny" }});
    if allow && let Some(rules) = answer.get("updated_permissions").filter(|r| r.as_array().is_some_and(|a| !a.is_empty())) {
        decision["updatedPermissions"] = rules.clone();
    }
    if allow && let Some(input) = answer.get("updated_input").filter(|i| i.is_object()) {
        decision["updatedInput"] = input.clone();
    }
    if !allow {
        decision["message"] = answer.get("message").cloned().unwrap_or_else(|| json!("The user refused in the Nier interface."));
        if answer.get("interrupt").and_then(Value::as_bool) == Some(true) {
            decision["interrupt"] = json!(true);
        }
    }
    Some(json!({"hookSpecificOutput": {"hookEventName": "PermissionRequest", "decision": decision}}))
}

pub const UNREACHABLE: &str = "Nier is not reachable; nobody can answer this permission.";

pub fn deny(message: &str) -> Value {
    json!({"hookSpecificOutput": {"hookEventName": "PermissionRequest", "decision": {"behavior": "deny", "message": message}}})
}

pub async fn run(stdin: &str, caller: &dyn InternalCaller) -> Value {
    run_with(stdin, caller, std::time::Duration::from_secs(1), crate::services::pending::HOOK_RECONNECT).await
}

/// A Nier restart cuts the held request: ask again until Nier is back (it gives the same pending back), for at most `give_up` after the cut.
pub async fn run_with(stdin: &str, caller: &dyn InternalCaller, every: std::time::Duration, give_up: std::time::Duration) -> Value {
    let Ok(mut payload) = serde_json::from_str::<Value>(stdin) else { return deny("Nier could not read this permission request; nobody can answer it.") };
    // One id for every retry of this one request: an answer given while it was cut off is found again, and never fits another request.
    if let Some(p) = payload.as_object_mut() {
        p.insert("hook_id".into(), json!(crate::services::auth::random_token()));
    }
    let mut down_since: Option<std::time::Instant> = None;
    loop {
        let asked = std::time::Instant::now();
        match caller.call("POST", "/internal/permission", Some(payload.clone())).await {
            Err(_) => {
                // A call held longer than one retry step reached a live Nier: the outage starts at this cut, not when the prompt was first asked.
                if asked.elapsed() > every {
                    down_since = None;
                }
                if down_since.get_or_insert_with(std::time::Instant::now).elapsed() >= give_up {
                    return deny(UNREACHABLE);
                }
                tokio::time::sleep(every).await;
            }
            Ok((200, answer)) => return hook_output(&answer).unwrap_or_else(|| deny("Nier gave no decision for this permission; nobody can answer it.")),
            Ok((status, _)) => return deny(&format!("Nier refused this permission request ({status}); nobody can answer it.")),
        }
    }
}

pub fn status_meta(stdin: &str) -> Option<Value> {
    let v: Value = serde_json::from_str(stdin).ok()?;
    let num = |p: &str| v.pointer(p).and_then(Value::as_f64);
    let text = |p: &str| v.pointer(p).and_then(Value::as_str).map(str::to_string);
    let ctx_size = num("/context_window/context_window_size").unwrap_or(0.0) as i64;
    let usage = |k: &str| num(&format!("/context_window/current_usage/{k}")).unwrap_or(0.0);
    let ctx_used = (usage("input_tokens") + usage("cache_creation_input_tokens") + usage("cache_read_input_tokens")) as i64;
    // Claude Code sends no usage, or zeros, until the first reply after a start or a summary.
    let pct = num("/context_window/used_percentage").filter(|_| ctx_used > 0);
    let expires = v.pointer("/prompt_cache/expires_at").and_then(Value::as_i64).map(|t| if t < 100_000_000_000 { t * 1000 } else { t });
    let ttl = text("/prompt_cache/ttl").and_then(|t| match t.as_str() {
        "5m" => Some(5 * 60 * 1000),
        "1h" => Some(60 * 60 * 1000),
        _ => None,
    });
    let mut meta = json!({
        "model_id": text("/model/id")?,
        "model_name": text("/model/display_name").or_else(|| text("/model/id"))?,
        "effort": text("/effort/level").unwrap_or_default(),
        "ctx_used": ctx_used,
        "ctx_size": ctx_size,
        "ctx_pct": pct,
        "cache_warm": v.pointer("/prompt_cache/warm").and_then(Value::as_bool).unwrap_or(false),
        "cache_expires_at": expires,
        "cache_ttl_ms": ttl,
    });
    if let Some(usd) = num("/cost/total_cost_usd") {
        meta["cost_usd"] = json!(usd);
    }
    if let Some(limits) = v.get("rate_limits") {
        meta["rate_limits"] = limits.clone();
    }
    if v.get("prompt_cache").is_some_and(|c| !c.is_null()) {
        meta["answered"] = json!(true);
    }
    Some(meta)
}

pub async fn run_status(stdin: &str, caller: &dyn InternalCaller) {
    if let Some(meta) = status_meta(stdin) {
        let _ = caller.call("POST", "/internal/status", Some(meta)).await;
    }
}

/// What the pi extension says on stdin: the figure of pi's own `getContextUsage`.
pub fn context_body(stdin: &str) -> Option<Value> {
    let v: Value = serde_json::from_str(stdin).ok()?;
    let window = v.get("window")?.as_i64()?;
    let tokens = v.get("tokens").filter(|t| t.is_null() || t.is_i64())?;
    let percent = v.get("percent").filter(|p| p.is_null() || p.is_number())?;
    Some(json!({"tokens": tokens, "window": window, "percent": percent}))
}

/// False when Nier did not take it, so that the extension sends the value again.
pub async fn run_context(stdin: &str, caller: &dyn InternalCaller) -> bool {
    match context_body(stdin) {
        Some(body) => matches!(caller.call("POST", "/internal/context", Some(body)).await, Ok((200, _))),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_json_maps_to_meta() {
        let stdin = json!({
            "model": {"id": "claude-haiku-5-5", "display_name": "Haiku 5.5"},
            "effort": {"level": "medium"},
            "context_window": {"context_window_size": 1000000, "used_percentage": 4, "total_input_tokens": 36681, "current_usage": {"input_tokens": 2, "output_tokens": 45, "cache_creation_input_tokens": 100, "cache_read_input_tokens": 36000}},
            "prompt_cache": {"warm": true, "ttl": "5m", "expires_at": 1796000000},
            "rate_limits": {"five_hour": {"used_percentage": 23.5, "resets_at": 1796001000}},
            "cost": {"total_cost_usd": 1.25}
        })
        .to_string();
        assert_eq!(
            status_meta(&stdin).unwrap(),
            json!({"model_id": "claude-haiku-5-5", "model_name": "Haiku 5.5", "effort": "medium", "ctx_used": 36102, "ctx_size": 1000000, "ctx_pct": 4.0, "cache_warm": true, "cache_expires_at": 1796000000000_i64, "cache_ttl_ms": 300000, "cost_usd": 1.25, "rate_limits": {"five_hour": {"used_percentage": 23.5, "resets_at": 1796001000}}, "answered": true})
        );
        let empty = |usage: Value| {
            let stdin = json!({"model": {"id": "claude-haiku-5-5"}, "context_window": {"context_window_size": 1000000, "used_percentage": 0, "current_usage": usage}}).to_string();
            let meta = status_meta(&stdin).unwrap();
            (meta["ctx_used"].clone(), meta["ctx_pct"].clone())
        };
        assert_eq!(empty(Value::Null), (json!(0), Value::Null));
        assert_eq!(empty(json!({"input_tokens": 0, "output_tokens": 0, "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0})), (json!(0), Value::Null));
        let bare = status_meta(&json!({"model": {"id": "claude-haiku-5-5"}}).to_string()).unwrap();
        assert!(bare.get("rate_limits").is_none() && bare.get("answered").is_none(), "{bare}");
        assert!(status_meta("{}").is_none());
        assert!(status_meta("not json").is_none());
    }

    struct HeldThenCut {
        calls: std::sync::Mutex<u32>,
    }

    #[async_trait::async_trait]
    impl InternalCaller for HeldThenCut {
        async fn call(&self, _: &str, _: &str, _: Option<Value>) -> std::io::Result<(u16, Value)> {
            let n = {
                let mut c = self.calls.lock().unwrap();
                *c += 1;
                *c
            };
            match n {
                1 => {
                    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                    Err(std::io::Error::other("cut by a restart"))
                }
                2 | 3 => Err(std::io::Error::other("refused while restarting")),
                _ => Ok((200, json!({"allow": true}))),
            }
        }
    }

    #[tokio::test]
    async fn a_restart_long_after_the_prompt_opened_still_gets_its_reconnect_window() {
        let caller = HeldThenCut { calls: std::sync::Mutex::new(0) };
        let out = run_with("{}", &caller, std::time::Duration::from_millis(10), std::time::Duration::from_millis(100)).await;
        assert_eq!(out["hookSpecificOutput"]["decision"]["behavior"], "allow", "{out}");
        assert_eq!(*caller.calls.lock().unwrap(), 4);
    }

    #[derive(Default)]
    struct Heard(std::sync::Mutex<Vec<Value>>);

    #[async_trait::async_trait]
    impl InternalCaller for Heard {
        async fn call(&self, _: &str, _: &str, body: Option<Value>) -> std::io::Result<(u16, Value)> {
            let mut heard = self.0.lock().unwrap();
            heard.push(body.unwrap()["hook_id"].clone());
            if heard.len() < 3 { Err(std::io::Error::other("restarting")) } else { Ok((200, json!({"allow": true}))) }
        }
    }

    #[tokio::test]
    async fn every_retry_of_one_request_carries_its_id_and_another_request_has_its_own() {
        let step = std::time::Duration::from_millis(5);
        let caller = Heard::default();
        for _ in 0..2 {
            run_with(r#"{"tool_name": "Bash"}"#, &caller, step, step * 100).await;
        }
        let ids = caller.0.lock().unwrap().clone();
        assert!(ids[0].as_str().is_some_and(|id| id.len() >= 16));
        assert_eq!((&ids[0], &ids[0]), (&ids[1], &ids[2]));
        assert_ne!(ids[2], ids[3]);
    }

    #[test]
    fn the_deny_shape_is_a_permission_decision() {
        assert_eq!(deny(UNREACHABLE), hook_output(&json!({"allow": false, "message": UNREACHABLE})).unwrap());
    }

    #[test]
    fn allow_and_deny_shapes() {
        let allow = hook_output(&json!({"allow": true})).unwrap();
        assert_eq!(allow["hookSpecificOutput"]["decision"], json!({"behavior": "allow"}));
        assert_eq!(allow["hookSpecificOutput"]["hookEventName"], "PermissionRequest");
        let deny = hook_output(&json!({"allow": false, "message": "no way"})).unwrap();
        assert_eq!(deny["hookSpecificOutput"]["decision"], json!({"behavior": "deny", "message": "no way"}));
        let stop = hook_output(&json!({"allow": false, "message": "x", "interrupt": true})).unwrap();
        assert_eq!(stop["hookSpecificOutput"]["decision"]["interrupt"], true);
        assert!(deny["hookSpecificOutput"]["decision"].get("interrupt").is_none());
        assert!(hook_output(&json!({})).is_none());
        let always = hook_output(&json!({"allow": true, "updated_permissions": [{"type": "addRules"}]})).unwrap();
        assert_eq!(always["hookSpecificOutput"]["decision"]["updatedPermissions"][0]["type"], "addRules");
        assert!(allow["hookSpecificOutput"]["decision"].get("updatedPermissions").is_none());
    }

    #[test]
    fn a_context_message_keeps_its_three_fields_nulls_included() {
        let figure = json!({"tokens": 255616, "window": 272000, "percent": 93.97});
        assert_eq!(context_body(&figure.to_string()), Some(figure));
        let summarized = json!({"tokens": null, "window": 272000, "percent": null});
        assert_eq!(context_body(&summarized.to_string()), Some(summarized));
        for missing in ["tokens", "window", "percent"] {
            let mut said = json!({"tokens": 1, "window": 2, "percent": 50});
            said.as_object_mut().unwrap().remove(missing);
            assert_eq!(context_body(&said.to_string()), None, "{missing}");
        }
        assert_eq!(context_body(r#"{"tokens": 1, "window": null, "percent": 1}"#), None);
        assert_eq!(context_body(r#"{"tokens": "many", "window": 2, "percent": 1}"#), None);
        assert_eq!(context_body("not json"), None);
    }
}
