use crate::{BBox, Classification};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// Processing mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Everything, including the second look at weak fields.
    #[default]
    Accurate,
    /// No second look; weak fields go to review.
    Quick,
}

/// Which model set is configured.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default, Hash)]
#[serde(rename_all = "snake_case")]
pub enum ModelSet {
    /// Permissive licences only (default).
    #[default]
    Open,
    /// LlamaIndex OCRia models (needs a commercial licence for an extraction product).
    Ocria,
}

/// How a value was produced.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "snake_case")]
pub enum Method {
    /// From the page text.
    #[default]
    Text,
    /// From the second-look re-read only.
    Reread,
    /// Text and re-read agreed.
    TextAndReread,
    /// The re-read replaced the text value.
    RereadOverride,
    /// No value could be produced.
    Null,
}

/// A value as the extraction model returned it, before checking.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DraftField {
    /// Concrete field path, e.g. `vendor.name` or `line_items[0].amount`.
    pub path: String,
    pub value: Value,
    /// Line ids the model cited.
    #[serde(default)]
    pub src: Vec<String>,
    /// Mean token probability of the value, if the backend returned log-probabilities.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_prob: Option<f32>,
}

/// All draft values for one page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, Default)]
pub struct DraftFields {
    pub page: u32,
    pub fields: Vec<DraftField>,
    /// The raw object returned by the model (with `value`/`src` wrappers).
    #[serde(default)]
    pub raw: Value,
}

/// A checked field: normalised, validated, grounded and scored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FieldResult {
    pub path: String,
    pub value: Value,
    /// Text as printed, before normalisation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_id: Option<String>,
    #[serde(default)]
    pub line_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bbox: Option<BBox>,
    pub confidence: f32,
    pub method: Method,
    /// Inputs to the confidence score, for debugging.
    #[serde(default)]
    pub signals: BTreeMap<String, f32>,
    #[serde(default)]
    pub issues: Vec<String>,
}

impl FieldResult {
    pub fn null(path: impl Into<String>) -> Self {
        FieldResult {
            path: path.into(),
            value: Value::Null,
            raw_text: None,
            page: None,
            block_id: None,
            line_ids: vec![],
            bbox: None,
            confidence: 0.0,
            method: Method::Null,
            signals: BTreeMap::new(),
            issues: vec![],
        }
    }

    pub fn is_null(&self) -> bool {
        self.value.is_null()
    }
}

/// Result of one business rule or schema check.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RuleCheck {
    pub rule: String,
    pub passed: bool,
    #[serde(default)]
    pub fields: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, Default)]
pub struct ValidationReport {
    pub schema_valid: bool,
    #[serde(default)]
    pub schema_errors: Vec<String>,
    #[serde(default)]
    pub checks: Vec<RuleCheck>,
}

/// What a graphic on a page is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GraphicKind {
    Stamp,
    Signature,
    Logo,
    Photo,
    Chart,
    Barcode,
    Diagram,
    /// Found by the layout model but not looked at closely.
    Other,
}

/// A stamp, signature, logo, photo, chart or barcode found on a page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Graphic {
    /// `G1`, unique within the page.
    pub id: String,
    pub page: u32,
    pub kind: GraphicKind,
    pub bbox: BBox,
    pub confidence: f32,
    /// Words in the graphic, or a barcode's decoded content. Null for a
    /// barcode that was seen but could not be decoded.
    #[serde(default)]
    pub text: Option<String>,
    /// For stamps and signatures: whether there is handwriting that signs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signed: Option<bool>,
    /// Barcode symbology, when decoded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code_format: Option<String>,
    /// A chart's title, axes and data points.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chart: Option<Value>,
}

/// One page's result, streamed as it finishes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, Default)]
pub struct PageResult {
    pub page: u32,
    /// This page's values, in the schema's shape.
    pub data: Value,
    pub fields: BTreeMap<String, FieldResult>,
    #[serde(default)]
    pub validation: ValidationReport,
    #[serde(default)]
    pub timings_ms: BTreeMap<String, u64>,
    #[serde(default)]
    pub rereads: u32,
    #[serde(default)]
    pub graphics: Vec<Graphic>,
    #[serde(default)]
    pub warnings: Vec<String>,
}

/// Short per-page summary in the final result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, Default)]
pub struct PageSummary {
    pub number: u32,
    pub text_source: crate::TextSourceMix,
    pub blocks: u32,
    pub rereads: u32,
    #[serde(default)]
    pub warnings: Vec<String>,
}

/// The document-level answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ExtractionResult {
    pub document_id: String,
    /// Clean object in the user's schema shape; every value has the right type.
    pub data: Value,
    pub fields: BTreeMap<String, FieldResult>,
    pub needs_review: Vec<String>,
    pub validation: ValidationReport,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub classification: Option<Classification>,
    pub pages: Vec<PageSummary>,
    /// Stamps, signatures, logos, photos, charts and barcodes, page by page.
    #[serde(default)]
    pub graphics: Vec<Graphic>,
    pub timings_ms: BTreeMap<String, u64>,
    pub mode: Mode,
    pub model_set: ModelSet,
    /// True when a deadline stopped processing before every page finished.
    #[serde(default)]
    pub partial: bool,
    pub version: String,
}
