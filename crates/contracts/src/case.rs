use crate::{BBox, ExtractionResult, Segment};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FlagStatus {
    Match,
    PartialMatch,
    Mismatch,
    Missing,
    NotComparable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Low,
    Medium,
    High,
}

/// One document's value for a shared concept.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SourceValue {
    /// Slot or document id.
    pub document: String,
    pub field: String,
    #[serde(default)]
    pub page: Option<u32>,
    #[serde(default)]
    pub block_id: Option<String>,
    #[serde(default)]
    pub bbox: Option<BBox>,
    pub raw: serde_json::Value,
    pub normalised: Option<String>,
    pub confidence: f32,
}

/// A cross-document comparison result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CrossDocFlag {
    pub concept: String,
    pub status: FlagStatus,
    pub severity: Severity,
    /// False when a low-confidence value is involved and was not re-confirmed.
    pub confirmed: bool,
    pub values: Vec<SourceValue>,
    #[serde(default)]
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CaseStatus {
    Complete,
    NeedsReview,
    Incomplete,
}

/// A document inside a case.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CaseDocument {
    pub id: String,
    pub file_name: String,
    pub file_hash: String,
    pub segment: Segment,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot: Option<String>,
    pub result: Option<ExtractionResult>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SlotStatus {
    pub slot: String,
    pub type_id: String,
    pub required: bool,
    pub filled: Vec<String>,
    pub ok: bool,
    #[serde(default)]
    pub message: String,
}

/// The case-level answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CaseResult {
    pub case_id: String,
    pub workflow: String,
    pub status: CaseStatus,
    pub documents: Vec<CaseDocument>,
    pub slots: Vec<SlotStatus>,
    pub flags: Vec<CrossDocFlag>,
    #[serde(default)]
    pub rule_checks: Vec<crate::RuleCheck>,
    #[serde(default)]
    pub unassigned: Vec<String>,
}
