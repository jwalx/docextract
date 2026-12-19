use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// How a label was decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClassMethod {
    /// Retrieval signals agreed strongly (and the LLM was skipped).
    Signals,
    /// The LLM decided among candidates.
    Llm,
    /// The fit check replaced the LLM's label with the runner-up.
    FitSwap,
    /// Forced by the caller.
    Given,
}

/// A ranked candidate type.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Candidate {
    pub type_id: String,
    pub score: f32,
    #[serde(default)]
    pub text_rank: Option<u32>,
    #[serde(default)]
    pub keyword_rank: Option<u32>,
    #[serde(default)]
    pub look_rank: Option<u32>,
}

/// Classification of one document (segment).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Classification {
    /// A catalog type id, or `unknown`.
    pub label: String,
    pub confidence: f32,
    pub method: ClassMethod,
    /// Line ids that support the label.
    #[serde(default)]
    pub evidence: Vec<String>,
    #[serde(default)]
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runner_up: Option<String>,
    #[serde(default)]
    pub candidates: Vec<Candidate>,
    /// Share of the type's key fields found and grounded (set by the fit check).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fit: Option<f32>,
    pub needs_review: bool,
}

impl Classification {
    pub const UNKNOWN: &'static str = "unknown";
    pub fn is_unknown(&self) -> bool {
        self.label == Self::UNKNOWN
    }
}

/// A run of pages that form one document inside a file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Segment {
    /// 1-based page numbers.
    pub pages: Vec<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub classification: Option<Classification>,
}
