use crate::util::said::shown;
use crate::AppState;
use crate::error::{ServiceError, ServiceResult};
use crate::services::{agent_runs, run_view, subagents};
use axum::extract::{Path, State};
use axum::http::StatusCode;

#[utoipa::path(post, path = "/api/subagents/{id}/stop", params(("id" = String, Path)), responses((status = 204), (status = 404), (status = 409, description = "not a sub-agent Nier started, or already over")))]
pub async fn stop(State(state): State<AppState>, Path(id): Path<String>) -> ServiceResult<StatusCode> {
    let (thread_id, run) = run_view::parse_id(&id).ok_or(ServiceError::NotFound)?;
    let run = run.ok_or_else(|| ServiceError::Conflict(shown!("only a sub-agent Nier started can be stopped here").into()))?;
    agent_runs::stop(&state, thread_id, run).await?;
    subagents::publish(&state, thread_id).await;
    Ok(StatusCode::NO_CONTENT)
}
