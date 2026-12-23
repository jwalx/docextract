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
    /// Time spent inside the stand-in reader (oracle runs only), summed over
    /// all documents.
    pub reader_seconds: f64,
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
        reader_seconds: 0.0,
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
    let reader_total = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let started = Instant::now();
    let results: Vec<(bool, u32, Latencies)> = futures::stream::iter(rows)
        .map(|r| {
            let make = make.clone();
            let root = root.to_path_buf();
            let out = out.to_path_buf();
            let reader_total = reader_total.clone();
            async move {
                let gold: Value =
                    match std::fs::read_to_string(root.join(r.gold.as_deref().unwrap_or_default()))
                        .ok()
                        .and_then(|t| serde_json::from_str(&t).ok())
                    {
                        Some(g) => g,
                        None => return (false, r.pages, vec![]),
                    };
                let spent = Arc::new(std::sync::atomic::AtomicU64::new(0));
                let engine = make(Arc::new(oracle::Timed {
                    inner: oracle::oracle_model(gold["fields"].clone()),
                    spent_us: spent.clone(),
                }));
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
                        let total = t.elapsed().as_millis() as u64;
                        // The stand-in reader's own time is not pipeline time.
                        let spent_us = spent.load(std::sync::atomic::Ordering::Relaxed);
                        reader_total.fetch_add(spent_us, std::sync::atomic::Ordering::Relaxed);
                        let oracle_ms = spent_us / 1000;
                        let ms = total.saturating_sub(oracle_ms);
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
        reader_seconds: reader_total.load(std::sync::atomic::Ordering::Relaxed) as f64 / 1e6,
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

/// One page as the pipeline reads it, for classifier training and scoring.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageTextRow {
    pub file: String,
    pub split: String,
    pub variant: String,
    /// The file's label (`bundle` and `unknown` included).
    pub label: String,
    pub page: u32,
    pub pages: u32,
    /// Page text with line ids, as the classifier and extractor receive it.
    pub text: String,
    /// Time to render (and OCR if needed) and build the page model, ms.
    pub ms: u64,
}

/// Renders (and OCRs) every page of the selected files and returns their
/// text, in index order.
pub async fn page_texts(
    engine: Arc<Engine>,
    root: &Path,
    sel: &Selection,
    concurrency: usize,
    max_pages: Option<u32>,
) -> Result<Vec<PageTextRow>, String> {
    let rows = load_index(root, sel)?;
    let out: Vec<Vec<PageTextRow>> = futures::stream::iter(rows)
        .map(|r| {
            let engine = engine.clone();
            let root = root.to_path_buf();
            async move {
                let Ok(bytes) = std::fs::read(root.join(&r.file)) else {
                    return vec![];
                };
                let Ok((info, src)) = engine.open(bytes, Some(&r.file)) else {
                    return vec![];
                };
                let n = src.page_count();
                let mut v = Vec::new();
                let mut carry = None;
                for page in 1..=n.min(max_pages.unwrap_or(n)) {
                    let t0 = Instant::now();
                    let ctx = dx_contracts::StageCtx::new(&r.doc_id);
                    match engine
                        .prepare_page(src.clone(), &info.hash, page, carry.take(), &ctx)
                        .await
                    {
                        Ok(p) => {
                            v.push(PageTextRow {
                                file: r.file.clone(),
                                split: r.split.clone(),
                                variant: r.variant.clone(),
                                label: r.label.clone(),
                                page,
                                pages: n,
                                text: p.text.text.clone(),
                                ms: t0.elapsed().as_millis() as u64,
                            });
                            carry = Some(p.carry_out);
                        }
                        Err(_) => break,
                    }
                }
                v
            }
        })
        .buffered(concurrency.max(1))
        .collect()
        .await;
    Ok(out.into_iter().flatten().collect())
}

/// Classifies documents from saved page text, so no image or OCR work is
/// repeated. One JSON line per file goes to `out` as soon as it is decided;
/// files already there are skipped. Without `llm` only the candidate ranking
/// is written.
pub async fn classify_text(
    classifier: &dx_classify::Classifier,
    rows: &[PageTextRow],
    llm: bool,
    out: &Path,
) -> Result<usize, String> {
    use std::io::Write;
    let done: std::collections::HashSet<String> = std::fs::read_to_string(out)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter_map(|v| v["file"].as_str().map(str::to_string))
        .collect();
    let mut docs: Vec<(&PageTextRow, String)> = Vec::new();
    for r in rows.iter().filter(|r| r.page <= 2) {
        match docs.last_mut() {
            Some((first, text)) if first.file == r.file => {
                text.push_str("\n\n");
                text.push_str(&r.text);
            }
            _ => docs.push((r, r.text.clone())),
        }
    }
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(out)
        .map_err(|e| e.to_string())?;
    let mut n = 0;
    for (row, text) in docs {
        if done.contains(&row.file) {
            continue;
        }
        let ctx = StageCtx::new(row.file.clone());
        let input = dx_classify::ClassifyInput {
            text,
            thumbnail: None,
            mode: Mode::Accurate,
        };
        let t = Instant::now();
        let ranked = classifier
            .candidates(&input, &ctx)
            .await
            .map_err(|e| e.to_string())?;
        let ranked: Vec<&str> = ranked.iter().map(|c| c.type_id.as_str()).collect();
        let mut v = serde_json::json!({
            "file": row.file, "gold": row.label, "ranked": ranked,
        });
        if llm {
            match classifier.classify(&input, &ctx).await {
                Ok(c) => v["result"] = serde_json::to_value(c).unwrap_or_default(),
                Err(e) => v["error"] = e.to_string().into(),
            }
        }
        v["ms"] = (t.elapsed().as_millis() as u64).into();
        writeln!(f, "{v}").map_err(|e| e.to_string())?;
        n += 1;
    }
    Ok(n)
}

/// The deployed classify path on saved page text (`page-text`): each file's
/// pages are split into documents, and each document is classified from its
/// first two pages (fast first pass, then the language model when it is
/// unsure), as `Engine::classify` does. Writes one prediction per file in the
/// format `score_classification.py` reads; files already written are kept.
pub async fn classify_saved(
    classifier: &dx_classify::Classifier,
    splitter: Option<&dx_split::Splitter>,
    rows: &[PageTextRow],
    out: &Path,
    concurrency: usize,
) -> Result<usize, String> {
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let mut files: Vec<Vec<&PageTextRow>> = Vec::new();
    for r in rows {
        match files.last_mut() {
            Some(f) if f[0].file == r.file => f.push(r),
            _ => files.push(vec![r]),
        }
    }
    let todo: Vec<Vec<&PageTextRow>> = files
        .into_iter()
        .filter(|f| !out.join(format!("{}.json", stem(&f[0].file))).exists())
        .collect();
    let n = todo.len();
    let results: Vec<Result<(), String>> = futures::stream::iter(todo)
        .map(|mut pages| async move {
            pages.sort_by_key(|p| p.page);
            let ctx = StageCtx::new(pages[0].file.clone());
            let t = Instant::now();
            let split_pages: Vec<dx_split::SplitPage> = pages
                .iter()
                .map(|p| dx_split::SplitPage {
                    number: p.page,
                    text: dx_classify::strip_ids(&p.text),
                })
                .collect();
            let segments: Vec<Vec<u32>> = match splitter {
                Some(s) => s
                    .split(&split_pages, &ctx)
                    .await
                    .map_err(|e| e.to_string())?
                    .0
                    .into_iter()
                    .map(|s| s.pages)
                    .collect(),
                None => vec![pages.iter().map(|p| p.page).collect()],
            };
            let hints: Vec<Option<(String, bool)>> =
                pages.iter().map(|p| classifier.fast_page(&p.text)).collect();
            let segments = dx_classify::add_sure_breaks(segments, &hints);
            let mut segs = Vec::new();
            for seg in segments {
                let text = pages
                    .iter()
                    .filter(|p| seg.iter().take(2).any(|n| *n == p.page))
                    .map(|p| p.text.as_str())
                    .collect::<Vec<_>>()
                    .join("\n\n");
                let input = dx_classify::ClassifyInput {
                    text,
                    thumbnail: None,
                    mode: Mode::Accurate,
                };
                // A failed call writes nothing, so the next run tries the
                // file again instead of scoring it as unknown.
                let c = classifier
                    .classify(&input, &ctx)
                    .await
                    .map_err(|e| format!("{}: {e}", pages[0].file))?;
                segs.push(serde_json::json!({"pages": seg, "label": c.label.clone(), "classification": c}));
            }
            let v = serde_json::json!({"segments": segs, "ms": t.elapsed().as_millis() as u64});
            std::fs::write(
                out.join(format!("{}.json", stem(&pages[0].file))),
                serde_json::to_vec(&v).map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())
        })
        .buffer_unordered(concurrency.max(1))
        .collect()
        .await;
    let failed: Vec<String> = results.into_iter().filter_map(Result::err).collect();
    for e in failed.iter().take(5) {
        eprintln!("not written: {e}");
    }
    Ok(n - failed.len())
}

/// Classification report for one method.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClassifyRun {
    pub method: String,
    pub threshold: Option<f32>,
    /// Pages that a deployment would hand to the LLM (low similarity, close
    /// runner-up, or a "not this type" word on the page).
    pub unsure_pages: Option<usize>,
    /// Of the pages it was sure about, how many it labelled right.
    pub sure_pages_right: Option<usize>,
    pub pages: usize,
    /// Mean time to classify one page, microseconds (page text given).
    pub mean_us_per_page: f64,
}

struct LabelledPage<'a> {
    row: &'a PageTextRow,
    label: String,
    first: bool,
    group: String,
}

