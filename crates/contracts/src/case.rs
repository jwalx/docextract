use crate::{BBox, ExtractionResult, Segment};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FlagStatus {
    Match,
    PartialMatch,
    Mismatch,
    Missing,
    NotComparable,
}

impl FlagStatus {
    /// Worse statuses rank higher.
    pub fn rank(self) -> u8 {
        match self {
            FlagStatus::Match => 0,
            FlagStatus::PartialMatch => 1,
            FlagStatus::NotComparable => 2,
            FlagStatus::Missing => 3,
            FlagStatus::Mismatch => 4,
        }
    }
    pub fn is_issue(self) -> bool {
        matches!(
            self,
            FlagStatus::Mismatch | FlagStatus::Missing | FlagStatus::NotComparable
        )
    }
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
    pub document: String,
    pub slot: String,
    /// Field path in the slot's schema (`given_names+surname` for joined parts).
    pub field: String,
    pub value: serde_json::Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bbox: Option<BBox>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f32>,
}

/// A cross-document comparison result for one shared concept.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CrossDocFlag {
    pub concept: String,
    pub kind: String,
    pub status: FlagStatus,
    /// Set for mismatch and missing.
    pub severity: Option<Severity>,
    /// False when a value involved was read with low confidence, so the flag
    /// may come from a reading error rather than the documents.
    pub confirmed: bool,
    #[serde(default)]
    pub warnings: Vec<String>,
    /// For a mismatch: the documents that disagree with the majority.
    #[serde(default)]
    pub disagreeing_documents: Vec<String>,
    #[serde(default)]
    pub missing_in: Vec<String>,
    #[serde(default)]
    pub values: Vec<SourceValue>,
    /// Row-level detail for table comparisons.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<Vec<serde_json::Value>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CaseStatus {
    Complete,
    NeedsReview,
    Incomplete,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SlotState {
    Filled,
    /// Required and empty.
    Missing,
    /// Optional and empty.
    NotProvided,
    /// More documents than the slot allows.
    Duplicate,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
pub struct Completeness {
    pub missing_required: Vec<String>,
    /// Documents classified as `unknown`.
    pub unknown_documents: Vec<String>,
    /// Known types that no slot of the workflow takes.
    pub extra_documents: Vec<String>,
}

/// A workflow rule's outcome. `passed` is null when a value it needs is missing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RuleOutcome {
    pub rule: String,
    pub passed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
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

/// The case-level answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CaseResult {
    pub case_id: String,
    pub workflow: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub case_date: Option<String>,
    pub status: CaseStatus,
    pub slots: BTreeMap<String, SlotState>,
    pub completeness: Completeness,
    pub flags: Vec<CrossDocFlag>,
    pub rules: Vec<RuleOutcome>,
    #[serde(default)]
    pub documents: Vec<CaseDocument>,
}
