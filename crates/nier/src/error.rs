use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};

use crate::util::said::{Said, shown};

#[derive(Debug, thiserror::Error)]
pub enum ServiceError {
    #[error("{}", shown!("not found"))]
    NotFound,
    #[error("{0}")]
    Conflict(String),
    #[error("{0}")]
    BadRequest(String),
    #[error("{0}")]
    TooLarge(String),
    #[error("{0}")]
    Timeout(String),
    #[error("{}", shown!("unauthorized"))]
    Unauthorized,
    #[error("{0}")]
    Forbidden(String),
    #[error("{}", shown!("computer-only"))]
    ComputerOnly,
    #[error("{0}")]
    Ambiguous(String, Vec<String>),
    #[error("database error: {0}")]
    Db(crate::db::DbError),
    #[error("{}", shown!("the disk is too slow right now: Nier could not save within 30 s; your message is kept, retry in a minute"))]
    DiskSlow,
    #[error("{0}")]
    DiskFull(String),
    #[error("{0}")]
    Internal(String),
    /// A sentence with values the window shows; the status says which kind of refusal it is.
    #[error("{}", .1.text)]
    Told(StatusCode, Said),
}

impl From<crate::db::DbError> for ServiceError {
    fn from(e: crate::db::DbError) -> Self {
        match e.as_database_error().and_then(|d| d.code()).as_deref() {
            Some("5") => ServiceError::DiskSlow,
            Some("13") => ServiceError::DiskFull(shown!("disk full: the database cannot grow; free space, Nier resumes by itself").into()),
            _ => ServiceError::Db(e),
        }
    }
}

pub type ServiceResult<T> = Result<T, ServiceError>;

impl ServiceError {
    pub fn status(&self) -> StatusCode {
        match self {
            ServiceError::NotFound => StatusCode::NOT_FOUND,
            ServiceError::Conflict(_) | ServiceError::Ambiguous(..) => StatusCode::CONFLICT,
            ServiceError::BadRequest(_) => StatusCode::BAD_REQUEST,
            ServiceError::TooLarge(_) => StatusCode::PAYLOAD_TOO_LARGE,
            ServiceError::Timeout(_) => StatusCode::GATEWAY_TIMEOUT,
            ServiceError::Unauthorized => StatusCode::UNAUTHORIZED,
            ServiceError::Forbidden(_) | ServiceError::ComputerOnly => StatusCode::FORBIDDEN,
            ServiceError::DiskSlow => StatusCode::SERVICE_UNAVAILABLE,
            ServiceError::DiskFull(_) => StatusCode::INSUFFICIENT_STORAGE,
            ServiceError::Db(_) | ServiceError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
            ServiceError::Told(status, _) => *status,
        }
    }

    pub fn hint(&self) -> &'static str {
        match self.status() {
            StatusCode::NOT_FOUND => "check the id or name with the list route; never guess an id",
            StatusCode::CONFLICT if matches!(self, ServiceError::Ambiguous(..)) => "repeat the call with the id of one candidate",
            StatusCode::CONFLICT => "stop and read the error; the state changed or a name clashes, do not retry blindly",
            StatusCode::BAD_REQUEST => "fix the input; GET /api/agent describes every route",
            StatusCode::GATEWAY_TIMEOUT => "the engine took too long; ask again or shorten the question",
            StatusCode::UNAUTHORIZED => "send Authorization: Bearer <key>; the key is in ~/.config/nier/agent-key",
            StatusCode::PAYLOAD_TOO_LARGE => "the input is over the size limit; send less",
            StatusCode::FORBIDDEN if matches!(self, ServiceError::ComputerOnly) => shown!("Do this at the computer"),
            StatusCode::FORBIDDEN => "refused on purpose: needs the user's consent (read-only key, or an item kind that is the user's); do not work around it",
            StatusCode::SERVICE_UNAVAILABLE => "disk stalled; retry later, not in a loop",
            StatusCode::INSUFFICIENT_STORAGE => "the disk is full: free space, do not retry in a loop",
            _ => "server fault, reported; do not retry in a loop",
        }
    }

    fn candidates(&self) -> Option<&Vec<String>> {
        match self {
            ServiceError::Ambiguous(_, c) => Some(c),
            _ => None,
        }
    }
}

impl IntoResponse for ServiceError {
    fn into_response(self) -> Response {
        let status = self.status();
        if status == StatusCode::INTERNAL_SERVER_ERROR {
            tracing::error!(error = %self, "request failed");
        }
        let mut body = serde_json::json!({"error": self.to_string()});
        if let Some(c) = self.candidates() {
            body["candidates"] = serde_json::json!(c);
        }
        if let ServiceError::Told(_, said) = &self {
            body["said"] = serde_json::json!(said);
        }
        if matches!(self, ServiceError::ComputerOnly) {
            body["hint"] = serde_json::json!(self.hint());
        }
        (status, Json(body)).into_response()
    }
}

#[derive(Debug)]
pub struct AgentError(pub ServiceError);

impl From<ServiceError> for AgentError {
    fn from(e: ServiceError) -> Self {
        AgentError(e)
    }
}

impl From<crate::db::DbError> for AgentError {
    fn from(e: crate::db::DbError) -> Self {
        AgentError(ServiceError::from(e))
    }
}

impl IntoResponse for AgentError {
    fn into_response(self) -> Response {
        let status = self.0.status();
        if status == StatusCode::INTERNAL_SERVER_ERROR {
            tracing::error!(error = %self.0, "agent request failed");
        }
        let error = if status == StatusCode::INTERNAL_SERVER_ERROR { "internal error".to_string() } else { self.0.to_string() };
        let mut body = serde_json::json!({"error": error, "hint": self.0.hint()});
        if let Some(c) = self.0.candidates() {
            body["candidates"] = serde_json::json!(c);
        }
        (status, Json(body)).into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statuses_and_hints() {
        assert_eq!(ServiceError::Ambiguous("x".into(), vec![]).status(), StatusCode::CONFLICT);
        assert_eq!(ServiceError::Forbidden("x".into()).status(), StatusCode::FORBIDDEN);
        assert!(ServiceError::Forbidden("x".into()).hint().contains("consent"));
    }

    #[tokio::test]
    async fn a_told_error_reads_the_same_and_tells_the_window_how_to_say_it() {
        use http_body_util::BodyExt;
        let body = async |res: Response| serde_json::from_slice::<serde_json::Value>(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
        let told = || ServiceError::Told(StatusCode::CONFLICT, crate::util::said::said!("slot {slot} is pinned", slot = 2));
        assert_eq!(told().hint(), ServiceError::Conflict(String::new()).hint());
        let window = body(told().into_response()).await;
        assert_eq!(window["error"], "slot 2 is pinned");
        assert_eq!(window["said"]["args"]["slot"], 2);
        assert!(body(AgentError(told()).into_response()).await.get("said").is_none());
    }

    #[tokio::test]
    async fn agent_errors_carry_error_hint_and_candidates() {
        use http_body_util::BodyExt;
        let res = AgentError(ServiceError::Ambiguous("many".into(), vec!["1 a".into(), "2 b".into()])).into_response();
        assert_eq!(res.status(), StatusCode::CONFLICT);
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(v["error"], "many");
        assert!(v["hint"].as_str().unwrap().contains("candidate"));
        assert_eq!(v["candidates"][1], "2 b");
    }
}
