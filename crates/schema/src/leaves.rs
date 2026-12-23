use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Value kind of a leaf field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeafKind {
    String,
    Number,
    Integer,
    Boolean,
    /// An array of scalars, extracted as one value.
    List,
}

impl LeafKind {
    pub fn as_str(self) -> &'static str {
        match self {
            LeafKind::String => "string",
            LeafKind::Number => "number",
            LeafKind::Integer => "integer",
            LeafKind::Boolean => "boolean",
            LeafKind::List => "list",
        }
    }
}

/// One field the pipeline extracts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Leaf {
    /// Generic path: `vendor.name`, `line_items[].amount`.
    pub path: String,
    pub kind: LeafKind,
    pub description: Option<String>,
    /// JSON Schema `format` (`date`, `email`...) or DocExtract's own
    /// `x-format` (`amount`, `currency`, `iban`, `gstin`, `phone`, `percent`...).
    pub format: Option<String>,
    pub required: bool,
    pub enum_values: Vec<Value>,
    /// Inside an array of objects.
    pub repeated: bool,
}

/// The primary (non-null) type of a schema node.
pub fn schema_type(s: &Value) -> Option<String> {
    match s.get("type") {
        Some(Value::String(t)) => Some(t.clone()),
        Some(Value::Array(ts)) => ts
            .iter()
            .filter_map(Value::as_str)
            .find(|t| *t != "null")
            .map(str::to_string),
        _ => {
            if s.get("properties").is_some() {
                Some("object".into())
            } else if s.get("items").is_some() {
                Some("array".into())
            } else if let Some(any) = s
                .get("anyOf")
                .or_else(|| s.get("oneOf"))
                .and_then(Value::as_array)
            {
                any.iter().filter_map(schema_type).find(|t| t != "null")
            } else if s.get("enum").is_some() {
                Some("string".into())
            } else {
                None
            }
        }
    }
}

/// Lists every leaf of an object schema, depth first, in property order.
pub fn collect_leaves(schema: &Value) -> Vec<Leaf> {
    let mut out = Vec::new();
    walk(schema, "", true, false, &mut out);
    out
}

fn walk(s: &Value, path: &str, required: bool, repeated: bool, out: &mut Vec<Leaf>) {
    match schema_type(s).as_deref() {
        Some("object") => {
            let req: Vec<&str> = s
                .get("required")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            if let Some(props) = s.get("properties").and_then(Value::as_object) {
                for (k, v) in props {
                    let p = if path.is_empty() {
                        k.clone()
                    } else {
                        format!("{path}.{k}")
                    };
                    walk(v, &p, required && req.contains(&k.as_str()), repeated, out);
                }
            }
        }
        Some("array") => {
            let items = s.get("items").cloned().unwrap_or(Value::Null);
            if schema_type(&items).as_deref() == Some("object") {
                walk(&items, &format!("{path}[]"), required, true, out);
            } else {
                out.push(leaf(s, path, LeafKind::List, required, repeated));
            }
        }
        Some("number") => out.push(leaf(s, path, LeafKind::Number, required, repeated)),
        Some("integer") => out.push(leaf(s, path, LeafKind::Integer, required, repeated)),
        Some("boolean") => out.push(leaf(s, path, LeafKind::Boolean, required, repeated)),
        _ => out.push(leaf(s, path, LeafKind::String, required, repeated)),
    }
}

/// Whether a schema node accepts null (`"type": [..., "null"]` or an
/// `anyOf`/`oneOf` branch of type null).
pub fn nullable(s: &Value) -> bool {
    match s.get("type") {
        Some(Value::Array(ts)) => ts.iter().any(|t| t == "null"),
        Some(Value::String(t)) => t == "null",
        _ => s
            .get("anyOf")
            .or_else(|| s.get("oneOf"))
            .and_then(Value::as_array)
            .is_some_and(|a| a.iter().any(nullable)),
    }
}

fn leaf(s: &Value, path: &str, kind: LeafKind, required: bool, repeated: bool) -> Leaf {
    // A required key whose type allows null may be absent from the page:
    // it must be present in the output, but a null is not a missing value.
    let required = required && !nullable(s);
    let str_of = |k: &str| s.get(k).and_then(Value::as_str).map(str::to_string);
    Leaf {
        path: path.to_string(),
        kind,
        description: str_of("description"),
        format: str_of("x-format").or_else(|| str_of("format")),
        required,
        enum_values: s
            .get("enum")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default(),
        repeated,
    }
}
