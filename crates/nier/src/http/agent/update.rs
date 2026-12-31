//! The limit of a run on the agent routes, and the two routes only a run calls.

use super::{AgentJson, WriteKey, done, write};
use crate::AppState;
use crate::error::{AgentError, ServiceError, ServiceResult};
use crate::services::agent_keys::AgentKey;
use crate::services::agent_log;
use crate::services::update_prompts::limits::{self, Call, Gate};
use crate::services::update_prompts::rows::{self, UpdateLeftOut};
use crate::services::update_prompts::view::UpdateSubject;
use axum::body::{Body, to_bytes};
use axum::extract::{FromRequestParts, Query, RawPathParams, Request, State};
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use utoipa::ToSchema;

const BODY_MAX: usize = 2 * 1024 * 1024;

/// Checks a gated call before its handler reads it, and hands the request on unchanged.
pub async fn gated(state: &AppState, key: &AgentKey, gate: &Gate, route: &str, req: Request) -> ServiceResult<Request> {
    let (mut parts, body) = req.into_parts();
    let params = RawPathParams::from_request_parts(&mut parts, state).await.map_err(|e| ServiceError::BadRequest(e.to_string()))?;
    let params: HashMap<String, String> = params.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    let Query(query) = Query::<HashMap<String, String>>::try_from_uri(&parts.uri).map_err(|e| ServiceError::BadRequest(e.to_string()))?;
    let bytes = to_bytes(body, BODY_MAX).await.map_err(|e| ServiceError::BadRequest(format!("unreadable body: {e}")))?;
    let value: Value = match bytes.iter().all(u8::is_ascii_whitespace) {
        true => json!({}),
        false => serde_json::from_slice(&bytes).map_err(|e| ServiceError::BadRequest(format!("bad json: {e}")))?,
    };
    let method = parts.method.to_string();
    let call = Call { method: &method, route, params: &params, query: &query, body: &value };
    if let Err(e) = limits::check(state, gate, &call).await {
        agent_log::record(state, &key.name, &format!("{method} {route}"), e.status().as_u16(), &format!("failed: {e}"), None).await;
        return Err(e);
    }
    Ok(Request::from_parts(parts, Body::from(bytes)))
}

#[utoipa::path(get, path = "/api/agent/update/left", tag = "agent", operation_id = "agent_update_left", responses((status = 200, body = UpdateLeftOut), (status = 403, description = "not the agent of a running update")))]
pub async fn left(State(state): State<AppState>, Extension(gate): Extension<Gate>) -> Result<Json<UpdateLeftOut>, AgentError> {
    Ok(Json(rows::report(&state, &gate).await?))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ReviewedIn {
    pub subject: UpdateSubject,
    pub id: i64,
    pub reason: String,
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Serialize, ToSchema)]
pub struct ReviewedOut {
    pub left: usize,
}

#[utoipa::path(post, path = "/api/agent/update/reviewed", tag = "agent", operation_id = "agent_update_reviewed", request_body = ReviewedIn, responses((status = 200, body = ReviewedOut), (status = 400, description = "reason not 1 to 300 characters"), (status = 403, description = "not a row of the run")))]
pub async fn reviewed(State(state): State<AppState>, WriteKey(key): WriteKey, Extension(gate): Extension<Gate>, AgentJson(body): AgentJson<ReviewedIn>) -> Result<Json<Value>, AgentError> {
    write(&state, &key, "POST /api/agent/update/reviewed", body.dry_run, async {
        let left = rows::reviewed(&state, &gate, body.subject, body.id, &body.reason, body.dry_run).await?;
        done(&ReviewedOut { left }, format!("left {} {} as it is: {}", body.subject.as_str(), body.id, body.reason.trim()), None)
    })
    .await
}
