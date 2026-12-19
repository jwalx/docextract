use dx_contracts::{StageError, StageResult};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A business rule from the schema's `x-rules` list.
///
/// ```yaml
/// x-rules:
///   - id: total_matches_lines
///     expr: "sum(line_items[].amount) + tax == total"
///     tolerance: 0.01
///     message: "Line items plus tax should equal the total"
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuleSpec {
    pub id: String,
    pub expr: String,
    #[serde(default)]
    pub message: Option<String>,
    /// Absolute tolerance for numeric equality.
    #[serde(default)]
    pub tolerance: Option<f64>,
}

pub(crate) fn parse(schema: &Value) -> StageResult<Vec<RuleSpec>> {
    match schema.get("x-rules") {
        None | Some(Value::Null) => Ok(vec![]),
        Some(v) => {
            let rules: Vec<RuleSpec> = serde_json::from_value(v.clone())
                .map_err(|e| StageError::InvalidInput(format!("x-rules: {e}")))?;
            let mut seen = std::collections::HashSet::new();
            for r in &rules {
                if !seen.insert(&r.id) {
                    return Err(StageError::InvalidInput(format!(
                        "duplicate rule id {}",
                        r.id
                    )));
                }
            }
            Ok(rules)
        }
    }
}
