use crate::{ChatModel, ChatRequest, ChatResponse};
use dx_contracts::{StageCtx, StageError, StageResult};
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::sync::Arc;

type Responder = dyn Fn(&ChatRequest) -> Option<String> + Send + Sync;

/// A model that answers from a script, for tests and dry runs.
///
/// Answers come from a responder function when one is set, otherwise from a
/// queue. Every request is recorded so tests can check the prompts.
#[derive(Clone)]
pub struct ScriptedModel {
    name: String,
    vision: bool,
    queue: Arc<Mutex<VecDeque<String>>>,
    responder: Option<Arc<Responder>>,
    seen: Arc<Mutex<Vec<ChatRequest>>>,
}

impl ScriptedModel {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            vision: false,
            queue: Default::default(),
            responder: None,
            seen: Default::default(),
        }
    }
    pub fn vision(mut self) -> Self {
        self.vision = true;
        self
    }
    /// Queues one reply.
    pub fn push(&self, reply: impl Into<String>) -> &Self {
        self.queue.lock().push_back(reply.into());
        self
    }
    /// Answers each request with a function; `None` falls back to the queue.
    pub fn with_responder(
        mut self,
        f: impl Fn(&ChatRequest) -> Option<String> + Send + Sync + 'static,
    ) -> Self {
        self.responder = Some(Arc::new(f));
        self
    }
    /// Requests received so far.
    pub fn requests(&self) -> Vec<ChatRequest> {
        self.seen.lock().clone()
    }
}

#[async_trait::async_trait]
impl ChatModel for ScriptedModel {
    fn name(&self) -> &str {
        &self.name
    }
    fn vision(&self) -> bool {
        self.vision
    }
    async fn chat(&self, req: ChatRequest, ctx: &StageCtx) -> StageResult<ChatResponse> {
        ctx.check()?;
        self.seen.lock().push(req.clone());
        let content = self
            .responder
            .as_ref()
            .and_then(|f| f(&req))
            .or_else(|| self.queue.lock().pop_front())
            .ok_or_else(|| {
                StageError::ModelUnavailable(format!("{}: script exhausted", self.name))
            })?;
        Ok(ChatResponse {
            content,
            ..Default::default()
        })
    }
}
