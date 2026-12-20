use crate::{ChatModel, ChatRequest, ChatResponse, Part, Role, TokenLogprob};
use base64::Engine;
use dx_contracts::{StageCtx, StageError, StageResult};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

/// Settings for one `llama-server` endpoint.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlamaServerConfig {
    /// Base URL, for example `http://llm:8080`.
    pub url: String,
    /// Name reported in logs; also sent as `model`.
    pub model: String,
    #[serde(default)]
    pub api_key: Option<String>,
    /// Whether the server was started with a vision projector (`--mmproj`).
    #[serde(default)]
    pub vision: bool,
    /// When set, sent as `chat_template_kwargs.enable_thinking` (llama.cpp,
    /// vLLM). Qwen3.5 thinks unless told not to.
    #[serde(default)]
    pub thinking: Option<bool>,
    /// Per-request timeout.
    #[serde(default = "default_timeout")]
    pub timeout_secs: u64,
}

fn default_timeout() -> u64 {
    300
}

/// Client for llama.cpp's `llama-server`.
///
/// Uses `/v1/chat/completions` with `response_format` set to a JSON Schema,
/// which llama.cpp turns into a grammar, so the reply always parses.
#[derive(Clone)]
pub struct LlamaServer {
    cfg: LlamaServerConfig,
    http: reqwest::Client,
}

impl LlamaServer {
    pub fn new(cfg: LlamaServerConfig) -> StageResult<Self> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(cfg.timeout_secs))
            .pool_max_idle_per_host(16)
            .build()
            .map_err(|e| StageError::Internal(format!("http client: {e}")))?;
        Ok(Self { cfg, http })
    }

    fn body(&self, req: &ChatRequest) -> Value {
        let messages: Vec<Value> = req
            .messages
            .iter()
            .map(|m| {
                let role = match m.role {
                    Role::System => "system",
                    Role::User => "user",
                    Role::Assistant => "assistant",
                };
                if m.has_image() {
                    let content: Vec<Value> = m
                        .parts
                        .iter()
                        .map(|p| match p {
                            Part::Text { text } => json!({"type": "text", "text": text}),
                            Part::Image { mime, bytes } => {
                                let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
                                json!({"type": "image_url", "image_url": {"url": format!("data:{mime};base64,{b64}")}})
                            }
                        })
                        .collect();
                    json!({"role": role, "content": content})
                } else {
                    json!({"role": role, "content": m.text()})
                }
            })
            .collect();
        let mut body = json!({
            "model": self.cfg.model,
            "messages": messages,
            "max_tokens": req.max_tokens,
            "temperature": req.temperature,
            "stream": false,
            "cache_prompt": true,
        });
        if let Some(schema) = &req.json_schema {
            body["response_format"] = json!({
                "type": "json_schema",
                "json_schema": {"name": "output", "strict": true, "schema": schema},
            });
        }
        if req.frequency_penalty > 0.0 {
            body["frequency_penalty"] = json!(req.frequency_penalty);
        }
        if let Some(t) = self.cfg.thinking {
            body["chat_template_kwargs"] = json!({"enable_thinking": t});
        }
        if req.logprobs {
            body["logprobs"] = json!(true);
            body["top_logprobs"] = json!(1);
        }
        body
    }
}

#[derive(Deserialize)]
struct OaResponse {
    choices: Vec<OaChoice>,
    #[serde(default)]
    usage: Option<OaUsage>,
}
#[derive(Deserialize)]
struct OaChoice {
    message: OaMessage,
    #[serde(default)]
    logprobs: Option<OaLogprobs>,
    #[serde(default)]
    finish_reason: Option<String>,
}
#[derive(Deserialize)]
struct OaMessage {
    #[serde(default)]
    content: Option<String>,
}
#[derive(Deserialize)]
struct OaLogprobs {
    #[serde(default)]
    content: Vec<OaTok>,
}
#[derive(Deserialize)]
struct OaTok {
    token: String,
    logprob: f32,
}
#[derive(Deserialize)]
struct OaUsage {
    #[serde(default)]
    prompt_tokens: u32,
    #[serde(default)]
    completion_tokens: u32,
}

#[async_trait::async_trait]
impl ChatModel for LlamaServer {
    fn name(&self) -> &str {
        &self.cfg.model
    }

    fn vision(&self) -> bool {
        self.cfg.vision
    }

