use super::*;
use serde_json::json;

const WF: &str = r#"
id: purchase_to_pay
name: Purchase to pay
slots:
  - {id: po, type: purchase_order}
  - {id: invoice, type: invoice}
  - {id: grn, type: goods_receipt, required: false}
shared_fields:
  - concept: po_number
    kind: identifier
    sources: [{slot: po, field: po_number}, {slot: invoice, field: po_number}]
  - concept: vendor
    kind: organisation
    severity: medium
    sources: [{slot: po, field: vendor.name}, {slot: invoice, field: vendor.name}]
  - concept: amount
    kind: amount
    tolerance: 0.01
    sources: [{slot: po, field: total}, {slot: invoice, field: total}]
  - concept: received
    kind: date
    required: false
    sources: [{slot: grn, field: date}, {slot: invoice, field: delivery_date}]
rules:
  - {id: invoice_within_po, expr: "invoice.total <= po.total"}
"#;

fn result(data: serde_json::Value) -> ExtractionResult {
    ExtractionResult {
        document_id: "d".into(),
        data,
        fields: Default::default(),
        needs_review: vec![],
        validation: Default::default(),
        classification: None,
        pages: vec![],
        timings_ms: Default::default(),
        mode: Mode::Accurate,
        model_set: ModelSet::Open,
        partial: false,
        version: "test".into(),
    }
}

#[test]
fn flags_shared_values() {
    let wf = Workflow::from_yaml(WF).unwrap();
    let po = result(json!({"po_number": "PO-7781", "vendor": {"name": "Acme Industries Pvt. Ltd."}, "total": 1200.0}));
    let inv = result(json!({"po_number": "po 7781", "vendor": {"name": "ACME INDUSTRIES PRIVATE LIMITED"}, "total": 1250.0}));
    let docs = vec![
        SlotDoc { slot: "po", document_id: "doc-po", result: &po },
        SlotDoc { slot: "invoice", document_id: "doc-inv", result: &inv },
    ];
    let flags = check_shared(&wf, &docs);
    let get = |c: &str| flags.iter().find(|f| f.concept == c).unwrap();
    assert_eq!(get("po_number").status, FlagStatus::Match);
    assert_eq!(get("vendor").status, FlagStatus::Match);
    assert_eq!(get("amount").status, FlagStatus::Mismatch);
    assert_eq!(get("amount").severity, Severity::High);
    assert!(!get("amount").confirmed, "no field confidences were given");
    assert_eq!(get("received").status, FlagStatus::Missing);
    assert_eq!(get("received").severity, Severity::Low);
    let rules = check_rules(&wf.rules, &docs);
    assert!(!rules[0].passed);
}

#[test]
fn comparisons_by_kind() {
    let sf = |kind| SharedField { concept: "c".into(), kind, sources: vec![], tolerance: None, tolerance_pct: Some(0.01), severity: Severity::High, required: true };
    assert_eq!(compare_values(&sf(FieldKind::Amount), &json!(100.0), &json!("100.50")), Comparison::Match);
    assert_eq!(compare_values(&sf(FieldKind::Date), &json!("2025-04-03"), &json!("03/04/2025")), Comparison::Match);
    assert_eq!(compare_values(&sf(FieldKind::Identifier), &json!("INV-10023"), &json!("INV-10028")), Comparison::Partial);
    assert_eq!(compare_values(&sf(FieldKind::Person), &json!("J. Smith"), &json!("John Smith")), Comparison::Partial);
    assert_eq!(compare_values(&sf(FieldKind::Address), &json!("12 Main Street, Pune"), &json!("12 Main St Pune")), Comparison::Match);
    assert_eq!(compare_values(&sf(FieldKind::Organisation), &json!("Acme"), &json!("Globex")), Comparison::Mismatch);
}

#[test]
fn slots_and_validation() {
    let wf = Workflow::from_yaml(WF).unwrap();
    let mut assigned = BTreeMap::new();
    assigned.insert("invoice".to_string(), vec!["d1".to_string()]);
    let st = slot_status(&wf, &assigned);
    assert!(!st.iter().find(|s| s.slot == "po").unwrap().ok);
    assert!(st.iter().find(|s| s.slot == "grn").unwrap().ok);
    assert!(Workflow::from_yaml("id: x\nname: x\nslots: []\nshared_fields: [{concept: a, kind: text, sources: [{slot: nope, field: f}]}]").is_err());
}
