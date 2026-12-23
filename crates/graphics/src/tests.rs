use super::*;
use dx_llm::ScriptedModel;
use std::io::Cursor;

fn region(label: &str, b: [f32; 4]) -> Region {
    Region {
        kind: BlockKind::Figure,
        bbox: BBox::new(b[0], b[1], b[2], b[3]),
        score: 0.9,
        order: None,
        label: Some(label.into()),
    }
}

fn page(lines: &[(&str, [f32; 4])]) -> PageModel {
    let lines = lines
        .iter()
        .enumerate()
        .map(|(i, (t, b))| {
            serde_json::json!({"id": format!("B1.{}", i + 1), "text": t, "bbox": b, "words": []})
        })
        .collect::<Vec<_>>();
    serde_json::from_value(serde_json::json!({
        "document_id": "d", "number": 1, "width": 600.0, "height": 800.0, "text_source": "ocr",
        "blocks": [{"id": "B1", "kind": "paragraph", "bbox": [0.0, 0.0, 600.0, 800.0], "order": 0, "lines": lines}]
    }))
    .unwrap()
}

fn png(w: u32, h: u32) -> Vec<u8> {
    let mut b = Vec::new();
    image::DynamicImage::new_rgb8(w, h)
        .write_to(&mut Cursor::new(&mut b), image::ImageFormat::Png)
        .unwrap();
    b
}

#[test]
fn looks_at_pictures_and_signature_labels_only() {
    let p = page(&[
        ("Authorised Signatory", [400.0, 700.0, 500.0, 710.0]),
        ("Total 120.00", [10.0, 100.0, 90.0, 110.0]),
    ]);
    let regions = [
        region("seal", [420.0, 640.0, 500.0, 720.0]),
        region("text", [0.0, 0.0, 100.0, 20.0]),
    ];
    let c = candidates(&regions, &p, 0.3);
    assert_eq!(c.len(), 2);
    assert_eq!(c[0].hint, GraphicKind::Stamp);
    assert_eq!(c[1].hint, GraphicKind::Signature);
}

#[tokio::test]
async fn a_signed_stamp_is_reported_once_and_an_empty_label_not_at_all() {
    let m = ScriptedModel::new("v").vision();
    m.push(r#"{"kind":"stamp","text":"ACME Pvt Ltd","signed":false,"chart":null}"#);
    m.push(r#"{"kind":"stamp","text":"ACME","signed":true,"chart":null}"#);
    m.push(r#"{"kind":"signature","text":null,"signed":false,"chart":null}"#);
    let v: Arc<dyn ChatModel> = Arc::new(m);
    let c = |b: [f32; 4], hint| Candidate {
        bbox: BBox::new(b[0], b[1], b[2], b[3]),
        hint,
        score: 0.9,
    };
    let cands = vec![
        c([420.0, 640.0, 500.0, 720.0], GraphicKind::Stamp),
        c([380.0, 620.0, 580.0, 740.0], GraphicKind::Signature),
        c([10.0, 620.0, 200.0, 740.0], GraphicKind::Signature),
    ];
    let (g, w) = read_graphics(
        1,
        &png(600, 800),
        1.0,
        cands,
        Some(&v),
        &StageCtx::default(),
    )
    .await
    .unwrap();
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(g.len(), 1);
    assert_eq!((g[0].id.as_str(), g[0].kind), ("G1", GraphicKind::Stamp));
    assert_eq!(g[0].text.as_deref(), Some("ACME Pvt Ltd"));
    assert_eq!(g[0].signed, Some(true));
}

#[test]
fn an_unread_barcode_carries_no_invented_text() {
    let mut g = Graphic {
        id: String::new(),
        page: 1,
        kind: GraphicKind::Other,
        bbox: BBox::new(0.0, 0.0, 1.0, 1.0),
        confidence: 0.9,
        text: None,
        signed: None,
        code_format: None,
        chart: None,
    };
    assert!(apply_reply(
        &mut g,
        &json!({"kind": "barcode", "text": "4711", "signed": false, "chart": null})
    ));
    assert_eq!((g.kind, g.text), (GraphicKind::Barcode, None));
}