    async fn chat(&self, req: ChatRequest, ctx: &StageCtx) -> StageResult<ChatResponse> {
        ctx.check()?;
        if !self.cfg.vision && req.messages.iter().any(|m| m.has_image()) {
            return Err(StageError::Unsupported(format!(
                "model {} has no vision projector",
                self.cfg.model
            )));
        }
        let url = format!("{}/v1/chat/completions", self.cfg.url.trim_end_matches('/'));
        let mut rb = self.http.post(&url).json(&self.body(&req));
        if let Some(k) = &self.cfg.api_key {
            rb = rb.bearer_auth(k);
        }
        if let Some(d) = ctx.deadline {
            let left = d.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(StageError::Timeout(0));
            }
            rb = rb.timeout(left);
        }
        let start = Instant::now();
        let send = rb.send();
        let resp = tokio::select! {
            r = send => r,
            _ = ctx.cancel.cancelled() => return Err(StageError::Cancelled),
        }
        .map_err(|e| {
            if e.is_timeout() {
                StageError::Timeout(start.elapsed().as_millis() as u64)
            } else {
                StageError::ModelUnavailable(format!("{}: {e}", self.cfg.model))
            }
        })?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            let snippet: String = text.chars().take(300).collect();
            return Err(if status.is_server_error() || status.as_u16() == 429 {
                StageError::ModelUnavailable(format!(
                    "{} returned {status}: {snippet}",
                    self.cfg.model
                ))
            } else {
                StageError::InvalidInput(format!(
                    "{} rejected the request ({status}): {snippet}",
                    self.cfg.model
                ))
            });
        }
        let parsed: OaResponse = resp.json().await.map_err(|e| {
            StageError::InvalidOutput(format!("bad response from {}: {e}", self.cfg.model))
        })?;
        let choice = parsed
            .choices
            .into_iter()
            .next()
            .ok_or_else(|| StageError::InvalidOutput("no choices".into()))?;
        if choice.finish_reason.as_deref() == Some("length") {
            let content = choice.message.content.as_deref().unwrap_or_default();
            let tail: String = content
                .chars()
                .rev()
                .take(200)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            tracing::warn!(model = %self.cfg.model, purpose = %req.purpose, %tail, "reply hit max_tokens");
        }
        let logprobs = choice
            .logprobs
            .map(|l| {
                l.content
                    .into_iter()
                    .map(|t| TokenLogprob {
                        token: t.token,
                        logprob: t.logprob,
                    })
                    .collect()
            })
            .unwrap_or_default();
        let usage = parsed.usage.unwrap_or(OaUsage {
            prompt_tokens: 0,
            completion_tokens: 0,
        });
        Ok(ChatResponse {
            content: choice.message.content.unwrap_or_default(),
            logprobs,
            prompt_tokens: usage.prompt_tokens,
            completion_tokens: usage.completion_tokens,
            elapsed_ms: start.elapsed().as_millis() as u64,
        })
    }

    async fn ready(&self) -> bool {
        let url = format!("{}/health", self.cfg.url.trim_end_matches('/'));
        matches!(self.http.get(url).timeout(Duration::from_secs(3)).send().await, Ok(r) if r.status().is_success())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Message;
    use axum::{Json, Router, routing::post};

    #[tokio::test]
    async fn sends_schema_and_reads_logprobs() {
        async fn handler(Json(body): Json<Value>) -> Json<Value> {
            assert_eq!(body["response_format"]["type"], "json_schema");
            assert_eq!(body["logprobs"], true);
            assert_eq!(body["chat_template_kwargs"]["enable_thinking"], false);
            Json(json!({
                "choices": [{"message": {"content": "{\"a\":1}"}, "finish_reason": "stop",
                  "logprobs": {"content": [{"token": "{\"", "logprob": -0.01}]}}],
                "usage": {"prompt_tokens": 10, "completion_tokens": 4}
            }))
        }
        let app = Router::new().route("/v1/chat/completions", post(handler));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let m = LlamaServer::new(LlamaServerConfig {
            url: format!("http://{addr}"),
            model: "test".into(),
            api_key: None,
            vision: false,
            thinking: Some(false),
            timeout_secs: 5,
        })
        .unwrap();
        let req = ChatRequest::new("t", vec![Message::user("hi")])
            .with_schema(json!({"type": "object"}))
            .with_logprobs();
        let r = m.chat(req, &StageCtx::new("r1")).await.unwrap();
        assert_eq!(r.content, "{\"a\":1}");
        assert_eq!(r.logprobs.len(), 1);
        assert_eq!(r.prompt_tokens, 10);
    }

    #[tokio::test]
    async fn refuses_images_without_vision() {
        let m = LlamaServer::new(LlamaServerConfig {
            url: "http://127.0.0.1:9".into(),
            model: "text-only".into(),
            api_key: None,
            vision: false,
            thinking: None,
            timeout_secs: 1,
        })
        .unwrap();
        let req = ChatRequest::new(
            "t",
            vec![Message::user_with_image("read", "image/png", vec![1, 2])],
        );
        assert!(matches!(
            m.chat(req, &StageCtx::new("r")).await,
            Err(StageError::Unsupported(_))
        ));
    }
}
