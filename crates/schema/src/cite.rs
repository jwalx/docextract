use crate::leaves::schema_type;
use dx_contracts::DraftField;
use serde_json::{Map, Value, json};

/// Keywords llama.cpp's JSON-Schema-to-grammar converter handles reliably.
/// Everything else is dropped from the cited schema and checked afterwards
/// against the full schema instead.
const SCALAR_KEEP: &[&str] = &["enum", "const", "description"];

/// Builds the cited schema: same shape, each leaf replaced by
/// `{"value": <nullable leaf>, "src": [string]}`, every property required and
/// no additional properties, so the model must answer for every field.
pub fn cite_schema(s: &Value) -> Value {
    match schema_type(s).as_deref() {
        Some("object") => {
            let mut props = Map::new();
            if let Some(p) = s.get("properties").and_then(Value::as_object) {
                for (k, v) in p {
                    props.insert(k.clone(), cite_schema(v));
                }
            }
            let required: Vec<Value> = props.keys().map(|k| Value::String(k.clone())).collect();
            json!({"type": "object", "properties": props, "required": required, "additionalProperties": false})
        }
        Some("array") => {
            let items = s.get("items").cloned().unwrap_or(Value::Null);
            if schema_type(&items).as_deref() == Some("object") {
                let mut a = json!({"type": "array", "items": cite_schema(&items)});
                if let Some(m) = s.get("maxItems") {
                    a["maxItems"] = m.clone();
                }
                a
            } else {
                cited_leaf(json!({"type": ["array", "null"], "items": scalar(&items)}))
            }
        }
        _ => cited_leaf(nullable(scalar(s))),
    }
}

fn cited_leaf(value: Value) -> Value {
    json!({
        "type": "object",
        "properties": {
            "value": value,
            "src": {"type": "array", "items": {"type": "string"}, "maxItems": 6}
        },
        "required": ["value", "src"],
        "additionalProperties": false
    })
}

/// A grammar-safe scalar: its type plus enum/const and date formats.
fn scalar(s: &Value) -> Value {
    let t = schema_type(s).unwrap_or_else(|| "string".into());
    let mut out = Map::new();
    out.insert("type".into(), Value::String(t.clone()));
    for k in SCALAR_KEEP {
        if let Some(v) = s.get(*k) {
            out.insert((*k).into(), v.clone());
        }
    }
    // Date formats are safe and help the grammar; others are validated later.
    if t == "string" {
        if let Some(f) = s.get("format").and_then(Value::as_str) {
            if matches!(f, "date" | "time" | "date-time") {
                out.insert("format".into(), Value::String(f.into()));
            }
        }
    }
    Value::Object(out)
}

fn nullable(mut s: Value) -> Value {
    if let Some(enum_vals) = s.get_mut("enum").and_then(Value::as_array_mut) {
        if !enum_vals.contains(&Value::Null) {
            enum_vals.push(Value::Null);
        }
    }
    let t = s["type"].clone();
    s["type"] = json!([t, "null"]);
    s
}

/// Splits a cited reply into plain data and one [`DraftField`] per leaf, with
/// concrete paths (`items[0].amount`). `schema` is the original (uncited)
/// schema. Missing parts become null.
pub fn uncite(schema: &Value, reply: &Value) -> (Value, Vec<DraftField>) {
    let mut drafts = Vec::new();
    let data = walk(schema, reply, "", &mut drafts);
    (data, drafts)
}

fn walk(s: &Value, r: &Value, path: &str, drafts: &mut Vec<DraftField>) -> Value {
    match schema_type(s).as_deref() {
        Some("object") => {
            let mut m = Map::new();
            if let Some(props) = s.get("properties").and_then(Value::as_object) {
                for (k, v) in props {
                    let p = if path.is_empty() {
                        k.clone()
                    } else {
                        format!("{path}.{k}")
                    };
                    m.insert(
                        k.clone(),
                        walk(v, r.get(k).unwrap_or(&Value::Null), &p, drafts),
                    );
                }
            }
            Value::Object(m)
        }
        Some("array") => {
            let items = s.get("items").cloned().unwrap_or(Value::Null);
            if schema_type(&items).as_deref() == Some("object") {
                let arr = r.as_array().cloned().unwrap_or_default();
                Value::Array(
                    arr.iter()
                        .enumerate()
                        .map(|(i, item)| walk(&items, item, &format!("{path}[{i}]"), drafts))
                        .collect(),
                )
            } else {
                take_leaf(r, path, drafts)
            }
        }
        _ => take_leaf(r, path, drafts),
    }
}

fn take_leaf(r: &Value, path: &str, drafts: &mut Vec<DraftField>) -> Value {
    // Accept a cited leaf, or a bare value from a model that ignored citing.
    let (value, src) = match r {
        Value::Object(o) if o.contains_key("value") => (
            o.get("value").cloned().unwrap_or(Value::Null),
            o.get("src")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default(),
        ),
        other => (other.clone(), Vec::new()),
    };
    drafts.push(DraftField {
        path: path.to_string(),
        value: value.clone(),
        src,
        token_prob: None,
    });
    value
}
