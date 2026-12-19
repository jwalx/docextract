use super::*;
use dx_llm::ScriptedModel;
use serde_json::json;

fn schema() -> CompiledSchema {
    CompiledSchema::compile(&json!({
        "type": "object",
        "properties": {
            "invoice_number": {"type": "string"},
            "total": {"type": "number"},
            "items": {"type": "array", "items": {"type": "object", "properties": {"name": {"type": "string"}}}}
        }
    }))
    .unwrap()
}

fn text(t: &str) -> PageText {
    PageText {
        page: 1,
        text: t.into(),
        carry_over: None,
        approx_tokens: t.len() / 4,
    }
}

#[tokio::test]
async fn extracts_and_uncites() {
    let m = ScriptedModel::new("fake");
    m.push(r#"{"invoice_number":{"value":"INV-1","src":["B1.1"]},"total":{"value":12.5,"src":["B2.1"]},"items":[{"name":{"value":"Bolt","src":["B3.r1c0"]}}]}"#);
    let ex = Extractor::new(Arc::new(m.clone()), ExtractConfig::default());
    let out = ex
        .extract(
            &text("# Page 1\n\n[B1.1] Invoice INV-1"),
            &schema(),
            &TypeHint {
                name: "invoice".into(),
                description: None,
            },
            &StageCtx::new("r"),
        )
        .await
        .unwrap();
    let f: Vec<_> = out
        .drafts
        .fields
        .iter()
        .map(|f| (f.path.as_str(), f.value.clone()))
        .collect();
    assert!(f.contains(&("items[0].name", json!("Bolt"))));
    assert!(f.contains(&("total", json!(12.5))));
    let req = &m.requests()[0];
    assert!(req.json_schema.is_some());
    assert!(req.messages[1].text().contains("- invoice_number (string)"));
    assert!(req.messages[1].text().contains("Document type: invoice"));
}

#[tokio::test]
async fn retries_unusable_replies() {
    let m = ScriptedModel::new("fake");
    m.push("garbage");
    m.push(r#"{"invoice_number":{"value":null,"src":[]}}"#);
    let ex = Extractor::new(Arc::new(m), ExtractConfig::default());
    let out = ex
        .extract(
            &text("x"),
            &schema(),
            &TypeHint::default(),
            &StageCtx::new("r"),
        )
        .await
        .unwrap();
    assert!(out.drafts.fields.iter().all(|f| f.value.is_null()));
}

#[test]
fn windows_split_at_blocks_and_repeat_the_header() {
    let mut t = String::from("# Page 3");
    for i in 0..40 {
        t.push_str(&format!("\n\n[B{i}.1] {}", "word ".repeat(40)));
    }
    let w = split_windows(&t, 1000);
    assert!(w.len() > 1);
    assert!(w.iter().all(|x| x.starts_with("# Page 3")));
    assert!(w.iter().all(|x| x.len() / 4 <= 1100));
}

#[test]
fn merge_records_disagreements_and_dedups_items() {
    let a = json!({"total": {"value": 10, "src": ["B1.1"]}, "items": [{"name": {"value": "A", "src": ["x"]}}]});
    let b = json!({"total": {"value": 11, "src": ["B9.1"]}, "items": [{"name": {"value": "A", "src": ["y"]}}, {"name": {"value": "B", "src": ["z"]}}]});
    let mut d = vec![];
    let m = merge_cited(a, b, "", &mut d);
    assert_eq!(d, vec!["total".to_string()]);
    assert_eq!(m["items"].as_array().unwrap().len(), 2);
    assert_eq!(m["total"]["value"], 10);
}
