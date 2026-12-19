use super::*;
use serde_json::json;

fn invoice() -> Value {
    json!({
        "type": "object",
        "required": ["invoice_number", "total"],
        "$defs": {"money": {"type": "number", "x-format": "amount"}},
        "properties": {
            "invoice_number": {"type": "string", "description": "Invoice id as printed"},
            "invoice_date": {"type": "string", "format": "date"},
            "currency": {"type": "string", "enum": ["USD", "EUR", "INR"]},
            "total": {"$ref": "#/$defs/money", "minimum": 0},
            "vendor": {"type": "object", "properties": {"name": {"type": "string"}}},
            "line_items": {"type": "array", "items": {"type": "object", "properties": {
                "description": {"type": "string"},
                "amount": {"$ref": "#/$defs/money"}
            }}},
            "tags": {"type": "array", "items": {"type": "string"}}
        },
        "x-rules": [{"id": "t", "expr": "sum(line_items[].amount) == total", "tolerance": 0.01}]
    })
}

#[test]
fn compiles_leaves_and_rules() {
    let c = CompiledSchema::compile(&invoice()).unwrap();
    let paths: Vec<&str> = c.leaves.iter().map(|l| l.path.as_str()).collect();
    assert_eq!(
        paths,
        vec![
            "invoice_number",
            "invoice_date",
            "currency",
            "total",
            "vendor.name",
            "line_items[].description",
            "line_items[].amount",
            "tags"
        ]
    );
    assert!(c.leaves[0].required);
    assert!(!c.leaves[1].required);
    assert_eq!(c.leaves[3].format.as_deref(), Some("amount"));
    assert_eq!(c.rules.len(), 1);
    assert!(
        c.field_guide()
            .contains("- currency (string): ".trim_end_matches(": "))
    );
}

#[test]
fn cited_schema_is_grammar_safe() {
    let c = CompiledSchema::compile(&invoice()).unwrap();
    let total = &c.cited["properties"]["total"];
    assert_eq!(
        total["properties"]["value"]["type"],
        json!(["number", "null"])
    );
    assert!(total["properties"]["value"].get("minimum").is_none());
    assert_eq!(c.cited["additionalProperties"], json!(false));
    let cur = &c.cited["properties"]["currency"]["properties"]["value"];
    assert!(cur["enum"].as_array().unwrap().contains(&Value::Null));
    assert!(
        serde_json::to_string(&c.cited)
            .unwrap()
            .find("$ref")
            .is_none()
    );
}

#[test]
fn uncite_flattens_and_keeps_citations() {
    let c = CompiledSchema::compile(&invoice()).unwrap();
    let reply = json!({
        "invoice_number": {"value": "INV-7", "src": ["B2.1"]},
        "total": {"value": 120.0, "src": ["B9.r4c2"]},
        "line_items": [{"description": {"value": "Bolt", "src": ["B9.r1c0"]}, "amount": {"value": 120.0, "src": []}}]
    });
    let (data, drafts) = uncite(&c.original, &reply);
    assert_eq!(data["invoice_number"], "INV-7");
    assert_eq!(data["vendor"]["name"], Value::Null);
    assert_eq!(data["line_items"][0]["amount"], 120.0);
    let li = drafts
        .iter()
        .find(|d| d.path == "line_items[0].description")
        .unwrap();
    assert_eq!(li.src, vec!["B9.r1c0".to_string()]);
    assert!(c.validate(&data).is_empty(), "{:?}", c.validate(&data));
}

#[test]
fn validation_reports_paths() {
    let c = CompiledSchema::compile(&invoice()).unwrap();
    let errs = c.validate(&json!({"invoice_number": "x", "total": -5}));
    assert_eq!(errs.len(), 1);
    assert!(errs[0].starts_with("/total"), "{errs:?}");
}

#[test]
fn skeleton_and_generic_paths() {
    let c = CompiledSchema::compile(&invoice()).unwrap();
    let sk = c.null_skeleton();
    assert_eq!(sk["line_items"], json!([]));
    assert_eq!(sk["vendor"]["name"], Value::Null);
    assert_eq!(generic_path("line_items[12].amount"), "line_items[].amount");
    assert_eq!(
        c.leaf_for("line_items[3].amount").unwrap().kind,
        LeafKind::Number
    );
}

#[test]
fn rejects_bad_schemas() {
    assert!(CompiledSchema::compile(&json!({"type": "string"})).is_err());
    assert!(
        CompiledSchema::compile(
            &json!({"type": "object", "properties": {"a": {"$ref": "http://x"}}})
        )
        .is_err()
    );
    assert!(CompiledSchema::compile(&json!({"type": "object", "properties": {}})).is_err());
}

#[test]
fn required_but_nullable_is_not_required_for_review() {
    let c = CompiledSchema::compile(
        &json!({"type": "object", "required": ["a", "b"], "properties": {
        "a": {"type": ["string", "null"]}, "b": {"type": "string"}}}),
    )
    .unwrap();
    assert!(!c.leaves[0].required);
    assert!(c.leaves[1].required);
    assert!(c.validate(&json!({"a": null, "b": "x"})).is_empty());
}
