use thiserror::Error;

/// Typed stage errors, so the orchestrator can decide retries and fallbacks
/// without parsing messages.
#[derive(Debug, Error)]
pub enum StageError {
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("model unavailable: {0}")]
    ModelUnavailable(String),
    #[error("timed out after {0} ms (0: the page or document deadline had already passed)")]
    Timeout(u64),
    #[error("invalid model output: {0}")]
    InvalidOutput(String),
    #[error("cancelled")]
    Cancelled,
    #[error("unsupported: {0}")]
    Unsupported(String),
    #[error("internal error: {0}")]
    Internal(String),
}

impl StageError {
    /// Whether a retry may help.
    pub fn is_retryable(&self) -> bool {
        matches!(
            self,
            StageError::ModelUnavailable(_) | StageError::Timeout(_) | StageError::InvalidOutput(_)
        )
    }

    pub fn code(&self) -> &'static str {
        match self {
            StageError::InvalidInput(_) => "invalid_input",
            StageError::ModelUnavailable(_) => "model_unavailable",
            StageError::Timeout(_) => "timeout",
            StageError::InvalidOutput(_) => "invalid_output",
            StageError::Cancelled => "cancelled",
            StageError::Unsupported(_) => "unsupported",
            StageError::Internal(_) => "internal",
        }
    }
}

impl From<serde_json::Error> for StageError {
    fn from(e: serde_json::Error) -> Self {
        StageError::InvalidOutput(e.to_string())
    }
}

pub type StageResult<T> = Result<T, StageError>;
