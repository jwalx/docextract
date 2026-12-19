use super::*;
use serde_json::json;

fn page() -> PageModel {
    let line = |id: &str, text: &str, y: f32, conf: f32| Line {
        id: id.into(),
        text: text.into(),
        bbox: BBox::new(50.0, y, 400.0, y + 12.0),
        words: vec![Word::ocr(text, BBox::new(50.0, y, 400.0, y + 12.0), conf)],
        key_value: true,
    };
    PageModel {
        document_id: "d".into(),
        number: 1,
        width: 600.0,
        height: 800.0,
        text_source: TextSourceMix::Ocr,
        ocr_mean_confidence: Some(0.95),
        image_ref: None,
        blocks: vec![Block {
            id: "B1".into(),
            kind: BlockKind::KeyValue,
            bbox: BBox::new(50.0, 100.0, 400.0, 200.0),
            order: 0,
            lines: vec![
                line("B1.1", "Invoice No: INV-2024-0042", 100.0, 0.98),
                line("B1.2", "Date: 03/04/2025", 120.0, 0.97),
                line("B1.3", "Subtotal 1,200.00", 140.0, 0.96),
                line("B1.4", "Total: 1,320.00", 160.0, 0.95),
            ],
            table: None,
            layout_score: 0.9,
            level: None,
        }],
        warnings: vec![],
    }
}

fn schema() -> CompiledSchema {
    CompiledSchema::compile(&json!({
        "type": "object",
        "required": ["invoice_number", "total"],
        "properties": {
            "invoice_number": {"type": "string"},
            "invoice_date": {"type": "string", "format": "date"},
            "subtotal": {"type": "number", "x-format": "amount"},
            "total": {"type": "number", "x-format": "amount", "minimum": 0},
            "po_number": {"type": "string"}
        },
        "x-rules": [{"id": "total_ge_subtotal", "expr": "total >= subtotal"}]
    }))
    .unwrap()
}

fn draft(path: &str, v: Value, src: &[&str]) -> DraftField {
    DraftField {
        path: path.into(),
        value: v,
        src: src.iter().map(|s| s.to_string()).collect(),
        token_prob: Some(0.98),
    }
}

#[test]
fn grounded_values_score_high_and_normalise() {
    let drafts = DraftFields {
        page: 1,
        fields: vec![
            draft("invoice_number", json!("INV-2024-0042"), &["B1.1"]),
            draft("invoice_date", json!("03/04/2025"), &["B1.2"]),
            draft("subtotal", json!("1,200.00"), &["B1.3"]),
            draft("total", json!(1320.0), &["B1.4"]),
            draft("po_number", Value::Null, &[]),
        ],
        raw: Value::Null,
    };
    let (r, weak) = verify_page(&page(), &schema(), &drafts, &VerifyOptions::default());
    assert_eq!(r.data["invoice_date"], json!("2025-04-03"));
    assert_eq!(r.data["subtotal"], json!(1200.0));
    assert!(
        r.validation.schema_valid,
        "{:?}",
        r.validation.schema_errors
    );
    assert!(r.validation.checks.iter().all(|c| c.passed));
    let inv = &r.fields["invoice_number"];
    assert!(inv.confidence > 0.9, "{inv:?}");
    assert_eq!(inv.line_ids, vec!["B1.1".to_string()]);
    // The date is ambiguous (03/04) so it is penalised but still found.
    assert!(r.fields["invoice_date"].confidence < inv.confidence);
    // Optional and not found: not weak.
    assert!(!weak.contains(&"po_number".to_string()));
}

#[test]
fn wrong_citation_is_recovered_and_hallucinations_are_weak() {
    let drafts = DraftFields {
        page: 1,
        fields: vec![
            draft("invoice_number", json!("INV-2024-0042"), &["B1.4"]),
            draft("total", json!(9999.0), &["B1.4"]),
        ],
        raw: Value::Null,
    };
    let (r, weak) = verify_page(&page(), &schema(), &drafts, &VerifyOptions::default());
    assert_eq!(
        r.fields["invoice_number"].line_ids,
        vec!["B1.1".to_string()]
    );
    assert!(weak.contains(&"total".to_string()));
    assert!(
        r.fields["total"]
            .issues
            .iter()
            .any(|i| i.contains("not found"))
    );
}

#[test]
fn schema_violations_null_optional_values_and_rules_penalise() {
    let drafts = DraftFields {
        page: 1,
        fields: vec![
            draft("subtotal", json!(2000.0), &["B1.3"]),
            draft("total", json!(1320.0), &["B1.4"]),
        ],
        raw: Value::Null,
    };
    let (r, _) = verify_page(&page(), &schema(), &drafts, &VerifyOptions::default());
    let rule = r
        .validation
        .checks
        .iter()
        .find(|c| c.rule == "total_ge_subtotal")
        .unwrap();
    assert!(!rule.passed);
    assert!(
        r.fields["total"]
            .issues
            .iter()
            .any(|i| i.contains("total_ge_subtotal"))
    );

    let bad = DraftFields {
        page: 1,
        fields: vec![draft("total", json!("not a number"), &[])],
        raw: Value::Null,
    };
    let (r2, weak) = verify_page(&page(), &schema(), &bad, &VerifyOptions::default());
    assert_eq!(r2.data["total"], Value::Null);
    assert!(weak.contains(&"total".to_string()));
}

#[test]
fn pointer_paths() {
    assert_eq!(
        pointer_to_path("/line_items/0/amount"),
        "line_items[0].amount"
    );
    assert_eq!(pointer_to_path("/total"), "total");
}
