use super::*;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use dx_contracts::{BBox, Word};
use dx_extract::{ExtractConfig, Extractor};
use dx_llm::ScriptedModel;
use dx_orchestrator::{EngineConfig, Models};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

fn png() -> Vec<u8> {
    let img = image::GrayImage::from_pixel(1240, 1754, image::Luma([255]));
    let mut out = Vec::new();
    image::DynamicImage::ImageLuma8(img)
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    out
}

async fn app(dir: &std::path::Path) -> (axum::Router, Arc<AppState>) {
    let llm = ScriptedModel::new("llm").with_responder(|_| {
        Some(json!({"invoice_number": {"value": "INV-9", "src": []}}).to_string())
    });
    let llm: Arc<dyn dx_llm::ChatModel> = Arc::new(llm);
    let words = vec![
        Word::ocr("Invoice", BBox::new(50.0, 50.0, 100.0, 60.0), 0.99),
        Word::ocr("INV-9", BBox::new(110.0, 50.0, 150.0, 60.0), 0.99),
    ];
    let models = Models {
        ocr: Arc::new(dx_ocr::FixedOcr { words }),
        layout: Arc::new(dx_layout::NoLayout),
        extractor: Extractor::new(llm, ExtractConfig::default()),
        rereader: None,
        classifier: None,
        splitter: None,
        unwarp: None,
        orient: None,
        vision: None,
    };
    let wf_dir = dir.join("wf");
    std::fs::create_dir_all(&wf_dir).unwrap();
    std::fs::write(
        wf_dir.join("p2p.yaml"),
        "id: p2p\nname: P2P\ndocuments:\n  - {slot: invoice, types: [invoice]}\n",
    )
    .unwrap();
    let engine = dx_orchestrator::Engine::new(
        EngineConfig {
            cpu_workers: 2,
            workflows_dir: wf_dir,
            ..Default::default()
        },
        models,
    );
    let report = dx_orchestrator::BuildReport {
        ocr: "fixed".into(),
        layout: "none".into(),
        llm: "llm".into(),
        vision: None,
        embeddings: "hashing".into(),
        catalog_types: 0,
        model_set: Default::default(),
        pdf: false,
        notes: vec![],
    };
    let cfg = ServerConfig {
        database_url: format!("sqlite://{}/t.db?mode=rwc", dir.display()),
        api_keys: "acme:secret-key".into(),
        workers: 2,
        queue_pages: 5,
        ..Default::default()
    };
    let state = start(engine, report, cfg, None).await.unwrap();
    (routes::router(state.clone()), state)
}

fn multipart(fields: &[(&str, &str)], file: &[u8]) -> (String, Vec<u8>) {
    let b = "XBOUNDARYX";
    let mut body = Vec::new();
    for (k, v) in fields {
        body.extend(
            format!("--{b}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n")
                .as_bytes(),
        );
    }
    body.extend(format!("--{b}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"inv.png\"\r\nContent-Type: image/png\r\n\r\n").as_bytes());
    body.extend(file);
    body.extend(format!("\r\n--{b}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={b}"), body)
}

async fn call(app: &axum::Router, req: Request<Body>) -> (StatusCode, Value) {
    let r = app.clone().oneshot(req).await.unwrap();
    let st = r.status();
    let b = r.into_body().collect().await.unwrap().to_bytes();
    (st, serde_json::from_slice(&b).unwrap_or(Value::Null))
}

const SCHEMA: &str = r#"{"type":"object","properties":{"invoice_number":{"type":"string"}}}"#;

#[tokio::test]
async fn extract_sync_async_auth_and_cases() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _state) = app(dir.path()).await;

    // No key.
    let (ct, body) = multipart(&[("schema", SCHEMA)], &png());
    let req = Request::post("/v1/extract")
        .header("content-type", &ct)
        .body(Body::from(body.clone()))
        .unwrap();
    assert_eq!(call(&app, req).await.0, StatusCode::UNAUTHORIZED);

    // Synchronous extraction.
    let req = Request::post("/v1/extract")
        .header("content-type", &ct)
        .header("x-api-key", "secret-key")
        .body(Body::from(body.clone()))
        .unwrap();
    let (st, v) = call(&app, req).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert_eq!(v["data"]["invoice_number"], "INV-9");

    // Asynchronous with an idempotency key: the same key returns the same job.
    let (ct2, body2) = multipart(&[("schema", SCHEMA), ("async", "true")], &png());
    let mk = || {
        Request::post("/v1/extract")
            .header("content-type", &ct2)
            .header("x-api-key", "secret-key")
            .header("idempotency-key", "k-1")
            .body(Body::from(body2.clone()))
            .unwrap()
    };
    let (st, v) = call(&app, mk()).await;
    assert_eq!(st, StatusCode::ACCEPTED);
    let id = v["job_id"].as_str().unwrap().to_string();
    let (st2, v2) = call(&app, mk()).await;
    assert_eq!(st2, StatusCode::OK);
    assert_eq!(v2["job_id"], id.as_str());
    let mut done = Value::Null;
    for _ in 0..60 {
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        let (_, j) = call(
            &app,
            Request::get(format!("/v1/jobs/{id}"))
                .header("x-api-key", "secret-key")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        if j["status"] == "succeeded" {
            done = j;
            break;
        }
    }
    assert_eq!(done["result"]["data"]["invoice_number"], "INV-9", "{done}");

    // Missing type and schema.
    let (ct3, body3) = multipart(&[], &png());
    let req = Request::post("/v1/extract")
        .header("content-type", &ct3)
        .header("x-api-key", "secret-key")
        .body(Body::from(body3))
        .unwrap();
    assert_eq!(call(&app, req).await.0, StatusCode::BAD_REQUEST);

    // Cases: unknown workflow, then create and read.
    let mkcase = |wf: &str| {
        Request::post("/v1/cases")
            .header("content-type", "application/json")
            .header("x-api-key", "secret-key")
            .body(Body::from(
                json!({"workflow": wf, "case_date": "2026-01-01"}).to_string(),
            ))
            .unwrap()
    };
    assert_eq!(call(&app, mkcase("nope")).await.0, StatusCode::BAD_REQUEST);
    let (st, c) = call(&app, mkcase("p2p")).await;
    assert_eq!(st, StatusCode::CREATED);
    let cid = c["case_id"].as_str().unwrap();
    let (st, r) = call(
        &app,
        Request::get(format!("/v1/cases/{cid}"))
            .header("x-api-key", "secret-key")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(r["status"], "incomplete");
    assert_eq!(r["completeness"]["missing_required"], json!(["invoice"]));
}

#[tokio::test]
async fn health_and_info() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = app(dir.path()).await;
    assert_eq!(
        app.clone()
            .oneshot(Request::get("/healthz").body(Body::empty()).unwrap())
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    let (st, v) = call(&app, Request::get("/readyz").body(Body::empty()).unwrap()).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(v["database"], true);
    let (st, v) = call(
        &app,
        Request::get("/v1/info")
            .header("authorization", "Bearer secret-key")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(v["models"]["ocr"], "fixed");
}
