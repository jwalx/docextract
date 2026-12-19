//! Evaluation against the DocExtract test dataset (`dataset/` in this repo).
//!
//! * [`predict`] runs the engine directly over the dataset's file index and
//!   writes one prediction per file, named as the dataset's scorers expect
//!   (`<file stem>.json`). Then run `dataset/eval/score_*.py`.
//! * [`calibrate`] compares predicted fields with the gold data and fits the
//!   isotonic map from raw to calibrated confidence (use the dev split).
//! * [`check_cases_on_gold`] runs the cross-document checker on gold data and
//!   compares it with the expected case results (logic only, no models).

pub mod oracle;

use dx_contracts::{ExtractionResult, Mode, StageCtx};
use dx_orchestrator::{Engine, ExtractRequest};
use dx_verify::Calibrator;
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

/// One row of `data/index/files.jsonl`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndexRow {
    pub file: String,
    pub doc_id: String,
    pub variant: String,
    #[serde(default)]
    pub workflow: Option<String>,
    pub split: String,
    pub label: String,
    pub doc_type: String,
    #[serde(default)]
    pub pages: u32,
    #[serde(default)]
    pub gold: Option<String>,
}

/// Filters for selecting files.
#[derive(Debug, Clone, Default)]
pub struct Selection {
    pub split: Option<String>,
    pub variant: Option<String>,
    pub workflow: Option<String>,
    pub include_bundles: bool,
    pub limit: Option<usize>,
}

pub fn load_index(root: &Path, sel: &Selection) -> Result<Vec<IndexRow>, String> {
    let text = std::fs::read_to_string(root.join("data/index/files.jsonl"))
        .map_err(|e| format!("dataset index: {e}"))?;
    let in_list =
        |v: &str, f: &Option<String>| f.as_ref().is_none_or(|f| f.split(',').any(|x| x == v));
    let mut rows: Vec<IndexRow> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| serde_json::from_str::<IndexRow>(l).ok())
        .filter(|r| sel.include_bundles || r.label != "bundle")
        .filter(|r| in_list(&r.split, &sel.split) && in_list(&r.variant, &sel.variant))
        .filter(|r| {
            sel.workflow.is_none()
                || r.workflow
                    .as_deref()
                    .is_some_and(|w| in_list(w, &sel.workflow))
        })
        .collect();
    if let Some(n) = sel.limit {
        rows.truncate(n);
    }
    Ok(rows)
}

fn stem(file: &str) -> String {
    let base = file.rsplit('/').next().unwrap_or(file);
    base.rsplit_once('.')
        .map(|(a, _)| a.to_string())
        .unwrap_or(base.to_string())
}

/// What to run for each file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Task {
    /// Extraction with the known type (isolates extraction from classification).
    Extract,
    /// Split, classify and extract.
    Process,
    Classify,
}

#[derive(Debug, Default, Serialize)]
pub struct RunSummary {
    pub ok: usize,
    pub errors: usize,
    pub pages: u64,
    pub seconds: f64,
}

