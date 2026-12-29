use crate::AppState;
use crate::error::ServiceResult;
use crate::services::dispatches::Dispatch;
use axum::Json;
use axum::extract::State;
use serde::Serialize;
use utoipa::ToSchema;

#[derive(Serialize, ToSchema)]
pub struct ChatOut {
    pub topic_id: i64,
    pub thread_id: i64,
}

#[utoipa::path(get, path = "/api/chat", responses((status = 200, body = ChatOut, description = "the one permanent free conversation (kind chat), made by the server at startup"), (status = 404, description = "no Chat topic yet")))]
pub async fn get(State(state): State<AppState>) -> ServiceResult<Json<ChatOut>> {
    let (topic, thread_id) = crate::services::topics::chat(&state).await?;
    Ok(Json(ChatOut { topic_id: topic.id, thread_id }))
}

#[utoipa::path(get, path = "/api/chat/sent", responses((status = 200, body = Vec<Dispatch>, description = "what Chat sent to topics by its route cards, newest first, with where each message stands now")))]
pub async fn sent(State(state): State<AppState>) -> ServiceResult<Json<Vec<Dispatch>>> {
    Ok(Json(crate::services::dispatches::list(&state).await?))
}
