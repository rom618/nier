use axum::http::StatusCode;
use crate::util::said::said;
use crate::util::said::shown;
use crate::AppState;
pub use crate::services::message::{BLOCKED, NATIVE, check_message, is_blocked, is_native, parse};
use crate::db::topics as topics_q;
use crate::error::{ServiceError, ServiceResult};
use serde::Serialize;
use utoipa::ToSchema;
use crate::services::ports::WorkerControl;
use crate::services::usage::AboutCost;

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct CommandView {
    pub name: String,
    pub desc: String,
    pub kind: String,
    pub client: bool,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct CommandOut {
    pub done: bool,
    pub note: Option<String>,
}

pub async fn list(state: &AppState, thread_id: i64) -> ServiceResult<Vec<CommandView>> {
    topics_q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    let mut out: Vec<CommandView> = NATIVE.iter().map(|(n, d, c)| CommandView { name: (*n).into(), desc: (*d).into(), kind: "nier".into(), client: *c }).collect();
    let skills = state.workers.get(thread_id).map(|r| r.read(|s| s.skills.clone())).unwrap_or_default();
    for (name, desc) in skills {
        if is_native(&name) || is_blocked(&name) || out.iter().any(|c| c.name == name) {
            continue;
        }
        out.push(CommandView { name, desc, kind: "skill".into(), client: false });
    }
    Ok(out)
}

async fn status_note(state: &AppState, thread_id: i64) -> ServiceResult<String> {
    let thread = topics_q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    let topic = topics_q::get_topic(&state.pool, thread.topic_id).await?.ok_or(ServiceError::NotFound)?;
    let model = crate::services::worker_spec::effective_model(state, &thread).unwrap_or_else(|| "default".into());
    let effort = crate::services::worker_spec::effective_effort(state, &thread).unwrap_or_else(|| "default".into());
    let (context, session) = match state.workers.get(thread_id) {
        Some(r) => (crate::services::live::context_tokens(state, &r).await, r.read(|s| s.session_id.clone())),
        None => (0, None),
    };
    Ok(format!(
        "Engine {}, model {model}, effort {effort}, permission mode {}, context {context} tokens, session {}",
        thread.engine,
        topic.perm_mode,
        session.unwrap_or_else(|| "none yet".into())
    ))
}

async fn cost_note(state: &AppState, thread_id: i64) -> ServiceResult<String> {
    let thread = topics_q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    match state.usage.topic_cost(state, thread.topic_id, crate::db::now_ms()).await {
        Ok(crate::services::usage::TopicCost::Points(points)) => Ok(format!("This topic cost {} points", points.round() as i64)),
        Ok(crate::services::usage::TopicCost::Share { account_pct, eur }) => Ok(format!("This topic cost {account_pct:.1}% of an account, {eur:.2} EUR over the last {} days", crate::services::stats::TOPIC_COST_DAYS)),
        Ok(crate::services::usage::TopicCost::Tokens { by_model, cache_read }) => Ok(tokens_note(&by_model, cache_read)),
        Ok(crate::services::usage::TopicCost::About { costs, days }) => Ok(about_note(&costs, days)),
        Err(_) => Ok("The cost is not available right now".into()),
    }
}

fn short_tokens(n: i64) -> String {
    let (unit, one) = match n {
        ..1_000 => ("", 1.0),
        1_000..999_950 => ("k", 1e3),
        999_950..999_950_000 => ("M", 1e6),
        _ => ("G", 1e9),
    };
    let text = format!("{:.1}", n as f64 / one);
    format!("{}{unit}", text.strip_suffix(".0").unwrap_or(&text))
}

fn about_note(costs: &[AboutCost], days: i64) -> String {
    let said: Vec<String> = costs
        .iter()
        .map(|cost| match cost {
            AboutCost::Money { usd } => format!("about ${usd:.2}"),
            AboutCost::Share { engine, pct, money } => {
                let of = if costs.len() > 1 { format!("an account ({engine})") } else { "an account".into() };
                let money = money.as_ref().map(|(amount, currency)| format!(", {currency}{amount:.2}")).unwrap_or_default();
                pct.map_or_else(|| format!("a share of {of} that is not known (price not known for a model it ran)"), |pct| format!("about {pct:.1}% of {of}{money}"))
            }
        })
        .collect();
    let over = if days == 1 { "day".to_string() } else { format!("{days} days") };
    format!("This topic cost {} over the last {over}", said.join("; "))
}

fn tokens_note(by_model: &[(String, i64)], cache_read: i64) -> String {
    let days = crate::services::stats::TOPIC_COST_DAYS;
    let total: i64 = by_model.iter().map(|(_, tokens)| tokens).sum();
    if total == 0 && cache_read == 0 {
        return format!("Nier counted no tokens for this topic over the last {days} days");
    }
    let name = |model: &str| match model {
        "opus" => "Opus".to_string(),
        "sonnet" => "Sonnet".to_string(),
        "haiku" => "Haiku".to_string(),
        other => other.to_string(),
    };
    let each: Vec<String> = by_model.iter().map(|(model, tokens)| format!("{} {}", name(model), short_tokens(*tokens))).collect();
    let each = if each.is_empty() { String::new() } else { format!(" ({})", each.join(", ")) };
    format!("This topic used {} new tokens over the last {days} days{each}, and re-read {} from the cache. No price is shown.", short_tokens(total), short_tokens(cache_read))
}

pub async fn run(state: &AppState, thread_id: i64, name: &str, arg: Option<&str>) -> ServiceResult<CommandOut> {
    topics_q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    if is_blocked(name) {
        return Err(ServiceError::Told(StatusCode::BAD_REQUEST, said!("/{name} is not available in Nier: it opens a Claude Code dialog Nier cannot show", name = name)));
    }
    if matches!(name, "compact" | "clear") && crate::services::pending_overtake::agent_waits(state, thread_id).await? {
        return Err(ServiceError::Conflict(shown!("answer or close the form first").into()));
    }
    match name {
        "compact" => {
            state.compact(thread_id, arg).await?;
            Ok(CommandOut { done: true, note: None })
        }
        "clear" => {
            state.clear_context(thread_id).await?;
            Ok(CommandOut { done: true, note: None })
        }
        "status" => Ok(CommandOut { done: true, note: Some(status_note(state, thread_id).await?) }),
        "cost" => Ok(CommandOut { done: true, note: Some(cost_note(state, thread_id).await?) }),
        "auto-items" => Ok(CommandOut { done: true, note: Some(crate::services::auto_items::set(state, thread_id, arg.unwrap_or("")).await?) }),
        other if is_native(other) => Err(ServiceError::Told(StatusCode::BAD_REQUEST, said!("/{other} is handled by the app, not by the server", other = other))),
        other => Err(ServiceError::Told(StatusCode::BAD_REQUEST, said!("/{other} is not a Nier command; send it as a message", other = other))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cost_in_tokens_names_each_model_and_the_cache_apart() {
        let models = [("opus".to_string(), 900_000), ("sonnet".to_string(), 300_000), ("gpt-6-astra".to_string(), 950)];
        assert_eq!(tokens_note(&models, 14_000_000), "This topic used 1.2M new tokens over the last 35 days (Opus 900k, Sonnet 300k, gpt-6-astra 950), and re-read 14M from the cache. No price is shown.");
        assert_eq!(tokens_note(&[], 0), "Nier counted no tokens for this topic over the last 35 days");
        assert_eq!([0, 1_500, 999_999, 1_250_000_000].map(short_tokens), ["0", "1.5k", "1M", "1.2G"]);
    }

    #[test]
    fn parse_splits_name_and_rest() {
        assert_eq!(parse("/compact keep the numbers"), Some(("compact".into(), "keep the numbers".into())));
        assert_eq!(parse("/reviewer"), Some(("reviewer".into(), String::new())));
        assert_eq!(parse("/a:b_c-d x"), Some(("a:b_c-d".into(), "x".into())));
        assert_eq!(parse("not a command"), None);
        assert_eq!(parse("/"), None);
        assert_eq!(parse("/usr/bin/ls"), None);
        assert_eq!(parse("/Upper"), None);
    }

    #[test]
    fn memory_is_refused_with_its_reason() {
        let e = check_message("/memory").unwrap_err();
        assert!(e.status() == 400 && e.to_string().contains("/memory is not available in Nier") && e.to_string().contains("dialog"), "{e}");
    }

    #[test]
    fn a_skill_passes_as_a_message() {
        assert!(check_message("/reviewer the open issues").is_ok());
        assert!(check_message("/some-unknown-thing").is_ok());
        assert!(check_message("plain text with /memory inside").is_ok());
        assert!(check_message("/path/to/file is broken").is_ok());
    }

    #[test]
    fn compact_text_cannot_be_sent_as_a_message() {
        let e = check_message("/compact keep it short").unwrap_err();
        assert!(e.status() == 400 && e.to_string() == "/compact is a Nier command", "{e}");
        assert!(check_message("  /clear").is_err());
    }

    #[test]
    fn native_and_blocked_lists_do_not_overlap() {
        for (n, _, _) in NATIVE {
            assert!(!is_blocked(n), "{n}");
        }
    }
}