/// Runs the engine over the selected files and writes predictions.
pub async fn predict(
    engine: Arc<Engine>,
    root: &Path,
    out: &Path,
    task: Task,
    sel: &Selection,
    mode: Mode,
    concurrency: usize,
) -> Result<RunSummary, String> {
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let mut rows = load_index(root, sel)?;
    if task == Task::Extract {
        rows.retain(|r| r.label != "unknown" && r.label != "bundle");
    }
    let started = Instant::now();
    let results: Vec<(bool, u32)> = futures::stream::iter(rows)
        .map(|r| {
            let engine = engine.clone();
            let root = root.to_path_buf();
            let out: PathBuf = out.to_path_buf();
            async move {
                let path = root.join(&r.file);
                let bytes = match std::fs::read(&path) {
                    Ok(b) => b,
                    Err(e) => return write_err(&out, &r, &e.to_string()),
                };
                let ctx = StageCtx::new(r.doc_id.clone());
                let name = r.file.rsplit('/').next().map(str::to_string);
                let t = Instant::now();
                let value: Result<Value, String> = match task {
                    Task::Extract => {
                        let req = ExtractRequest {
                            type_id: Some(r.doc_type.clone()),
                            mode: Some(mode),
                            ..Default::default()
                        };
                        engine
                            .extract(bytes, name.as_deref(), &req, &ctx)
                            .await
                            .map(|x| serde_json::to_value(x).unwrap_or_default())
                            .map_err(|e| e.to_string())
                    }
                    Task::Process => engine
                        .process(bytes, name.as_deref(), Some(mode), &ctx)
                        .await
                        .map(|x| serde_json::to_value(x).unwrap_or_default())
                        .map_err(|e| e.to_string()),
                    Task::Classify => engine
                        .classify(bytes, name.as_deref(), mode, &ctx)
                        .await
                        .map(|(c, _, _)| serde_json::to_value(c).unwrap_or_default())
                        .map_err(|e| e.to_string()),
                };
                match value {
                    Ok(mut v) => {
                        v["_client_latency_ms"] = serde_json::json!(t.elapsed().as_millis() as u64);
                        let _ = std::fs::write(
                            out.join(format!("{}.json", stem(&r.file))),
                            serde_json::to_vec(&v).unwrap_or_default(),
                        );
                        (true, r.pages)
                    }
                    Err(e) => write_err(&out, &r, &e),
                }
            }
        })
        .buffer_unordered(concurrency.max(1))
        .collect()
        .await;
    Ok(RunSummary {
        ok: results.iter().filter(|x| x.0).count(),
        errors: results.iter().filter(|x| !x.0).count(),
        pages: results.iter().map(|x| x.1 as u64).sum(),
        seconds: started.elapsed().as_secs_f64(),
    })
}

fn write_err(out: &Path, r: &IndexRow, e: &str) -> (bool, u32) {
    tracing::warn!(file = %r.file, "prediction failed: {e}");
    let _ = std::fs::write(
        out.join(format!("{}.json", stem(&r.file))),
        serde_json::json!({"_error": 500, "_body": e}).to_string(),
    );
    (false, r.pages)
}

/// Per-page latencies: (variant, page, milliseconds).
pub type Latencies = Vec<(String, u32, u64)>;

/// Runs the pipeline over dataset files with the [`oracle`] reader in place
/// of the extraction LLM. `make_engine` builds an engine around a model (so
/// OCR, layout and PDF settings come from the caller). Writes predictions like
/// [`predict`] and returns per-page latencies (ms) for the speed report.
pub async fn predict_oracle<F>(
    root: &Path,
    out: &Path,
    sel: &Selection,
    concurrency: usize,
    make_engine: F,
) -> Result<(RunSummary, Vec<(String, u32, u64)>), String>
where
    F: Fn(Arc<dyn dx_llm::ChatModel>) -> Engine + Send + Sync + 'static,
{
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let mut rows = load_index(root, sel)?;
    rows.retain(|r| r.label != "unknown" && r.label != "bundle" && r.gold.is_some());
    let make = Arc::new(make_engine);
    let started = Instant::now();
    let results: Vec<(bool, u32, Latencies)> =
        futures::stream::iter(rows)
            .map(|r| {
                let make = make.clone();
                let root = root.to_path_buf();
                let out = out.to_path_buf();
                async move {
                    let gold: Value = match std::fs::read_to_string(
                        root.join(r.gold.as_deref().unwrap_or_default()),
                    )
                    .ok()
                    .and_then(|t| serde_json::from_str(&t).ok())
                    {
                        Some(g) => g,
                        None => return (false, r.pages, vec![]),
                    };
                    let engine = make(oracle::oracle_model(gold["fields"].clone()));
                    let bytes = match std::fs::read(root.join(&r.file)) {
                        Ok(b) => b,
                        Err(e) => {
                            let (ok, p) = write_err(&out, &r, &e.to_string());
                            return (ok, p, vec![]);
                        }
                    };
                    let schema: Option<Value> =
                        std::fs::read_to_string(root.join(format!("schemas/{}.json", r.doc_type)))
                            .ok()
                            .and_then(|t| serde_json::from_str(&t).ok());
                    let req = ExtractRequest {
                        schema,
                        mode: Some(Mode::Quick),
                        ..Default::default()
                    };
                    let t = Instant::now();
                    match engine
                        .extract(
                            bytes,
                            r.file.rsplit('/').next(),
                            &req,
                            &StageCtx::new(r.doc_id.clone()),
                        )
                        .await
                    {
                        Ok(res) => {
                            let ms = t.elapsed().as_millis() as u64;
                            let per_page = ms / res.pages.len().max(1) as u64;
                            let lat = res
                                .pages
                                .iter()
                                .map(|_| (r.variant.clone(), 1u32, per_page))
                                .collect();
                            let mut v = serde_json::to_value(&res).unwrap_or_default();
                            v["_client_latency_ms"] = serde_json::json!(ms);
                            let _ = std::fs::write(
                                out.join(format!("{}.json", stem(&r.file))),
                                serde_json::to_vec(&v).unwrap_or_default(),
                            );
                            (true, r.pages, lat)
                        }
                        Err(e) => {
                            let (ok, p) = write_err(&out, &r, &e.to_string());
                            (ok, p, vec![])
                        }
                    }
                }
            })
            .buffer_unordered(concurrency.max(1))
            .collect()
            .await;
    let summary = RunSummary {
        ok: results.iter().filter(|x| x.0).count(),
        errors: results.iter().filter(|x| !x.0).count(),
        pages: results.iter().map(|x| x.1 as u64).sum(),
        seconds: started.elapsed().as_secs_f64(),
    };
    Ok((summary, results.into_iter().flat_map(|x| x.2).collect()))
}

