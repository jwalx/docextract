//! Output schemas.
//!
//! A document type's output is a JSON Schema (draft 2020-12) written by the
//! user. This crate compiles it into what the pipeline needs:
//!
//! * a **cited schema** the LLM is forced into, where every leaf becomes
//!   `{"value": ..., "src": [line ids]}` so each value names the lines it came
//!   from, with only keywords llama.cpp's grammar converter handles;
//! * the list of **leaves** (field paths, types, descriptions, formats);
//! * a **field guide** for the prompt;
//! * the **business rules** from `x-rules`;
//! * a validator for the full original schema, run after extraction.

mod cite;
mod leaves;
mod paths;
mod rules;

pub use cite::{cite_schema, uncite};
pub use leaves::{Leaf, LeafKind, collect_leaves, schema_type};
pub use paths::{Step, dotted, get_at, parse_path, pointer, set_at, values_at};
pub use rules::RuleSpec;

use dx_contracts::{StageError, StageResult};
use serde_json::{Map, Value};

/// A compiled output schema for one document type.
#[derive(Clone)]
pub struct CompiledSchema {
    /// The user's schema as given (with local `$ref`s resolved).
    pub original: Value,
    /// The grammar-safe cited schema sent to the LLM.
    pub cited: Value,
    pub leaves: Vec<Leaf>,
    pub rules: Vec<RuleSpec>,
    validator: std::sync::Arc<jsonschema::Validator>,
}

impl std::fmt::Debug for CompiledSchema {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CompiledSchema")
            .field("leaves", &self.leaves.len())
            .field("rules", &self.rules.len())
            .finish()
    }
}

impl CompiledSchema {
    /// Compiles a schema. Fails when it is not a valid JSON Schema, when its
    /// root is not an object, or when a rule is malformed.
    pub fn compile(schema: &Value) -> StageResult<Self> {
        let resolved = resolve_refs(schema, schema, 0)?;
        if resolved.get("type").and_then(Value::as_str) != Some("object") {
            return Err(StageError::InvalidInput(
                "the schema root must be an object".into(),
            ));
        }
        // Optional fields that were not found come back as null, so the
        // validator accepts null wherever the schema does not require a value.
        let validator = jsonschema::validator_for(&optional_nullable(&resolved))
            .map_err(|e| StageError::InvalidInput(format!("invalid JSON Schema: {e}")))?;
        let leaves = collect_leaves(&resolved);
        if leaves.is_empty() {
            return Err(StageError::InvalidInput("the schema has no fields".into()));
        }
        let rules = rules::parse(&resolved)?;
        let cited = cite_schema(&resolved);
        Ok(Self {
            original: resolved,
            cited,
            leaves,
            rules,
            validator: std::sync::Arc::new(validator),
        })
    }

    /// Parses YAML or JSON text and compiles it.
    pub fn from_text(text: &str) -> StageResult<Self> {
        let v: Value = serde_yaml::from_str(text)
            .map_err(|e| StageError::InvalidInput(format!("schema text: {e}")))?;
        Self::compile(&v)
    }

    /// Validates data against the full original schema. Returns readable
    /// errors with their JSON pointer.
    pub fn validate(&self, data: &Value) -> Vec<String> {
        self.validator
            .iter_errors(data)
            .map(|e| {
                let at = e.instance_path().to_string();
                if at.is_empty() {
                    e.to_string()
                } else {
                    format!("{at}: {e}")
                }
            })
            .collect()
    }

    /// Data with every field present and null (arrays empty). Used when a
    /// page or document yields nothing, so the output shape never changes.
    pub fn null_skeleton(&self) -> Value {
        skeleton(&self.original)
    }

    /// The cited schema restricted to the given top-level fields, for
    /// re-extracting only some fields from a re-read region.
    pub fn cited_subset(&self, top_level: &[&str]) -> Value {
        let mut s = self.cited.clone();
        if let Some(props) = s.get_mut("properties").and_then(Value::as_object_mut) {
            props.retain(|k, _| top_level.contains(&k.as_str()));
        }
        s["required"] = Value::Array(
            top_level
                .iter()
                .map(|k| Value::String(k.to_string()))
                .collect(),
        );
        s
    }

