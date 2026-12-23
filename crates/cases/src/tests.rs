use super::*;
use serde_json::json;

fn result(label: &str, data: serde_json::Value) -> ExtractionResult {
    ExtractionResult {
        document_id: "d".into(),
        data,
        fields: Default::default(),
        needs_review: vec![],
        validation: Default::default(),
        classification: Some(Classification {
            label: label.into(),
            confidence: 0.9,
            method: ClassMethod::Llm,
            evidence: vec![],
            reason: String::new(),
            runner_up: None,
            candidates: vec![],
            fit: None,
            needs_review: false,
        }),
        pages: vec![],
        graphics: vec![],
        timings_ms: Default::default(),
        mode: Mode::Accurate,
        model_set: ModelSet::Open,
        partial: false,
        version: "t".into(),
    }
}

fn doc(id: &str, r: ExtractionResult) -> CaseDocument {
    CaseDocument {
        id: id.into(),
        file_name: format!("{id}.pdf"),
        file_hash: "h".into(),
        segment: Segment {
            pages: vec![1],
            classification: None,
        },
        slot: None,
        result: Some(r),
    }
}

#[test]
fn assembles_a_case() {
    let wf = Workflow::from_yaml(
        "id: p2p\nname: P2P\ndocuments:\n  - {slot: po, types: [purchase_order]}\n  - {slot: invoice, types: [invoice]}\nlinks:\n  - {concept: po, kind: identifier, fields: [po.po_number, invoice.po_number]}\n",
    )
    .unwrap();
    let only_invoice = assemble(
        "c1",
        &wf,
        None,
        vec![doc("a", result("invoice", json!({"po_number": "PO-1"})))],
    );
    assert_eq!(only_invoice.status, CaseStatus::Incomplete);
    let both = assemble(
        "c2",
        &wf,
        None,
        vec![
            doc("a", result("invoice", json!({"po_number": "PO-1"}))),
            doc("b", result("purchase_order", json!({"po_number": "PO1"}))),
            doc("c", result("unknown", json!({}))),
        ],
    );
    assert_eq!(both.flags[0].status, FlagStatus::Match);
    assert_eq!(both.completeness.unknown_documents, vec!["c".to_string()]);
    assert_eq!(both.status, CaseStatus::NeedsReview);
    assert_eq!(both.documents[1].slot.as_deref(), Some("po"));
}

#[tokio::test]
async fn store_jobs_are_idempotent_and_claimable() {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}/t.db?mode=rwc", dir.path().display());
    let s = Store::connect(&url, 2).await.unwrap();
    let (j1, new1) = s
        .create_job("t1", "extract", Some("k1"), &json!({"a": 1}))
        .await
        .unwrap();
    let (j2, new2) = s
        .create_job("t1", "extract", Some("k1"), &json!({"a": 2}))
        .await
        .unwrap();
    assert!(new1 && !new2);
    assert_eq!(j1.id, j2.id);
    assert!(s.job("other-tenant", &j1.id).await.unwrap().is_none());
    let c = s.claim("w1").await.unwrap().unwrap();
    assert_eq!(c.status, JobStatus::Running);
    assert!(s.claim("w2").await.unwrap().is_none());
    s.finish(
        &c.id,
        JobStatus::Succeeded,
        Some(&json!({"ok": true})),
        None,
    )
    .await
    .unwrap();
    let done = s.job("t1", &c.id).await.unwrap().unwrap();
    assert_eq!(done.result, Some(json!({"ok": true})));
    assert!(!s.cancel("t1", &c.id).await.unwrap());
    s.put_blob("b3:x", "AAAA").await.unwrap();
    s.put_blob("b3:x", "AAAA").await.unwrap();
    assert_eq!(s.blob("b3:x").await.unwrap().as_deref(), Some("AAAA"));
    s.save_case("t1", "case1", "p2p", Some(&json!({"s": 1})))
        .await
        .unwrap();
    s.save_case("t1", "case1", "p2p", Some(&json!({"s": 2})))
        .await
        .unwrap();
    assert_eq!(
        s.case("t1", "case1").await.unwrap().unwrap().1,
        Some(json!({"s": 2}))
    );
}