/// Whether a predicted value counts as right against gold, by the dataset's
/// scoring rules: identifiers exact after normalising, numbers within 0.01,
/// dates the same day, text similarity at least 0.9.
pub fn value_correct(pred: &Value, gold: &Value) -> bool {
    match (pred, gold) {
        (Value::Null, Value::Null) => true,
        (Value::Null, _) | (_, Value::Null) => false,
        (Value::Number(a), Value::Number(b)) => {
            (a.as_f64().unwrap_or(f64::NAN) - b.as_f64().unwrap_or(f64::NAN)).abs() <= 0.01
        }
        (a, b) => {
            let na = dx_crossdoc::norm_text(a);
            let nb = dx_crossdoc::norm_text(b);
            if na == nb {
                return true;
            }
            if let (Some(x), Some(y)) = (dx_crossdoc::to_date(a), dx_crossdoc::to_date(b)) {
                return x == y;
            }
            if dx_crossdoc::norm_identifier(a) == dx_crossdoc::norm_identifier(b) {
                return true;
            }
            strsim::normalized_levenshtein(&na, &nb) >= 0.9
        }
    }
}

/// Fits confidence calibration from predictions and gold. Returns the
/// calibrator and the number of samples.
pub fn calibrate(
    root: &Path,
    pred_dir: &Path,
    sel: &Selection,
) -> Result<(Calibrator, usize), String> {
    let rows = load_index(root, sel)?;
    let mut samples = Vec::new();
    for r in rows
        .iter()
        .filter(|r| r.label != "unknown" && r.label != "bundle")
    {
        let Some(gold_path) = &r.gold else { continue };
        let Ok(pred_text) =
            std::fs::read_to_string(pred_dir.join(format!("{}.json", stem(&r.file))))
        else {
            continue;
        };
        let Ok(pred) = serde_json::from_str::<ExtractionResult>(&pred_text) else {
            continue;
        };
        let Ok(gold_text) = std::fs::read_to_string(root.join(gold_path)) else {
            continue;
        };
        let gold: Value = serde_json::from_str(&gold_text).map_err(|e| e.to_string())?;
        for (path, f) in &pred.fields {
            if f.value.is_null() {
                continue;
            }
            let g = dx_schema::get_at(&gold["data"], path)
                .cloned()
                .unwrap_or(Value::Null);
            samples.push((f.confidence, value_correct(&f.value, &g)));
        }
    }
    let n = samples.len();
    Ok((Calibrator::fit(samples), n))
}

/// Parity of the case checker with the dataset's expected results on gold data.
#[derive(Debug, Default, Serialize)]
pub struct CaseParity {
    pub cases: usize,
    pub status_ok: usize,
    pub flags: usize,
    pub flags_ok: usize,
    pub rules: usize,
    pub rules_ok: usize,
    pub differences: Vec<String>,
}