    /// The field guide the extraction prompt shows: one line per leaf.
    pub fn field_guide(&self) -> String {
        let mut out = String::new();
        for l in &self.leaves {
            out.push_str("- ");
            out.push_str(&l.path);
            out.push_str(" (");
            out.push_str(l.kind.as_str());
            if let Some(f) = &l.format {
                out.push_str(", ");
                out.push_str(f);
            }
            if l.required {
                out.push_str(", required");
            }
            out.push(')');
            if let Some(d) = &l.description {
                out.push_str(": ");
                out.push_str(d);
            }
            if !l.enum_values.is_empty() {
                let vals: Vec<String> = l.enum_values.iter().map(|v| v.to_string()).collect();
                out.push_str(&format!(" One of: {}.", vals.join(", ")));
            }
            out.push('\n');
        }
        out
    }

    /// Splits a cited reply into data and drafts (see [`uncite`]).
    pub fn uncite(&self, reply: &Value) -> (Value, Vec<dx_contracts::DraftField>) {
        uncite(&self.original, reply)
    }

    /// Top-level property names, in schema order.
    pub fn top_level(&self) -> Vec<String> {
        self.original
            .get("properties")
            .and_then(Value::as_object)
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default()
    }

    /// The leaf spec for a concrete path such as `items[2].amount`.
    pub fn leaf_for(&self, concrete_path: &str) -> Option<&Leaf> {
        let generic = generic_path(concrete_path);
        self.leaves.iter().find(|l| l.path == generic)
    }

    /// Stable hash of the schema, used in cache keys.
    pub fn hash(&self) -> String {
        dx_contracts::json_hash(&self.original)
    }
}

/// `items[2].amount` → `items[].amount`.
pub fn generic_path(p: &str) -> String {
    let mut out = String::with_capacity(p.len());
    let mut in_idx = false;
    for c in p.chars() {
        match c {
            '[' => {
                in_idx = true;
                out.push('[');
            }
            ']' => {
                in_idx = false;
                out.push(']');
            }
            _ if in_idx => {}
            _ => out.push(c),
        }
    }
    out
}

fn skeleton(s: &Value) -> Value {
    match leaves::schema_type(s).as_deref() {
        Some("object") => {
            let mut m = Map::new();
            if let Some(props) = s.get("properties").and_then(Value::as_object) {
                for (k, v) in props {
                    m.insert(k.clone(), skeleton(v));
                }
            }
            Value::Object(m)
        }
        Some("array") => Value::Array(vec![]),
        _ => Value::Null,
    }
}

/// Lets every non-required property also be null.
fn optional_nullable(s: &Value) -> Value {
    let mut out = s.clone();
    if let Some(o) = out.as_object_mut() {
        let required: Vec<String> = o
            .get("required")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        if let Some(props) = o.get_mut("properties").and_then(Value::as_object_mut) {
            for (k, v) in props.iter_mut() {
                let inner = optional_nullable(v);
                *v = if required.contains(k) {
                    inner
                } else {
                    serde_json::json!({"anyOf": [inner, {"type": "null"}]})
                };
            }
        }
        if let Some(items) = o.get_mut("items") {
            *items = optional_nullable(items);
        }
    }
    out
}

/// Inlines local `$ref`s (`#/$defs/x`, `#/definitions/x`). Remote refs and
/// recursion deeper than 16 levels are rejected.
fn resolve_refs(node: &Value, root: &Value, depth: usize) -> StageResult<Value> {
    if depth > 16 {
        return Err(StageError::InvalidInput(
            "schema $ref nesting is too deep or recursive".into(),
        ));
    }
    match node {
        Value::Object(m) => {
            if let Some(r) = m.get("$ref").and_then(Value::as_str) {
                let target = r
                    .strip_prefix('#')
                    .and_then(|p| root.pointer(p))
                    .ok_or_else(|| {
                        StageError::InvalidInput(format!("unsupported or missing $ref {r}"))
                    })?;
                let mut merged = resolve_refs(target, root, depth + 1)?;
                // Sibling keywords (such as a description) override the target.
                if let Value::Object(mm) = &mut merged {
                    for (k, v) in m.iter().filter(|(k, _)| *k != "$ref") {
                        mm.insert(k.clone(), resolve_refs(v, root, depth + 1)?);
                    }
                }
                return Ok(merged);
            }
            let mut out = Map::new();
            for (k, v) in m {
                if k == "$defs" || k == "definitions" {
                    continue;
                }
                out.insert(k.clone(), resolve_refs(v, root, depth)?);
            }
            Ok(Value::Object(out))
        }
        Value::Array(a) => Ok(Value::Array(
            a.iter()
                .map(|v| resolve_refs(v, root, depth))
                .collect::<StageResult<_>>()?,
        )),
        _ => Ok(node.clone()),
    }
}

#[cfg(test)]
mod tests;