fn labelled<'a>(root: &Path, rows: &'a [PageTextRow]) -> Result<Vec<LabelledPage<'a>>, String> {
    let read = |p: &str| -> Result<String, String> {
        std::fs::read_to_string(root.join(p)).map_err(|e| format!("{p}: {e}"))
    };
    let mut page_label: std::collections::HashMap<(String, u32), String> = Default::default();
    for l in read("data/index/page_labels.jsonl")?.lines() {
        if let Ok(v) = serde_json::from_str::<Value>(l) {
            page_label.insert(
                (
                    v["file"].as_str().unwrap_or("").into(),
                    v["page"].as_u64().unwrap_or(0) as u32,
                ),
                v["label"].as_str().unwrap_or("").into(),
            );
        }
    }
    let index = load_index(
        root,
        &Selection {
            include_bundles: true,
            ..Default::default()
        },
    )?;
    let by_file: std::collections::HashMap<&str, &IndexRow> =
        index.iter().map(|r| (r.file.as_str(), r)).collect();
    let mut firsts: std::collections::HashMap<String, Vec<u32>> = Default::default();
    for r in index.iter().filter(|r| r.label == "bundle") {
        if let Some(g) = &r.gold
            && let Ok(v) = serde_json::from_str::<Value>(&read(g)?)
        {
            let f: Vec<u32> = v["segments"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|s| s["pages"][0].as_u64().map(|p| p as u32))
                .collect();
            firsts.insert(r.file.clone(), f);
        }
    }
    Ok(rows
        .iter()
        .map(|row| {
            let label = page_label
                .get(&(row.file.clone(), row.page))
                .cloned()
                .unwrap_or_else(|| row.label.clone());
            let first = match firsts.get(&row.file) {
                Some(f) => f.contains(&row.page),
                None => row.page == 1,
            };
            let group = by_file
                .get(row.file.as_str())
                .map(|r| r.doc_id.clone())
                .unwrap_or_else(|| row.file.clone());
            LabelledPage {
                row,
                label,
                first,
                group,
            }
        })
        .collect())
}