pub fn check_cases_on_gold(
    root: &Path,
    workflows_dir: &Path,
    split: Option<&str>,
) -> Result<CaseParity, String> {
    let mut p = CaseParity::default();
    let mut entries: Vec<PathBuf> = std::fs::read_dir(root.join("data/cases"))
        .map_err(|e| e.to_string())?
        .flatten()
        .map(|e| e.path())
        .collect();
    entries.sort();
    for path in entries {
        let c: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
        if split.is_some_and(|s| !s.split(',').any(|x| Some(x) == c["split"].as_str())) {
            continue;
        }
        let wf = dx_crossdoc::Workflow::load(&workflows_dir.join(format!(
            "{}.yaml",
            c["workflow"].as_str().unwrap_or_default()
        )))
        .map_err(|e| e.to_string())?;
        let mut docs = Vec::new();
        for d in c["documents"].as_array().into_iter().flatten() {
            let gold: Value = serde_json::from_str(
                &std::fs::read_to_string(root.join(d["gold"].as_str().unwrap_or_default()))
                    .map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?;
            docs.push(dx_crossdoc::CaseInput {
                document_id: d["doc_id"].as_str().unwrap_or_default().into(),
                label: gold["label"].as_str().unwrap_or("unknown").into(),
                slot: d["slot"].as_str().map(str::to_string),
                data: gold["data"].clone(),
                fields: Default::default(),
            });
        }
        let id = c["case_id"].as_str().unwrap_or_default();
        let r = dx_crossdoc::check_case(&wf, id, c["case_date"].as_str(), &docs);
        let exp = &c["expected"];
        p.cases += 1;
        if serde_json::to_value(r.status).ok().as_ref() == Some(&exp["status"]) {
            p.status_ok += 1;
        } else {
            p.differences
                .push(format!("{id}: status {:?} vs {}", r.status, exp["status"]));
        }
        for f in exp["flags"].as_array().into_iter().flatten() {
            p.flags += 1;
            let got = r
                .flags
                .iter()
                .find(|x| Some(x.concept.as_str()) == f["concept"].as_str())
                .and_then(|x| serde_json::to_value(x.status).ok());
            if got.as_ref() == Some(&f["status"]) {
                p.flags_ok += 1;
            } else {
                p.differences.push(format!(
                    "{id}: {} {:?} vs {}",
                    f["concept"], got, f["status"]
                ));
            }
        }
        for rr in exp["rules"].as_array().into_iter().flatten() {
            p.rules += 1;
            let got = r
                .rules
                .iter()
                .find(|x| Some(x.rule.as_str()) == rr["rule"].as_str())
                .and_then(|x| serde_json::to_value(x.passed).ok());
            if got.as_ref() == Some(&rr["passed"]) {
                p.rules_ok += 1;
            } else {
                p.differences.push(format!(
                    "{id}: rule {} {:?} vs {}",
                    rr["rule"], got, rr["passed"]
                ));
            }
        }
    }
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn scoring_rules() {
        assert!(value_correct(&json!(10.004), &json!(10.0)));
        assert!(value_correct(&json!("15/03/2026"), &json!("2026-03-15")));
        assert!(value_correct(&json!("INV 001"), &json!("INV-001")));
        assert!(!value_correct(&json!("INV-002"), &json!("INV-001")));
        assert!(!value_correct(&json!(null), &json!("x")));
    }

    #[test]
    fn index_filters() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("data/index")).unwrap();
        let rows = [
            json!({"file": "data/documents/a/X.pdf", "doc_id": "X", "variant": "clean_digital", "workflow": "w1", "split": "dev", "label": "invoice", "doc_type": "invoice", "pages": 1}),
            json!({"file": "data/bundles/B.pdf", "doc_id": "B", "variant": "clean_digital", "workflow": "w1", "split": "test", "label": "bundle", "doc_type": "bundle", "pages": 3}),
        ];
        std::fs::write(
            d.path().join("data/index/files.jsonl"),
            rows.iter()
                .map(|r| r.to_string())
                .collect::<Vec<_>>()
                .join("\n"),
        )
        .unwrap();
        assert_eq!(
            load_index(d.path(), &Selection::default()).unwrap().len(),
            1
        );
        assert_eq!(
            load_index(
                d.path(),
                &Selection {
                    include_bundles: true,
                    ..Default::default()
                }
            )
            .unwrap()
            .len(),
            2
        );
        assert_eq!(
            load_index(
                d.path(),
                &Selection {
                    split: Some("test".into()),
                    include_bundles: true,
                    ..Default::default()
                }
            )
            .unwrap()
            .len(),
            1
        );
        assert_eq!(stem("data/x/FRT-1__noisy.pdf"), "FRT-1__noisy");
    }
}
