//! Language and vision model clients.
//!
//! DocExtract talks to models through the [`ChatModel`] trait. The production
//! implementation, [`LlamaServer`], calls a llama.cpp `llama-server` process
//! over its OpenAI-compatible HTTP API, forcing the reply into a JSON Schema
//! with grammar-constrained decoding and asking for token log-probabilities.
//! [`ScriptedModel`] replays canned answers so every stage that uses a model
//! can be tested without one.

mod client;
mod fake;
mod json;
mod limit;

pub use client::{LlamaServer, LlamaServerConfig};
pub use fake::ScriptedModel;
pub use json::{parse_json_reply, span_probability};
pub use limit::Limited;

use dx_contracts::{StageCtx, StageResult};
use serde::{Deserialize, Serialize};

/// Who wrote a chat message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    System,
    User,
    Assistant,
}

/// One part of a message: text, or an image for a vision model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Part {
    Text {
        text: String,
    },
    /// PNG or JPEG bytes. Sent to the server as a base64 data URL.
    Image {
        mime: String,
        #[serde(with = "b64")]
        bytes: Vec<u8>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub parts: Vec<Part>,
}

impl Message {
    pub fn system(t: impl Into<String>) -> Self {
        Self {
            role: Role::System,
            parts: vec![Part::Text { text: t.into() }],
        }
    }
    pub fn user(t: impl Into<String>) -> Self {
        Self {
            role: Role::User,
            parts: vec![Part::Text { text: t.into() }],
        }
    }
    pub fn user_with_image(t: impl Into<String>, mime: impl Into<String>, bytes: Vec<u8>) -> Self {
        Self {
            role: Role::User,
            parts: vec![
                Part::Image {
                    mime: mime.into(),
                    bytes,
                },
                Part::Text { text: t.into() },
            ],
        }
    }
    pub fn text(&self) -> String {
        self.parts
            .iter()
            .filter_map(|p| match p {
                Part::Text { text } => Some(text.as_str()),
                Part::Image { .. } => None,
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
    pub fn has_image(&self) -> bool {
        self.parts.iter().any(|p| matches!(p, Part::Image { .. }))
    }
}

/// A chat completion request.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatRequest {
    pub messages: Vec<Message>,
    /// When set, decoding is constrained to this JSON Schema.
    pub json_schema: Option<serde_json::Value>,
    pub max_tokens: u32,
    pub temperature: f32,
    /// Ask for per-token log-probabilities (used for the confidence signal).
    pub logprobs: bool,
    /// Free-form tag for logs and metrics (`extract`, `classify`, `reread`).
    pub purpose: String,
    /// OpenAI `frequency_penalty`; 0 leaves it out. Used on a retry after a
    /// reply that ran away (repeated itself up to the token limit).
    pub frequency_penalty: f32,
}

impl ChatRequest {
    pub fn new(purpose: impl Into<String>, messages: Vec<Message>) -> Self {
        Self {
            messages,
            json_schema: None,
            max_tokens: 2048,
            temperature: 0.0,
            logprobs: false,
            purpose: purpose.into(),
            frequency_penalty: 0.0,
        }
    }
    pub fn with_schema(mut self, schema: serde_json::Value) -> Self {
        self.json_schema = Some(schema);
        self
    }
    pub fn with_logprobs(mut self) -> Self {
        self.logprobs = true;
        self
    }
    pub fn with_max_tokens(mut self, n: u32) -> Self {
        self.max_tokens = n;
        self
    }
    pub fn with_frequency_penalty(mut self, p: f32) -> Self {
        self.frequency_penalty = p;
        self
    }
}

/// One generated token and its log-probability.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TokenLogprob {
    pub token: String,
    pub logprob: f32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ChatResponse {
    pub content: String,
    #[serde(default)]
    pub logprobs: Vec<TokenLogprob>,
    #[serde(default)]
    pub prompt_tokens: u32,
    #[serde(default)]
    pub completion_tokens: u32,
    /// Server-side generation time, when reported.
    #[serde(default)]
    pub elapsed_ms: u64,
}

/// A chat model: a text LLM or a vision-language model.
#[async_trait::async_trait]
pub trait ChatModel: Send + Sync {
    /// Model name for logs, metrics and cache keys.
    fn name(&self) -> &str;
    /// Whether the model accepts image parts.
    fn vision(&self) -> bool {
        false
    }
    async fn chat(&self, req: ChatRequest, ctx: &StageCtx) -> StageResult<ChatResponse>;
    /// Readiness probe.
    async fn ready(&self) -> bool {
        true
    }
}

#[async_trait::async_trait]
impl<T: ChatModel + ?Sized> ChatModel for std::sync::Arc<T> {
    fn name(&self) -> &str {
        (**self).name()
    }
    fn vision(&self) -> bool {
        (**self).vision()
    }
    async fn chat(&self, req: ChatRequest, ctx: &StageCtx) -> StageResult<ChatResponse> {
        (**self).chat(req, ctx).await
    }
    async fn ready(&self) -> bool {
        (**self).ready().await
    }
}

mod b64 {
    use base64::Engine;
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(v: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&base64::engine::general_purpose::STANDARD.encode(v))
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        let s = String::deserialize(d)?;
        base64::engine::general_purpose::STANDARD
            .decode(s)
            .map_err(serde::de::Error::custom)
    }
}
