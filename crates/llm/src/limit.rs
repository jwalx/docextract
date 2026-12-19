use crate::{ChatModel, ChatRequest, ChatResponse};
use dx_contracts::{StageCtx, StageError, StageResult};
use std::sync::Arc;
use tokio::sync::Semaphore;

/// Caps in-flight requests to a model at the number of server slots
/// (`llama-server --parallel`), so requests queue here, fairly and
/// cancellably, rather than inside the server.
pub struct Limited<M> {
    inner: M,
    permits: Arc<Semaphore>,
}

impl<M: ChatModel> Limited<M> {
    pub fn new(inner: M, slots: usize) -> Self {
        Self {
            inner,
            permits: Arc::new(Semaphore::new(slots.max(1))),
        }
    }
    pub fn available(&self) -> usize {
        self.permits.available_permits()
    }
}

#[async_trait::async_trait]
impl<M: ChatModel> ChatModel for Limited<M> {
    fn name(&self) -> &str {
        self.inner.name()
    }
    fn vision(&self) -> bool {
        self.inner.vision()
    }
    async fn chat(&self, req: ChatRequest, ctx: &StageCtx) -> StageResult<ChatResponse> {
        let permit = tokio::select! {
            p = self.permits.acquire() => p.map_err(|_| StageError::Internal("semaphore closed".into()))?,
            _ = ctx.cancel.cancelled() => return Err(StageError::Cancelled),
        };
        let r = self.inner.chat(req, ctx).await;
        drop(permit);
        r
    }
    async fn ready(&self) -> bool {
        self.inner.ready().await
    }
}
