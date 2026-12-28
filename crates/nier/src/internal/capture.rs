//! The routes of the `capture` tool: agents of a conversation only, known by their worker token.
use super::worker_of;
use crate::AppState;
use crate::error::{ServiceError, ServiceResult};
use crate::services::capture::{self, Taken, image, request};
use crate::services::topic_files;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{Value, json};

const LISTED: usize = 3;

pub(super) fn routes() -> Router<AppState> {
    Router::new().route("/internal/capture", get(available).post(take))
}

async fn available(State(state): State<AppState>, headers: HeaderMap) -> ServiceResult<Json<Value>> {
    worker_of(&state, &headers).await?;
    let (ready, why) = match image::ready(&state).await {
        image::Ready::Yes { .. } => (true, String::new()),
        image::Ready::No { why } => (false, why),
    };
    Ok(Json(json!({"on": state.config.capture, "ready": ready, "why": why})))
}

async fn take(State(state): State<AppState>, headers: HeaderMap, Json(body): Json<Value>) -> ServiceResult<Json<Value>> {
    let worker = worker_of(&state, &headers).await?;
    let thread = crate::db::topics::get_thread(&state.pool, worker.thread_id).await?.ok_or(ServiceError::NotFound)?;
    let areas = topic_files::areas_of(&state, thread.topic_id).await?;
    let taken = capture::take(&state, &areas, request::parse(&body, &areas)?).await?;
    let looked = taken.shots.iter().map(|s| &s.seen).chain(taken.broke.as_ref().map(|b| &b.seen));
    let images: Vec<Value> = looked.map(|data| json!({"mime": "image/jpeg", "data": data})).collect();
    Ok(Json(json!({"text": answer(&taken), "images": images})))
}

/// "1 request failed: /a (500)." or "4 requests failed: /a (500), /b (404), /c (404), …"
fn listed(things: &[String], one: &str, many: &str, apart: &str) -> Option<String> {
    let count = things.len();
    let shown = things.iter().take(LISTED).map(String::as_str).collect::<Vec<_>>().join(apart);
    let more = if count > LISTED { format!("{apart}…") } else { String::new() };
    let what = if count == 1 { one } else { many };
    (count > 0).then(|| format!("{count} {what}: {shown}{more}."))
}

fn reported(taken: &Taken) -> String {
    let report = &taken.report;
    let errors: Vec<String> = report.errors.iter().map(|e| format!("\"{e}\"")).collect();
    let mut said = vec![format!("Final address: {}.", report.address)];
    said.extend(listed(&report.blocked, "address outside this computer refused", "addresses outside this computer refused", ", "));
    said.extend(listed(&errors, "error reported by the page", "errors reported by the page", ", "));
    said.extend(listed(&report.failed, "request failed", "requests failed", ", "));
    said.extend(listed(&report.dialogs, "dialog opened and closed", "dialogs opened and closed", ", "));
    if report.cut {
        said.push("The page said more than Nier keeps, so these lists are cut.".into());
    }
    if report.busy {
        said.push("The network never went quiet: the page may still have been loading.".into());
    }
    said.join(" ")
}

fn answer(taken: &Taken) -> String {
    let mut lines = Vec::new();
    if let Some(broke) = &taken.broke {
        lines.push(broke.text.clone());
        lines.push("The last picture shows the page at that moment: it is not the result, and it was not saved.".into());
    }
    let count = taken.shots.len();
    if count > 0 {
        lines.push(format!("{count} picture{} saved:", if count == 1 { "" } else { "s" }));
        lines.extend(taken.shots.iter().map(|s| s.path.clone()));
        lines.extend(taken.before.iter().map(|path| format!("Before: {path}")));
        lines.push("Look at them, then name these paths in your reply: the user sees the pictures there.".into());
    }
    lines.push(reported(taken));
    lines.push(format!("Taken in {}, in a container. It shows the page, not a desktop or phone app.", taken.report.browser));
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_list_is_cut_after_three() {
        let things: Vec<String> = ["/a (500)", "/b (404)", "/c (404)", "/d (404)"].map(str::to_string).to_vec();
        assert_eq!(listed(&things[..1], "request failed", "requests failed", ", ").unwrap(), "1 request failed: /a (500).");
        assert_eq!(listed(&things, "request failed", "requests failed", ", ").unwrap(), "4 requests failed: /a (500), /b (404), /c (404), ….");
        assert_eq!(listed(&[], "request failed", "requests failed", ", "), None);
    }
}
