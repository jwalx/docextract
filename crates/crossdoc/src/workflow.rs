use dx_contracts::{Severity, StageError, StageResult};
use dx_schema::RuleSpec;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// How a shared value is normalised and compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FieldKind {
    /// Document numbers and codes: spaces and punctuation ignored, look-alike
    /// characters (O/0, I/1, S/5) folded with a warning.
    Identifier,
    /// A set of identifiers (container numbers): compared as sets.
    IdentifierSet,
    /// Company names: legal suffixes (Ltd, Inc, GmbH...) ignored.
    Organisation,
    /// People's names: order, a missing part and initials tolerated.
    Person,
    Date,
    /// Money: compared with a tolerance, and only in the same currency.
    Amount,
    /// Counts and weights: compared with a tolerance.
    Quantity,
    /// Addresses: abbreviations unified; the house number must agree.
    Address,
    Text,
    /// Lists of rows (line items): rows matched on a key, columns compared.
    Table,
}

impl FieldKind {
    pub fn as_str(self) -> &'static str {
        match self {
            FieldKind::Identifier => "identifier",
            FieldKind::IdentifierSet => "identifier_set",
            FieldKind::Organisation => "organisation",
            FieldKind::Person => "person",
            FieldKind::Date => "date",
            FieldKind::Amount => "amount",
            FieldKind::Quantity => "quantity",
            FieldKind::Address => "address",
            FieldKind::Text => "text",
            FieldKind::Table => "table",
        }
    }
    /// Default severity of a mismatch or missing value.
    pub fn default_severity(self) -> Severity {
        match self {
            FieldKind::Person | FieldKind::Organisation | FieldKind::Address | FieldKind::Text => {
                Severity::Low
            }
            _ => Severity::High,
        }
    }
}

/// A document slot in a workflow.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct SlotDef {
    pub slot: String,
    /// Catalog type ids the slot accepts.
    pub types: Vec<String>,
    #[serde(default = "yes")]
    pub required: bool,
    /// `1`, `0..1`, `1..3` or `1..n`.
    #[serde(default = "one")]
    pub count: String,
}

impl SlotDef {
    /// Upper bound on documents, `None` for unbounded.
    pub fn max(&self) -> Option<usize> {
        let hi = self.count.rsplit("..").next().unwrap_or("1");
        if hi == "n" {
            None
        } else {
            hi.trim().parse().ok().or(Some(1))
        }
    }
}

fn yes() -> bool {
    true
}
fn one() -> String {
    "1".into()
}

/// A field reference: `slot.path`, or several parts joined with spaces.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(untagged)]
pub enum FieldSpec {
    Path(String),
    Join { join: Vec<String> },
}

impl FieldSpec {
    pub fn slot(&self) -> &str {
        let p = match self {
            FieldSpec::Path(p) => p.as_str(),
            FieldSpec::Join { join } => join.first().map(String::as_str).unwrap_or(""),
        };
        p.split_once('.').map(|(s, _)| s).unwrap_or(p)
    }
}

/// `0.01`, `"0.01"` or `"0.5%"`; for dates, a number of days.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(untagged)]
pub enum Tolerance {
    Number(f64),
    Text(String),
}

impl Tolerance {
    /// Absolute tolerance given the two values compared.
    pub fn absolute(&self, a: f64, b: f64) -> f64 {
        match self {
            Tolerance::Number(n) => *n,
            Tolerance::Text(t) => match t.trim().strip_suffix('%') {
                Some(p) => a.abs().max(b.abs()) * p.trim().parse::<f64>().unwrap_or(0.0) / 100.0,
                None => t.trim().parse().unwrap_or(0.0),
            },
        }
    }
}

/// A value the workflow's documents must share.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Link {
    pub concept: String,
    pub kind: FieldKind,
    pub fields: Vec<FieldSpec>,
    #[serde(default)]
    pub tolerance: Option<Tolerance>,
    #[serde(default)]
    pub severity: Option<Severity>,
    /// Tables: the column that identifies a row, per slot.
    #[serde(default)]
    pub key: BTreeMap<String, String>,
    /// Tables: columns to compare, per slot (`quantity: {invoice: quantity, delivery: quantity_delivered}`).
    #[serde(default)]
    pub compare: BTreeMap<String, BTreeMap<String, String>>,
}

/// A workflow: the documents a process needs and what they must agree on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Workflow {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub documents: Vec<SlotDef>,
    #[serde(default)]
    pub links: Vec<Link>,
    /// Rules over `{slot: data, <slot>_all: [data...], case_date}`.
    #[serde(default)]
    pub rules: Vec<RuleSpec>,
}

impl Workflow {
    pub fn from_yaml(text: &str) -> StageResult<Self> {
        let w: Workflow = serde_yaml::from_str(text)
            .map_err(|e| StageError::InvalidInput(format!("workflow: {e}")))?;
        w.check()?;
        Ok(w)
    }

    pub fn load(path: &std::path::Path) -> StageResult<Self> {
        let t = std::fs::read_to_string(path)
            .map_err(|e| StageError::InvalidInput(format!("{}: {e}", path.display())))?;
        Self::from_yaml(&t)
    }

    fn check(&self) -> StageResult<()> {
        for l in &self.links {
            for f in &l.fields {
                if !self.documents.iter().any(|s| s.slot == f.slot()) {
                    return Err(StageError::InvalidInput(format!(
                        "link {} refers to unknown slot {}",
                        l.concept,
                        f.slot()
                    )));
                }
            }
            if l.kind == FieldKind::Table && l.key.is_empty() {
                return Err(StageError::InvalidInput(format!(
                    "table link {} needs a key per slot",
                    l.concept
                )));
            }
        }
        for r in &self.rules {
            dx_verify::rules::parse(&r.expr)
                .map_err(|e| StageError::InvalidInput(format!("rule {}: {e}", r.id)))?;
        }
        Ok(())
    }

    /// The slot that takes a document of `type_id`.
    pub fn slot_for(&self, type_id: &str) -> Option<&SlotDef> {
        self.documents
            .iter()
            .find(|s| s.types.iter().any(|t| t == type_id))
    }
}
