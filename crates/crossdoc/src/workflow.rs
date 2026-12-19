use dx_contracts::{Severity, StageError, StageResult};
use dx_schema::RuleSpec;
use serde::{Deserialize, Serialize};

/// How a shared value is normalised and compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FieldKind {
    /// Document numbers, codes: case, spaces and punctuation ignored.
    Identifier,
    /// Company names: legal suffixes (Ltd, Inc, GmbH...) ignored.
    Organisation,
    /// People's names: order and initials tolerated.
    Person,
    Date,
    /// Numbers compared with a tolerance.
    Amount,
    /// Addresses: abbreviations unified, token overlap.
    Address,
    /// Free text.
    Text,
    /// Lists of rows (line items): compared by count and content.
    Table,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Slot {
    pub id: String,
    /// Catalog type id the slot accepts.
    #[serde(rename = "type")]
    pub type_id: String,
    #[serde(default = "yes")]
    pub required: bool,
    #[serde(default)]
    pub max: Option<usize>,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct FieldRef {
    pub slot: String,
    /// Field path in that slot's schema.
    pub field: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct SharedField {
    pub concept: String,
    pub kind: FieldKind,
    pub sources: Vec<FieldRef>,
    /// Absolute tolerance for amounts.
    #[serde(default)]
    pub tolerance: Option<f64>,
    /// Relative tolerance for amounts (0.01 = 1%).
    #[serde(default)]
    pub tolerance_pct: Option<f64>,
    #[serde(default = "high")]
    pub severity: Severity,
    #[serde(default = "yes")]
    pub required: bool,
}

fn high() -> Severity {
    Severity::High
}

/// A workflow: the documents a process needs and what they must agree on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Workflow {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub slots: Vec<Slot>,
    #[serde(default)]
    pub shared_fields: Vec<SharedField>,
    #[serde(default)]
    pub rules: Vec<RuleSpec>,
}

impl Workflow {
    pub fn from_yaml(text: &str) -> StageResult<Self> {
        let w: Workflow = serde_yaml::from_str(text).map_err(|e| StageError::InvalidInput(format!("workflow: {e}")))?;
        for sf in &w.shared_fields {
            for s in &sf.sources {
                if !w.slots.iter().any(|x| x.id == s.slot) {
                    return Err(StageError::InvalidInput(format!("{} refers to unknown slot {}", sf.concept, s.slot)));
                }
            }
        }
        Ok(w)
    }

    /// Slot for a document of `type_id`, preferring slots not yet full.
    pub fn slot_for(&self, type_id: &str, filled: &std::collections::BTreeMap<String, Vec<String>>) -> Option<&Slot> {
        let fits: Vec<&Slot> = self.slots.iter().filter(|s| s.type_id == type_id).collect();
        fits.iter()
            .find(|s| filled.get(&s.id).map(|v| v.len()).unwrap_or(0) < s.max.unwrap_or(1).max(1))
            .or(fits.first())
            .copied()
    }
}
