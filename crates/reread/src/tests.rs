use super::*;
use dx_llm::ScriptedModel;
use std::collections::BTreeMap;

fn png(w: u32, h: u32) -> Vec<u8> {
    let img = image::DynamicImage::new_rgb8(w, h);
    let mut out = Vec::new();
    img.write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    out
}

fn field(path: &str, v: Value, conf: f32, grounding: f32) -> FieldResult {
    let mut f = FieldResult::null(path);
    f.value = v;
    f.confidence = conf;
    f.method = Method::Text;
    f.bbox = Some(BBox::new(100.0, 100.0, 200.0, 112.0));
    f.signals = BTreeMap::from([("grounding".to_string(), grounding)]);
    f
}

fn schema() -> CompiledSchema {
    CompiledSchema::compile(&json!({"type": "object", "properties": {"total": {"type": "number"}, "invoice_number": {"type": "string"}}})).unwrap()
}

#[tokio::test]
async fn agreement_raises_and_corrections_replace() {
    let vision = ScriptedModel::new("vlm").vision();
    vision.push("Invoice INV-7O42 Total 1,320.00");
    let text = ScriptedModel::new("llm");
    text.push(r#"{"total": 1320.0, "invoice_number": "INV-7042"}"#);
    let r = Rereader::new(
        Arc::new(vision.clone()),
        Arc::new(text),
        RereadConfig::default(),
    );
    let mut res = PageResult {
        page: 1,
        data: json!({"total": 1320.0, "invoice_number": "INV-7O42"}),
        fields: BTreeMap::from([
            ("total".to_string(), field("total", json!(1320.0), 0.6, 1.0)),
            (
                "invoice_number".to_string(),
                field("invoice_number", json!("INV-7O42"), 0.5, 0.4),
            ),
        ]),
        ..Default::default()
    };
    let raster = PageRaster {
        bytes: png(1240, 1754),
        scale: 150.0 / 72.0,
        regions: vec![],
    };
    let out = r
        .reread(
            &mut res,
            &["invoice_number".into(), "total".into()],
            &raster,
            &schema(),
            &StageCtx::new("t"),
        )
        .await
        .unwrap();
    assert_eq!(out.len(), 2);
    assert_eq!(res.fields["total"].method, Method::TextAndReread);
    assert!(res.fields["total"].confidence > 0.9);
    assert_eq!(res.rereads, 2);
    // One crop for both fields (same box), sent as an image.
    assert_eq!(vision.requests().len(), 1);
    assert!(vision.requests()[0].messages[0].has_image());
}

#[test]
fn crops_are_upscaled_and_clamped() {
    let img = image::DynamicImage::new_rgb8(600, 800);
    let p = crop_png(&img, &BBox::new(10.0, 10.0, 60.0, 20.0), 1.0, 4.0, 200).unwrap();
    let c = image::load_from_memory(&p).unwrap();
    assert!(c.height() >= 199);
    assert!(crop_png(&img, &BBox::new(900.0, 900.0, 950.0, 950.0), 1.0, 0.0, 10).is_err());
}
