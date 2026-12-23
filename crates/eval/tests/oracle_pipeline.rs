//! The pipeline on real dataset PDFs with an "oracle" language model.
//!
//! The model is replaced by a script that answers with each field's text *as
//! printed* (from the gold file) and cites the line that contains it. Every
//! other stage is real: PDFium rendering and text layer, page model and line
//! ids, citation parsing, normalisation (dates, amounts, number formats),
//! grounding, validation and merge. The result must match the gold data, so
//! this measures everything except the language model itself.
//!
//! Needs DX_DATASET_DOCS (a dataset folder with its documents) and
//! DX_PDFIUM_PATH; skipped otherwise.

use dx_contracts::StageCtx;
use dx_extract::{ExtractConfig, Extractor};
use dx_llm::ScriptedModel;
use dx_orchestrator::{Engine, EngineConfig, ExtractRequest, Models};
use dx_schema::{dotted, set_at};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;

fn leaves(v: &Value, path: String, out: &mut Vec<(String, Value)>) {
    match v {
        Value::Object(m) => m.iter().for_each(|(k, x)| {
            leaves(
                x,
                if path.is_empty() {
                    k.clone()
                } else {
                    format!("{path}.{k}")
                },
                out,
            )
        }),
        Value::Array(a) if a.iter().all(|x| x.is_object()) && !a.is_empty() => a
            .iter()
            .enumerate()
            .for_each(|(i, x)| leaves(x, format!("{path}[{i}]"), out)),
        other => out.push((path, other.clone())),
    }
}

#[tokio::test]
async fn oracle_extraction_matches_gold_on_digital_pdfs() {
    let (Ok(root), Ok(_)) = (
        std::env::var("DX_DATASET_DOCS"),
        std::env::var("DX_PDFIUM_PATH"),
    ) else {
        eprintln!("DX_DATASET_DOCS or DX_PDFIUM_PATH not set; skipping");
        return;
    };
    let root = PathBuf::from(root);
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let index = std::fs::read_to_string(root.join("data/index/files.jsonl")).unwrap();
    let mut picked: std::collections::BTreeMap<String, Value> = Default::default();
    for l in index.lines() {
        let r: Value = serde_json::from_str(l).unwrap();
        let t = r["doc_type"].as_str().unwrap_or("").to_string();
        if r["variant"] == "clean_digital"
            && r["label"] != "unknown"
            && r["label"] != "bundle"
            && !picked.contains_key(&t)
        {
            picked.insert(t, r);
        }
    }
    let (mut total, mut right) = (0usize, 0usize);
    let mut misses = Vec::new();
    for (doc_type, row) in &picked {
        let gold: Value = serde_json::from_str(
            &std::fs::read_to_string(root.join(row["gold"].as_str().unwrap())).unwrap(),
        )
        .unwrap();
        let fields = gold["fields"].clone();
        let responder = move |req: &dx_llm::ChatRequest| -> Option<String> {
            let text = req.messages[1].text();
            let mut reply = json!({});
            for (ptr, f) in fields.as_object().into_iter().flatten() {
                let raw = f["raw_text"].as_str().unwrap_or("");
                let id = text
                    .lines()
                    .filter(|l| l.starts_with('[') && !raw.is_empty())
                    .find(|l| l.replace(" | ", " ").contains(raw) || l.contains(raw))
                    .and_then(|l| l.split(']').next())
                    .map(|s| s.trim_start_matches('[').to_string());
                set_at(
                    &mut reply,
                    &dotted(ptr),
                    json!({"value": raw, "src": id.into_iter().collect::<Vec<_>>()}),
                );
            }
            Some(reply.to_string())
        };
        let llm: Arc<dyn dx_llm::ChatModel> =
            Arc::new(ScriptedModel::new("oracle").with_responder(responder));
        let models = Models {
            ocr: Arc::new(dx_ocr::NoOcr),
            layout: Arc::new(dx_layout::NoLayout),
            extractor: Extractor::new(llm, ExtractConfig::default()),
            rereader: None,
            classifier: None,
            splitter: None,
            unwarp: None,
            orient: None,
            vision: None,
        };
        let cfg = EngineConfig {
            pdfium_path: std::env::var("DX_PDFIUM_PATH").ok(),
            cache_pages: 0,
            ..Default::default()
        };
        let engine = Engine::new(cfg, models);
        let schema: Value = serde_json::from_str(
            &std::fs::read_to_string(repo.join(format!("schemas/{doc_type}.json"))).unwrap(),
        )
        .unwrap();
        let bytes = std::fs::read(root.join(row["file"].as_str().unwrap())).unwrap();
        let req = ExtractRequest {
            schema: Some(schema),
            ..Default::default()
        };
        let r = engine
            .extract(bytes, None, &req, &StageCtx::new(doc_type.as_str()))
            .await
            .unwrap_or_else(|e| panic!("{doc_type}: {e}"));
        let mut g = Vec::new();
        leaves(&gold["data"], String::new(), &mut g);
        for (path, gv) in g {
            let pv = dx_schema::get_at(&r.data, &path)
                .cloned()
                .unwrap_or(Value::Null);
            total += 1;
            if dx_eval::value_correct(&pv, &gv) {
                right += 1;
            } else {
                misses.push(format!("{doc_type}.{path}: got {pv}, gold {gv}"));
            }
        }
    }
    for m in misses.iter().take(40) {
        eprintln!("{m}");
    }
    let acc = right as f64 / total.max(1) as f64;
    eprintln!(
        "{} document types, {right}/{total} values right ({:.1}%)",
        picked.len(),
        acc * 100.0
    );
    assert!(acc >= 0.95, "oracle accuracy {acc:.3}");
}
