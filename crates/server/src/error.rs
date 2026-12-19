use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use dx_contracts::StageError;
use serde_json::json;

/// An API error: a status, a stable code and a readable message.
#[derive(Debug)]
pub struct ApiError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
    pub retry_after: Option<u64>,
}

impl ApiError {
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
            retry_after: None,
        }
    }
    pub fn bad_request(m: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "invalid_request", m)
    }
    pub fn not_found(m: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, "not_found", m)
    }
    pub fn busy(queued_pages: u32) -> Self {
        Self {
            retry_after: Some(10),
            ..Self::new(
                StatusCode::TOO_MANY_REQUESTS,
                "queue_full",
                format!("the queue is full ({queued_pages} pages waiting); retry later"),
            )
        }
    }
}

impl From<StageError> for ApiError {
    fn from(e: StageError) -> Self {
        let status = match &e {
            StageError::InvalidInput(_) => StatusCode::UNPROCESSABLE_ENTITY,
            StageError::Unsupported(_) => StatusCode::UNSUPPORTED_MEDIA_TYPE,
            StageError::ModelUnavailable(_) => StatusCode::SERVICE_UNAVAILABLE,
            StageError::Timeout(_) => StatusCode::GATEWAY_TIMEOUT,
            StageError::Cancelled => StatusCode::CONFLICT,
            StageError::InvalidOutput(_) | StageError::Internal(_) => {
                StatusCode::INTERNAL_SERVER_ERROR
            }
        };
        Self::new(status, e.code(), e.to_string())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        if self.status.is_server_error() {
            tracing::error!(code = self.code, "{}", self.message);
        }
        let mut r = (
            self.status,
            axum::Json(json!({"error": {"code": self.code, "message": self.message}})),
        )
            .into_response();
        if let Some(s) = self.retry_after {
            r.headers_mut().insert("retry-after", s.into());
        }
        r
    }
}