/// Trains the fast classifier on `train_split` pages (plus the catalog's
/// type profiles), picks the unknown threshold on the training split by
/// leave-one-document-out, and writes per-file predictions for `test_split`
/// in the dataset scorer's format. Also writes the retrieval-only baseline
/// (hashing embeddings + BM25 over the catalog, no LLM) to `baseline_out`.
#[allow(clippy::too_many_arguments)]
pub async fn classify_fast(
    root: &Path,
    rows: &[PageTextRow],
    catalog: &dx_classify::Catalog,
    train_split: &str,
    test_split: &str,
    out: &Path,
    baseline_out: &Path,
    model_out: Option<&Path>,
) -> Result<(ClassifyRun, ClassifyRun), String> {
    use dx_classify::fast::{Example, FastClassifier, segments};
    let pages = labelled(root, rows)?;
    let mut examples: Vec<Example> = catalog
        .types
        .iter()
        .map(|t| Example {
            label: t.id.clone(),
            first: true,
            text: format!("{} {}", t.profile(), t.examples.join(" ")),
            group: "catalog".into(),
        })
        .collect();
    examples.extend(
        pages
            .iter()
            .filter(|p| p.row.split == train_split && p.label != "unknown" && p.label != "bundle")
            .map(|p| Example {
                label: p.label.clone(),
                first: p.first,
                text: strip_ids(&p.row.text),
                group: p.group.clone(),
            }),
    );
    let model = FastClassifier::train(&examples);
    if let Some(m) = model_out {
        std::fs::write(m, model.to_json().map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    }
    // Threshold: best page accuracy on the training split, leave one document out.
    let dev: Vec<(&LabelledPage, f32, String)> = pages
        .iter()
        .filter(|p| p.row.split == train_split)
        .map(|p| {
            let pr = model.predict(&strip_ids(&p.row.text), Some(&p.group));
            let (l, s) = pr
                .best()
                .map(|(l, s)| (l.to_string(), s))
                .unwrap_or_default();
            (p, s, l)
        })
        .collect();
    let mut best_t = (0.0f32, 0usize);
    for i in 0..60 {
        let t = i as f32 * 0.01;
        let ok = dev
            .iter()
            .filter(|(p, s, l)| {
                let pred = if *s < t { "unknown" } else { l.as_str() };
                pred == p.label
            })
            .count();
        if ok > best_t.1 {
            best_t = (t, ok);
        }
    }
    let threshold = best_t.0;
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(baseline_out).map_err(|e| e.to_string())?;
    let test: Vec<&LabelledPage> = pages.iter().filter(|p| p.row.split == test_split).collect();
    let mut by_file: std::collections::BTreeMap<&str, Vec<&LabelledPage>> = Default::default();
    for p in &test {
        by_file.entry(p.row.file.as_str()).or_default().push(p);
    }
    // Fast classifier.
    let t0 = Instant::now();
    let mut n = 0usize;
    let mut unsure = 0usize;
    let mut sure_right = 0usize;
    for (file, ps) in &by_file {
        let per_page: Vec<(String, bool)> = ps
            .iter()
            .map(|p| {
                n += 1;
                let text = strip_ids(&p.row.text);
                let pr = model.predict(&text, None);
                // The catalog's "not this type" words (pro forma, quotation...),
                // looked for in the page's heading area, where a title says
                // what the document is.
                let lower: String = text.chars().take(250).collect::<String>().to_lowercase();
                let vetoed = |l: &str| {
                    catalog.get(l).is_some_and(|t| {
                        t.negative_keywords
                            .iter()
                            .any(|k| lower.contains(&k.to_lowercase()))
                    })
                };
                let label = match pr.best() {
                    Some((l, s)) if s >= threshold && !vetoed(l) => l.to_string(),
                    _ => "unknown".to_string(),
                };
                // Pages a deployment would send to the LLM: unsure or vetoed.
                if pr
                    .best()
                    .is_none_or(|(l, s)| s < 0.35 || pr.margin() < 0.08 || vetoed(l))
                {
                    unsure += 1;
                } else if label == p.label {
                    sure_right += 1;
                }
                (label, pr.first_page)
            })
            .collect();
        let segs: Vec<Value> = if ps[0].row.label == "bundle" {
            segments(&per_page)
                .into_iter()
                .map(|(pages, label)| serde_json::json!({"pages": pages, "label": label}))
                .collect()
        } else {
            // One document: the first page decides.
            let pages: Vec<u32> = (1..=ps.len() as u32).collect();
            vec![serde_json::json!({"pages": pages, "label": per_page[0].0})]
        };
        std::fs::write(
            out.join(format!("{}.json", stem(file))),
            serde_json::to_vec(&serde_json::json!({"segments": segs})).unwrap_or_default(),
        )
        .map_err(|e| e.to_string())?;
    }
    let fast = ClassifyRun {
        method: "fast nearest-example classifier (no LLM, no download)".into(),
        threshold: Some(threshold),
        unsure_pages: Some(unsure),
        sure_pages_right: Some(sure_right),
        pages: n,
        mean_us_per_page: t0.elapsed().as_micros() as f64 / n.max(1) as f64,
    };
    // Retrieval-only baseline: the catalog's own signals, no LLM.
    let dummy: Arc<dyn dx_llm::ChatModel> = Arc::new(dx_llm::ScriptedModel::new("none"));
    let clf = dx_classify::Classifier::new(
        catalog.clone(),
        Arc::new(dx_embed::HashingEmbedder::default()),
        None,
        dummy,
        Default::default(),
    )
    .await
    .map_err(|e| e.to_string())?;
    let ctx = StageCtx::new("baseline");
    let t0 = Instant::now();
    let mut n = 0usize;
    for (file, ps) in &by_file {
        let mut per_page = Vec::new();
        for p in ps {
            n += 1;
            let input = dx_classify::ClassifyInput {
                text: p.row.text.clone(),
                thumbnail: None,
                mode: Mode::Quick,
            };
            let c = clf
                .candidates(&input, &ctx)
                .await
                .map_err(|e| e.to_string())?;
            per_page.push((
                c.first().map(|c| c.type_id.clone()).unwrap_or_default(),
                false,
            ));
        }
        let pages: Vec<u32> = (1..=ps.len() as u32).collect();
        let segs = if ps[0].row.label == "bundle" {
            segments(&per_page)
                .into_iter()
                .map(|(pages, label)| serde_json::json!({"pages": pages, "label": label}))
                .collect::<Vec<_>>()
        } else {
            vec![serde_json::json!({"pages": pages, "label": per_page[0].0})]
        };
        std::fs::write(
            baseline_out.join(format!("{}.json", stem(file))),
            serde_json::to_vec(&serde_json::json!({"segments": segs})).unwrap_or_default(),
        )
        .map_err(|e| e.to_string())?;
    }
    let base = ClassifyRun {
        method: "retrieval only: hashing embeddings + BM25 over the catalog (no LLM)".into(),
        threshold: None,
        unsure_pages: None,
        sure_pages_right: None,
        pages: n,
        mean_us_per_page: t0.elapsed().as_micros() as f64 / n.max(1) as f64,
    };
    Ok((fast, base))
}

fn strip_ids(text: &str) -> String {
    dx_classify::strip_ids(text)
}
