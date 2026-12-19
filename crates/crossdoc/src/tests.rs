use super::*;
use serde_json::json;

const WF: &str = r#"
id: supplier_payment
name: Supplier payment
documents:
  - {slot: purchase_order, types: [purchase_order], required: true, count: '1'}
  - {slot: invoice, types: [invoice], required: true, count: '1'}
  - {slot: delivery, types: [delivery_note], required: true, count: '1'}
  - {slot: grn, types: [goods_received_note], required: false, count: '0..1'}
links:
  - {concept: supplier_name, kind: organisation, fields: [purchase_order.supplier_name, invoice.supplier_name, delivery.supplier_name]}
  - {concept: po_number, kind: identifier, fields: [purchase_order.po_number, invoice.po_reference, delivery.po_reference]}
  - {concept: order_total, kind: amount, tolerance: 0.5%, fields: [purchase_order.total, invoice.total]}
  - concept: items
    kind: table
    fields: [purchase_order.line_items, invoice.line_items]
    key: {purchase_order: description, invoice: description}
    compare:
      quantity: {purchase_order: quantity, invoice: quantity}
rules:
  - {id: invoice_within_po_total, expr: "invoice.total <= purchase_order.total * 1.02"}
  - {id: invoice_after_order, expr: "d(invoice.invoice_date) >= d(purchase_order.order_date)"}
  - {id: grn_recent, expr: "days(grn.date, case_date) <= 30"}
"#;

fn doc(id: &str, label: &str, data: Value) -> CaseInput {
    CaseInput {
        document_id: id.into(),
        label: label.into(),
        slot: None,
        data,
        fields: Default::default(),
    }
}

#[test]
fn checks_a_three_way_match() {
    let wf = Workflow::from_yaml(WF).unwrap();
    let docs = vec![
        doc(
            "po",
            "purchase_order",
            json!({"supplier_name": "Acme Industries Pvt. Ltd.", "po_number": "PO-7781", "total": 1000.0, "order_date": "2026-01-02",
            "line_items": [{"description": "Bolt", "quantity": 4}, {"description": "Nut", "quantity": 8}]}),
        ),
        doc(
            "inv",
            "invoice",
            json!({"supplier_name": "ACME INDUSTRIES PRIVATE LIMITED", "po_reference": "PO 778I", "total": 1004.0, "invoice_date": "05/01/2026",
            "line_items": [{"description": "bolt", "quantity": 4}, {"description": "Nut", "quantity": 6}]}),
        ),
        doc(
            "dn",
            "delivery_note",
            json!({"supplier_name": "Acme Industries", "po_reference": "PO-7781"}),
        ),
        doc("x", "unknown", json!({})),
    ];
    let r = check_case(&wf, "c1", Some("2026-01-20"), &docs);
    let f = |c: &str| r.flags.iter().find(|x| x.concept == c).unwrap();
    assert_eq!(f("supplier_name").status, FlagStatus::Match);
    assert_eq!(f("po_number").status, FlagStatus::Match);
    assert_eq!(
        f("po_number").warnings,
        vec!["lookalike_characters".to_string()]
    );
    assert_eq!(f("order_total").status, FlagStatus::Match);
    assert_eq!(f("items").status, FlagStatus::Mismatch);
    assert_eq!(r.rules[0].passed, Some(true));
    assert_eq!(r.rules[1].passed, Some(true));
    assert_eq!(r.rules[2].passed, None, "no GRN: rule cannot run");
    assert_eq!(r.slots["grn"], SlotState::NotProvided);
    assert_eq!(r.completeness.unknown_documents, vec!["x".to_string()]);
    assert_eq!(r.status, CaseStatus::NeedsReview);
}

#[test]
fn odd_one_out_and_incomplete() {
    let wf = Workflow::from_yaml(WF).unwrap();
    let docs = vec![
        doc("po", "purchase_order", json!({"po_number": "PO-1"})),
        doc("inv", "invoice", json!({"po_reference": "PO-1"})),
        doc("dn", "delivery_note", json!({"po_reference": "PO-9"})),
    ];
    let r = check_case(&wf, "c", None, &docs);
    let po = r.flags.iter().find(|x| x.concept == "po_number").unwrap();
    assert_eq!(po.disagreeing_documents, vec!["dn".to_string()]);
    assert_eq!(po.severity, Some(Severity::High));
    let r2 = check_case(&wf, "c", None, &docs[..1]);
    assert_eq!(r2.status, CaseStatus::Incomplete);
    assert_eq!(
        r2.completeness.missing_required,
        vec!["invoice".to_string(), "delivery".to_string()]
    );
}

#[test]
fn comparisons_by_kind() {
    use FieldKind::*;
    let c = |k, a: Value, b: Value| compare(k, &a, &b, None, None, None).0;
    assert_eq!(
        c(
            Person,
            json!("Quinlan, Vera Anne"),
            json!("VERA ANNE QUINLAN")
        ),
        FlagStatus::Match
    );
    assert_eq!(
        c(Person, json!("Vera Quinlan"), json!("Vera Anne Quinlan")),
        FlagStatus::PartialMatch
    );
    assert_eq!(
        c(
            Person,
            json!("Vera Anne Quimlan"),
            json!("Vera Anne Quinlan")
        ),
        FlagStatus::Mismatch
    );
    assert_eq!(
        c(Date, json!("2025-04-03"), json!("03/04/2025")),
        FlagStatus::Match
    );
    assert_eq!(
        c(
            Address,
            json!("12 Main Road, Pune"),
            json!("12 Main Rd Pune")
        ),
        FlagStatus::Match
    );
    assert_eq!(
        c(
            Address,
            json!("14 Main Road, Pune"),
            json!("12 Main Rd Pune")
        ),
        FlagStatus::Mismatch
    );
    assert_eq!(
        c(
            IdentifierSet,
            json!(["MSCU1234565", "TGHU0000001"]),
            json!(["TGHU0000001", "MSCU1234565"])
        ),
        FlagStatus::Match
    );
    let cur = compare(
        Amount,
        &json!(10),
        &json!(10),
        None,
        Some("USD"),
        Some("EUR"),
    )
    .0;
    assert_eq!(cur, FlagStatus::NotComparable);
    assert!(Workflow::from_yaml("id: x\nname: x\ndocuments: []\nlinks: [{concept: a, kind: text, fields: [nope.f, nope.g]}]").is_err());
}
