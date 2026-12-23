//! End-to-end pipeline test on a synthetic image page with scripted models.

use super::*;
use dx_contracts::*;
use dx_extract::{ExtractConfig, Extractor};
use dx_llm::ScriptedModel;
use serde_json::json;
use std::io::Cursor;
use std::sync::Arc;

fn page_png() -> Vec<u8> {
    let img = image::GrayImage::from_pixel(1240, 1754, image::Luma([255]));
    let mut out = Vec::new();
    image::DynamicImage::ImageLuma8(img)
        .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    out
}

fn words() -> Vec<Word> {
    let w = |t: &str, x: f32, y: f32, c: f32| {
        Word::ocr(t, BBox::new(x, y, x + 6.0 * t.len() as f32, y + 10.0), c)
    };
    vec![
        w("INVOICE", 60.0, 60.0, 0.99),
        w("Invoice", 60.0, 120.0, 0.98),
        w("No:", 110.0, 120.0, 0.98),
        w("INV-2041", 140.0, 120.0, 0.97),
        w("Total:", 60.0, 300.0, 0.2),
        w("1,250.00", 110.0, 300.0, 0.2),
    ]
}

fn engine(llm: ScriptedModel, vlm: Option<ScriptedModel>) -> Engine {
    let llm: Arc<dyn dx_llm::ChatModel> = Arc::new(llm);
    let models = Models {
        ocr: Arc::new(dx_ocr::FixedOcr { words: words() }),
        layout: Arc::new(dx_layout::NoLayout),
        extractor: Extractor::new(llm.clone(), ExtractConfig::default()),
        rereader: vlm.map(|v| {
            Arc::new(dx_reread::Rereader::new(
                Arc::new(v),
                llm.clone(),
                Default::default(),
            ))
        }),
        classifier: None,
        splitter: None,
        unwarp: None,
        orient: None,
        vision: None,
    };
    Engine::new(
        EngineConfig {
            cpu_workers: 2,
            ..Default::default()
        },
        models,
    )
}

fn schema() -> serde_json::Value {
    json!({"type": "object", "required": ["invoice_number", "total"], "properties": {
        "invoice_number": {"type": "string"}, "total": {"type": "number", "x-format": "amount"}, "po_number": {"type": "string"}}})
}

#[tokio::test]
async fn extracts_an_image_end_to_end() {
    let llm = ScriptedModel::new("llm").with_responder(|req| {
        if req.purpose == "extract" {
            let text = req.messages[1].text();
            // The page text must carry line ids the model can cite.
            assert!(text.contains("] Invoice No: INV-2041"), "{text}");
            let id_of = |needle: &str| {
                text.lines()
                    .find(|l| l.contains(needle))
                    .and_then(|l| l.split(']').next())
                    .map(|s| s.trim_start_matches('[').to_string())
                    .unwrap()
            };
            Some(
                json!({
                    "invoice_number": {"value": "INV-2041", "src": [id_of("INV-2041")]},
                    // Cites the wrong line: grounding finds the right one but trusts it less.
                    "total": {"value": 1250.0, "src": [id_of("INV-2041")]},
                    "po_number": {"value": null, "src": []}
                })
                .to_string(),
            )
        } else {
            Some(json!({"total": 1250.0}).to_string())
        }
    });
    let vlm = ScriptedModel::new("vlm")
        .vision()
        .with_responder(|_| Some("Total: 1,250.00".into()));
    let e = engine(llm, Some(vlm.clone()));
    let req = ExtractRequest {
        schema: Some(schema()),
        ..Default::default()
    };
    let r = e
        .extract(page_png(), Some("inv.png"), &req, &StageCtx::new("t"))
        .await
        .unwrap();
    assert_eq!(r.data["invoice_number"], "INV-2041");
    assert_eq!(r.data["total"], 1250.0);
    assert_eq!(r.data["po_number"], serde_json::Value::Null);
    assert!(r.validation.schema_valid);
    assert_eq!(r.pages.len(), 1);
    assert_eq!(r.pages[0].text_source, TextSourceMix::Ocr);
    // Low OCR confidence on the total sent it to the second look, which agreed.
    assert_eq!(r.fields["total"].method, Method::TextAndReread);
    assert!(!vlm.requests().is_empty());
    assert!(r.timings_ms.contains_key("ocr"));

    // Same page again: served from the cache, no new model calls.
    let before = vlm.requests().len();
    let r2 = e
        .extract(page_png(), Some("inv.png"), &req, &StageCtx::new("t2"))
        .await
        .unwrap();
    assert_eq!(r2.data, r.data);
    assert_eq!(vlm.requests().len(), before);
}

#[tokio::test]
async fn quick_mode_skips_the_second_look_and_cancellation_stops() {
    let llm = ScriptedModel::new("llm").with_responder(|_| {
        Some(json!({"invoice_number": {"value": "INV-2041", "src": []}}).to_string())
    });
    let vlm = ScriptedModel::new("vlm")
        .vision()
        .with_responder(|_| Some("x".into()));
    let e = engine(llm, Some(vlm.clone()));
    let req = ExtractRequest {
        schema: Some(schema()),
        mode: Some(Mode::Quick),
        ..Default::default()
    };
    let r = e
        .extract(page_png(), None, &req, &StageCtx::new("q"))
        .await
        .unwrap();
    assert!(vlm.requests().is_empty());
    assert!(
        r.needs_review.contains(&"total".to_string()),
        "required and missing: {:?}",
        r.needs_review
    );

    let ctx = StageCtx::new("c");
    ctx.cancel.cancel();
    assert!(matches!(
        e.extract(page_png(), None, &req, &ctx).await,
        Err(StageError::Cancelled)
    ));
}

#[tokio::test]
async fn rejects_bad_input() {
    let e = engine(ScriptedModel::new("llm"), None);
    let req = ExtractRequest {
        schema: Some(schema()),
        ..Default::default()
    };
    assert!(matches!(
        e.extract(b"hello".to_vec(), None, &req, &StageCtx::new("b"))
            .await,
        Err(StageError::Unsupported(_))
    ));
    let none = ExtractRequest::default();
    assert!(
        e.extract(page_png(), None, &none, &StageCtx::new("b"))
            .await
            .is_err()
    );
}
