use crate::StageError;
use async_trait::async_trait;
use schemars::JsonSchema;
use serde::{Serialize, de::DeserializeOwned};
use std::time::Instant;
use tokio_util::sync::CancellationToken;

/// Context passed to every stage call.
#[derive(Debug, Clone)]
pub struct StageCtx {
    pub request_id: String,
    pub cancel: CancellationToken,
    pub deadline: Option<Instant>,
}

impl Default for StageCtx {
    fn default() -> Self {
        StageCtx {
            request_id: "local".into(),
            cancel: CancellationToken::new(),
            deadline: None,
        }
    }
}

impl StageCtx {
    pub fn new(request_id: impl Into<String>) -> Self {
        StageCtx {
            request_id: request_id.into(),
            ..Default::default()
        }
    }

    /// Fails fast when the request was cancelled or its deadline passed.
    pub fn check(&self) -> Result<(), StageError> {
        if self.cancel.is_cancelled() {
            return Err(StageError::Cancelled);
        }
        if let Some(d) = self.deadline {
            if Instant::now() >= d {
                return Err(StageError::Timeout(0));
            }
        }
        Ok(())
    }
}

/// The contract every module follows: typed input, typed output, a name and a version.
#[async_trait]
pub trait Stage: Send + Sync {
    type Input: Serialize + DeserializeOwned + JsonSchema + Send;
    type Output: Serialize + DeserializeOwned + JsonSchema + Send;
    /// Stable stage name, e.g. `ocr`.
    const NAME: &'static str;
    /// Bumped on any change to the meaning of the output; part of cache keys.
    const VERSION: u32;

    async fn run(&self, input: Self::Input, ctx: &StageCtx) -> Result<Self::Output, StageError>;
}

/// Runs a stage on JSON input and returns JSON output. Used by `docextract stage <name>`.
pub async fn run_json<S: Stage>(
    stage: &S,
    input: serde_json::Value,
    ctx: &StageCtx,
) -> Result<serde_json::Value, StageError> {
    let typed: S::Input =
        serde_json::from_value(input).map_err(|e| StageError::InvalidInput(e.to_string()))?;
    let out = stage.run(typed, ctx).await?;
    Ok(serde_json::to_value(out)?)
}

/// JSON Schemas of a stage's input and output.
pub fn stage_schemas<S: Stage>() -> (serde_json::Value, serde_json::Value) {
    let i = serde_json::to_value(schemars::schema_for!(S::Input)).unwrap_or_default();
    let o = serde_json::to_value(schemars::schema_for!(S::Output)).unwrap_or_default();
    (i, o)
}
