//! `docextract`: the server and command-line tools.

use anyhow::{Context, Result, anyhow};
use clap::{Parser, Subcommand, ValueEnum};
use dx_contracts::{Mode, Stage, StageCtx, run_json, stage_schemas};
use dx_orchestrator::{EngineConfig, ExtractRequest, build_engine};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Parser)]
#[command(
    name = "docextract",
    version,
    about = "Layout-aware document extraction to strict JSON, on CPU"
)]
struct Cli {
    /// Settings file (TOML). DX_* environment variables override it.
    #[arg(long, global = true, default_value = "docextract.toml")]
    config: PathBuf,
    /// Log as JSON lines.
    #[arg(long, global = true)]
    json_logs: bool,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Clone, Copy, ValueEnum)]
enum ModeArg {
    Accurate,
    Quick,
}

impl From<ModeArg> for Mode {
    fn from(m: ModeArg) -> Self {
        match m {
            ModeArg::Accurate => Mode::Accurate,
            ModeArg::Quick => Mode::Quick,
        }
    }
}

#[derive(Subcommand)]
enum Cmd {
    /// Run the HTTP API.
    Serve {
        #[arg(long, env = "DX_BIND", default_value = "0.0.0.0:8000")]
        bind: String,
        #[arg(
            long,
            env = "DX_DATABASE_URL",
            default_value = "sqlite://docextract.db?mode=rwc"
        )]
        database_url: String,
        /// `tenant:key,...` (plain or `tenant:sha256:<hex>`). Empty turns authentication off.
        #[arg(long, env = "DX_API_KEYS", default_value = "", hide_env_values = true)]
        api_keys: String,
        #[arg(long, env = "DX_WORKERS", default_value_t = 4)]
        workers: usize,
        #[arg(long, env = "DX_QUEUE_PAGES", default_value_t = 1000)]
        queue_pages: u32,
        #[arg(long, env = "DX_REQUESTS_PER_MINUTE", default_value_t = 600)]
        requests_per_minute: u32,
    },
    /// Extract a file with a catalog type or a schema.
    Extract {
        file: PathBuf,
        #[arg(long = "type")]
        type_id: Option<String>,
        #[arg(long)]
        schema: Option<PathBuf>,
        #[arg(long, value_enum)]
        mode: Option<ModeArg>,
        #[arg(short, long)]
        out: Option<PathBuf>,
    },
    /// Show what the extraction model reads: each page's text with line ids
    /// (or the full page model as JSON with --json). No language model is called.
    Pages {
        file: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Split a file into documents and classify each.
    Classify {
        file: PathBuf,
        #[arg(short, long)]
        out: Option<PathBuf>,
    },
    /// Split, classify and extract every document in a file.
    Process {
        file: PathBuf,
        #[arg(long, value_enum)]
        mode: Option<ModeArg>,
        #[arg(short, long)]
        out: Option<PathBuf>,
    },
    /// Check a workflow case from files.
    Case {
        #[arg(long)]
        workflow: String,
        #[arg(long)]
        date: Option<String>,
        files: Vec<PathBuf>,
        #[arg(short, long)]
        out: Option<PathBuf>,
    },
    /// Run one stage on JSON input (stdin or --input), for testing a module alone.
    Stage {
        #[arg(value_enum)]
        name: StageName,
        #[arg(long)]
        input: Option<PathBuf>,
    },
    /// Show the configured models and what is missing.
    Info,
    /// Evaluate against the test dataset.
    Eval {
        #[command(subcommand)]
        cmd: EvalCmd,
    },
    /// Write the JSON Schemas of every stage's input and output.
    Contracts { out: PathBuf },
}

#[derive(Clone, Copy, ValueEnum)]
enum StageName {
    Pagemap,
    Verify,
}

#[derive(Subcommand)]
enum EvalCmd {
    /// Run the engine over dataset files and write predictions for the scorers.
    Predict {
        #[arg(long, default_value = "dataset")]
        dataset: PathBuf,
        #[arg(long)]
        out: PathBuf,
        #[arg(long, value_enum, default_value = "extract")]
        task: TaskArg,
        #[arg(long, default_value = "test")]
        split: String,
        #[arg(long)]
        variant: Option<String>,
        #[arg(long)]
        workflow: Option<String>,
        #[arg(long)]
        include_bundles: bool,
        #[arg(long)]
        limit: Option<usize>,
        #[arg(long, value_enum, default_value = "accurate")]
        mode: ModeArg,
        #[arg(long, default_value_t = 2)]
        concurrency: usize,
    },
    /// Run the real pipeline with an oracle in place of the extraction LLM
    /// (reads the page text as the LLM would and answers with the best span).
    /// Measures everything except the language model; never a substitute for
    /// real-model accuracy.
    Oracle {
        #[arg(long, default_value = "dataset")]
        dataset: PathBuf,
        #[arg(long)]
        out: PathBuf,
        #[arg(long, default_value = "test")]
        split: String,
        #[arg(long)]
        variant: Option<String>,
        #[arg(long)]
        limit: Option<usize>,
        #[arg(long, default_value_t = 1)]
        concurrency: usize,
        /// Write per-page latencies and throughput here.
        #[arg(long)]
        speed_out: Option<PathBuf>,
    },
    /// Write every page's text, as the pipeline reads it, to JSON lines
    /// (classifier training and scoring; bundles and look-alikes included).
    PageText {
        #[arg(long, default_value = "dataset")]
        dataset: PathBuf,
        #[arg(long)]
        out: PathBuf,
        /// Comma-separated splits.
        #[arg(long, default_value = "dev,test")]
        split: String,
        #[arg(long, default_value_t = 4)]
        concurrency: usize,
        /// Read only the first pages of each file.
        #[arg(long)]
        max_pages: Option<u32>,
    },
    /// Classify files from their saved page text (`page-text`), so the
    /// classifier can be tuned without reading the pages again.
    ClassifyText {
        /// JSON lines from `docextract eval page-text`.
        #[arg(long)]
        pages: PathBuf,
        /// Results as JSON lines; an interrupted run continues.
        #[arg(long)]
        out: PathBuf,
        /// Only rank the catalog types, without the language model.
        #[arg(long)]
        rank_only: bool,
    },
    /// The deployed classify path (split, fast first pass, language model)
    /// on saved page text (`page-text`): one prediction per file, for
    /// dataset/eval/score_classification.py. An interrupted run continues.
    ClassifySaved {
        /// JSON lines from `docextract eval page-text`.
        #[arg(long)]
        pages: PathBuf,
        #[arg(long)]
        out: PathBuf,
        /// Only files of this split.
        #[arg(long)]
        split: Option<String>,
        #[arg(long, default_value_t = 4)]
        concurrency: usize,
    },
    /// Train the fast classifier on one split's page text (from `page-text`)
    /// and write classification predictions for another, plus the
    /// retrieval-only baseline. Score with dataset/eval/score_classification.py.
    ClassifyFast {
        #[arg(long, default_value = "dataset")]
        dataset: PathBuf,
        /// JSON lines from `docextract eval page-text`.
        #[arg(long)]
        pages: PathBuf,
        #[arg(long, default_value = "dev")]
        train: String,
        #[arg(long, default_value = "test")]
        test: String,
        #[arg(long)]
        out: PathBuf,
        #[arg(long)]
        baseline_out: PathBuf,
        /// Save the trained model (JSON) for DX_CLASSIFIER_MODEL.
        #[arg(long)]
        model_out: Option<PathBuf>,
    },
    /// Fit confidence calibration from predictions on the dev split.
    Calibrate {
        #[arg(long, default_value = "dataset")]
        dataset: PathBuf,
        #[arg(long)]
        pred: PathBuf,
        #[arg(long, default_value = "dev")]
        split: String,
        #[arg(short, long, default_value = "calibration.json")]
        out: PathBuf,
    },
    /// Check the case logic against the dataset's expected case results (gold data, no models).
    Cases {
        #[arg(long, default_value = "dataset")]
        dataset: PathBuf,
        #[arg(long, default_value = "workflows")]
        workflows: PathBuf,
        #[arg(long)]
        split: Option<String>,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum TaskArg {
    Extract,
    Process,
    Classify,
}

fn write_out(out: Option<&Path>, v: &impl serde::Serialize) -> Result<()> {
    let s = serde_json::to_string_pretty(v)?;
    match out {
        Some(p) => std::fs::write(p, s).with_context(|| format!("writing {}", p.display())),
        None => {
            println!("{s}");
            Ok(())
        }
    }
}

async fn engine(cfg_path: &Path) -> Result<Arc<dx_orchestrator::Engine>> {
    let cfg = EngineConfig::load(Some(cfg_path)).map_err(|e| anyhow!(e))?;
    let (e, report) = build_engine(cfg).await?;
    for n in &report.notes {
        tracing::warn!("{n}");
    }
    Ok(Arc::new(e))
}

fn read_file(p: &Path) -> Result<(Vec<u8>, Option<String>)> {
    let bytes = std::fs::read(p).with_context(|| format!("reading {}", p.display()))?;
    Ok((
        bytes,
        p.file_name().map(|s| s.to_string_lossy().to_string()),
    ))
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let filter =
        tracing_subscriber::EnvFilter::try_from_env("DX_LOG").unwrap_or_else(|_| "info".into());
    if cli.json_logs {
        tracing_subscriber::fmt()
            .with_env_filter(filter)
            .json()
            .with_writer(std::io::stderr)
            .init();
    } else {
        tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_writer(std::io::stderr)
            .init();
    }
    match cli.cmd {
        Cmd::Serve {
            bind,
            database_url,
            api_keys,
            workers,
            queue_pages,
            requests_per_minute,
        } => {
            let cfg = EngineConfig::load(Some(&cli.config)).map_err(|e| anyhow!(e))?;
            let (engine, report) = build_engine(cfg).await?;
            for n in &report.notes {
                tracing::warn!("{n}");
            }
            let metrics = metrics_exporter_prometheus::PrometheusBuilder::new()
                .install_recorder()
                .ok();
            let scfg = dx_server::ServerConfig {
                bind,
                database_url,
                api_keys,
                workers,
                queue_pages,
                requests_per_minute,
                ..Default::default()
            };
            let state = dx_server::start(engine, report, scfg, metrics)
                .await
                .map_err(|e| anyhow!(e))?;
            dx_server::serve(state).await?;
        }
        Cmd::Extract {
            file,
            type_id,
            schema,
            mode,
            out,
        } => {
            let e = engine(&cli.config).await?;
            let schema = schema
                .map(|p| -> Result<serde_json::Value> {
                    serde_yaml_free(&std::fs::read_to_string(&p)?)
                })
                .transpose()?;
            let (bytes, name) = read_file(&file)?;
            let req = ExtractRequest {
                type_id,
                schema,
                mode: mode.map(Into::into),
                pages: vec![],
            };
            let r = e
                .extract(bytes, name.as_deref(), &req, &StageCtx::new("cli"))
                .await?;
            write_out(out.as_deref(), &r)?;
        }
        Cmd::Pages { file, json } => {
            let e = engine(&cli.config).await?;
            let (bytes, name) = read_file(&file)?;
            let (info, src) = e.open(bytes, name.as_deref())?;
            let mut carry = None;
            for n in 1..=src.page_count() {
                let p = e
                    .prepare_page(
                        src.clone(),
                        &info.hash,
                        n,
                        carry.take(),
                        &StageCtx::new("cli"),
                    )
                    .await?;
                if json {
                    println!("{}", serde_json::to_string_pretty(&p.model)?);
                } else {
                    println!(
                        "{}\n(source: {:?}, {} blocks, timings {:?})\n",
                        p.text.text,
                        p.model.text_source,
                        p.model.blocks.len(),
                        p.timings
                    );
                }
                carry = Some(p.carry_out);
            }
        }
        Cmd::Classify { file, out } => {
            let e = engine(&cli.config).await?;
            let (bytes, name) = read_file(&file)?;
            let (r, _, _) = e
                .classify(bytes, name.as_deref(), e.cfg.mode, &StageCtx::new("cli"))
                .await?;
            write_out(out.as_deref(), &r)?;
        }
        Cmd::Process { file, mode, out } => {
            let e = engine(&cli.config).await?;
            let (bytes, name) = read_file(&file)?;
            let r = e
                .process(
                    bytes,
                    name.as_deref(),
                    mode.map(Into::into),
                    &StageCtx::new("cli"),
                )
                .await?;
            write_out(out.as_deref(), &r)?;
        }
        Cmd::Case {
            workflow,
            date,
            files,
            out,
        } => {
            let e = engine(&cli.config).await?;
            let wf =
                dx_crossdoc::Workflow::load(&e.cfg.workflows_dir.join(format!("{workflow}.yaml")))?;
            let mut docs = Vec::new();
            for f in &files {
                let (bytes, name) = read_file(f)?;
                let pr = e
                    .process(bytes, name.as_deref(), None, &StageCtx::new("cli"))
                    .await?;
                let stem = f
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default();
                let n = pr.segments.len();
                for (i, seg) in pr.segments.into_iter().enumerate() {
                    docs.push(dx_contracts::CaseDocument {
                        id: if n == 1 {
                            stem.clone()
                        } else {
                            format!("{stem}#{}", i + 1)
                        },
                        file_name: name.clone().unwrap_or_default(),
                        file_hash: pr.document_id.clone(),
                        segment: dx_contracts::Segment {
                            pages: seg.pages,
                            classification: Some(seg.classification),
                        },
                        slot: None,
                        result: Some(seg.result),
                    });
                }
            }
            let r = dx_cases::assemble("cli", &wf, date.as_deref(), docs);
            write_out(out.as_deref(), &r)?;
        }
        Cmd::Stage { name, input } => {
            let text = match input {
                Some(p) => std::fs::read_to_string(p)?,
                None => std::io::read_to_string(std::io::stdin())?,
            };
            let v: serde_json::Value = serde_json::from_str(&text)?;
            let ctx = StageCtx::new("stage");
            let out = match name {
                StageName::Pagemap => run_json(&dx_pagemap::PageMapStage, v, &ctx).await?,
                StageName::Verify => run_json(&dx_verify::VerifyStage, v, &ctx).await?,
            };
            println!("{}", serde_json::to_string_pretty(&out)?);
        }
        Cmd::Info => {
            let cfg = EngineConfig::load(Some(&cli.config)).map_err(|e| anyhow!(e))?;
            let (_, report) = build_engine(cfg.clone()).await?;
            println!(
                "{}",
                serde_json::to_string_pretty(
                    &serde_json::json!({"config": cfg, "models": report})
                )?
            );
        }
        Cmd::Eval { cmd } => run_eval(&cli.config, cmd).await?,
        Cmd::Contracts { out } => {
            std::fs::create_dir_all(&out)?;
            let write =
                |name: &str, (i, o): (serde_json::Value, serde_json::Value)| -> Result<()> {
                    std::fs::write(
                        out.join(format!("{name}.input.json")),
                        serde_json::to_string_pretty(&i)?,
                    )?;
                    std::fs::write(
                        out.join(format!("{name}.output.json")),
                        serde_json::to_string_pretty(&o)?,
                    )?;
                    Ok(())
                };
            write(
                dx_pagemap::PageMapStage::NAME,
                stage_schemas::<dx_pagemap::PageMapStage>(),
            )?;
            write(
                dx_verify::VerifyStage::NAME,
                stage_schemas::<dx_verify::VerifyStage>(),
            )?;
            write(
                dx_extract::ExtractStage::NAME,
                stage_schemas::<dx_extract::ExtractStage>(),
            )?;
            let results = [
                (
                    "extraction_result",
                    serde_json::to_value(schemars::schema_for!(dx_contracts::ExtractionResult))?,
                ),
                (
                    "case_result",
                    serde_json::to_value(schemars::schema_for!(dx_contracts::CaseResult))?,
                ),
                (
                    "process_result",
                    serde_json::to_value(schemars::schema_for!(dx_orchestrator::ProcessResult))?,
                ),
            ];
            for (n, s) in results {
                std::fs::write(
                    out.join(format!("{n}.json")),
                    serde_json::to_string_pretty(&s)?,
                )?;
            }
            eprintln!("wrote contracts to {}", out.display());
        }
    }
    Ok(())
}

/// Schemas may be JSON or YAML; JSON is valid YAML, so parse as YAML.
fn serde_yaml_free(text: &str) -> Result<serde_json::Value> {
    Ok(dx_schema::CompiledSchema::from_text(text).map(|c| c.original)?)
}

async fn run_eval(cfg: &Path, cmd: EvalCmd) -> Result<()> {
    match cmd {
        EvalCmd::Predict {
            dataset,
            out,
            task,
            split,
            variant,
            workflow,
            include_bundles,
            limit,
            mode,
            concurrency,
        } => {
            let mut c = EngineConfig::load(Some(cfg)).map_err(|e| anyhow!(e))?;
            // The dataset's own catalog points at its schemas.
            if !c.catalog.exists() {
                c.catalog = dataset.join("catalog/types.yaml");
            }
            let (e, _) = build_engine(c).await?;
            let sel = dx_eval::Selection {
                split: Some(split),
                variant,
                workflow,
                include_bundles,
                limit,
            };
            let task = match task {
                TaskArg::Extract => dx_eval::Task::Extract,
                TaskArg::Process => dx_eval::Task::Process,
                TaskArg::Classify => dx_eval::Task::Classify,
            };
            let s = dx_eval::predict(
                Arc::new(e),
                &dataset,
                &out,
                task,
                &sel,
                mode.into(),
                concurrency,
            )
            .await
            .map_err(|e| anyhow!(e))?;
            eprintln!(
                "{} ok, {} errors, {} pages in {:.0} s -> {}",
                s.ok,
                s.errors,
                s.pages,
                s.seconds,
                out.display()
            );
            eprintln!(
                "score with: python {}/eval/score_extraction.py --pred {} --split test",
                dataset.display(),
                out.display()
            );
        }
        EvalCmd::Oracle {
            dataset,
            out,
            split,
            variant,
            limit,
            concurrency,
            speed_out,
        } => {
            let mut c = EngineConfig::load(Some(cfg)).map_err(|e| anyhow!(e))?;
            if !c.catalog.exists() {
                c.catalog = dataset.join("catalog/types.yaml");
            }
            c.cache_pages = 0;
            let (base, report) = build_engine(c.clone()).await?;
            eprintln!(
                "ocr: {}, layout: {}, extraction model: oracle stand-in",
                report.ocr, report.layout
            );
            let ocr = base.models.ocr.clone();
            let layout = base.models.layout.clone();
            let make = move |llm: Arc<dyn dx_llm::ChatModel>| {
                let models = dx_orchestrator::Models {
                    ocr: ocr.clone(),
                    layout: layout.clone(),
                    extractor: dx_extract::Extractor::new(llm, Default::default()),
                    rereader: None,
                    classifier: None,
                    splitter: None,
                    unwarp: None,
                    orient: None,
                    vision: None,
                };
                dx_orchestrator::Engine::new(c.clone(), models)
            };
            let sel = dx_eval::Selection {
                split: Some(split),
                variant,
                workflow: None,
                include_bundles: false,
                limit,
            };
            let (s, lat) = dx_eval::predict_oracle(&dataset, &out, &sel, concurrency, make)
                .await
                .map_err(|e| anyhow!(e))?;
            let pct = |v: &[u64], q: f64| -> u64 {
                if v.is_empty() {
                    return 0;
                }
                let i = ((v.len() as f64 - 1.0) * q).round() as usize;
                v[i]
            };
            let mut all: Vec<u64> = lat.iter().map(|x| x.2).collect();
            all.sort_unstable();
            let mut by: std::collections::BTreeMap<String, Vec<u64>> = Default::default();
            for (v, _, ms) in &lat {
                by.entry(v.clone()).or_default().push(*ms);
            }
            let by_variant: serde_json::Map<String, serde_json::Value> = by
                .into_iter()
                .map(|(k, mut v)| {
                    v.sort_unstable();
                    let j = serde_json::json!({"pages": v.len(), "p50_ms": pct(&v, 0.5), "p95_ms": pct(&v, 0.95)});
                    (k, j)
                })
                .collect();
            let t_no_reader = s.seconds - s.reader_seconds / concurrency.max(1) as f64;
            let pps_no_reader = if t_no_reader > 0.0 {
                s.pages as f64 / t_no_reader
            } else {
                0.0
            };
            let speed = serde_json::json!({
                "documents_ok": s.ok,
                "errors": s.errors,
                "pages": s.pages,
                "seconds": s.seconds,
                "concurrency": concurrency,
                "pages_per_second": if s.seconds > 0.0 { s.pages as f64 / s.seconds } else { 0.0 },
                // Without the stand-in reader's own time (exact at concurrency 1,
                // an approximation above it).
                "reader_seconds": s.reader_seconds,
                "pages_per_second_without_reader": pps_no_reader,
                "page_ms": {"p50": pct(&all, 0.5), "p90": pct(&all, 0.9), "p95": pct(&all, 0.95), "p99": pct(&all, 0.99)},
                "by_variant": by_variant,
                "ocr": report.ocr,
                "layout": report.layout,
                "extraction_model": "oracle stand-in",
            });
            println!("{}", serde_json::to_string_pretty(&speed)?);
            if let Some(p) = speed_out {
                std::fs::write(&p, serde_json::to_vec_pretty(&speed)?)?;
            }
        }
        EvalCmd::PageText {
            dataset,
            out,
            split,
            concurrency,
            max_pages,
        } => {
            let mut c = EngineConfig::load(Some(cfg)).map_err(|e| anyhow!(e))?;
            if !c.catalog.exists() {
                c.catalog = dataset.join("catalog/types.yaml");
            }
            c.cache_pages = 0;
            let (e, report) = build_engine(c).await?;
            eprintln!("ocr: {}, layout: {}", report.ocr, report.layout);
            let sel = dx_eval::Selection {
                split: Some(split),
                variant: None,
                workflow: None,
                include_bundles: true,
                limit: None,
            };
            let rows = dx_eval::page_texts(Arc::new(e), &dataset, &sel, concurrency, max_pages)
                .await
                .map_err(|e| anyhow!(e))?;
            let mut buf = String::new();
            for r in &rows {
                buf.push_str(&serde_json::to_string(r)?);
                buf.push('\n');
            }
            std::fs::write(&out, buf)?;
            eprintln!("{} pages -> {}", rows.len(), out.display());
        }
        EvalCmd::ClassifyText {
            pages,
            out,
            rank_only,
        } => {
            let mut c = EngineConfig::load(Some(cfg)).map_err(|e| anyhow!(e))?;
            // The text is already read.
            c.ocr_model_dir = None;
            c.layout_model = None;
            let (e, _) = build_engine(c).await?;
            let rows: Vec<dx_eval::PageTextRow> = std::fs::read_to_string(&pages)?
                .lines()
                .filter(|l| !l.trim().is_empty())
                .map(serde_json::from_str)
                .collect::<Result<_, _>>()?;
            let cls = e
                .models
                .classifier
                .clone()
                .ok_or_else(|| anyhow!("no catalog"))?;
            let n = dx_eval::classify_text(&cls, &rows, !rank_only, &out)
                .await
                .map_err(|e| anyhow!(e))?;
            eprintln!("{n} files -> {}", out.display());
        }
        EvalCmd::ClassifySaved {
            pages,
            out,
            split,
            concurrency,
        } => {
            let mut c = EngineConfig::load(Some(cfg)).map_err(|e| anyhow!(e))?;
            // The text is already read.
            c.ocr_model_dir = None;
            c.layout_model = None;
            let (e, _) = build_engine(c).await?;
            let rows: Vec<dx_eval::PageTextRow> = std::fs::read_to_string(&pages)?
                .lines()
                .filter(|l| !l.trim().is_empty())
                .map(serde_json::from_str::<dx_eval::PageTextRow>)
                .filter(|r| {
                    r.as_ref()
                        .map_or(true, |r| split.as_deref().is_none_or(|s| r.split == s))
                })
                .collect::<Result<_, _>>()?;
            let cls = e
                .models
                .classifier
                .clone()
                .ok_or_else(|| anyhow!("no catalog"))?;
            let n = dx_eval::classify_saved(
                &cls,
                e.models.splitter.as_deref(),
                &rows,
                &out,
                concurrency,
            )
            .await
            .map_err(|e| anyhow!(e))?;
            eprintln!("{n} files -> {}", out.display());
        }
        EvalCmd::ClassifyFast {
            dataset,
            pages,
            train,
            test,
            out,
            baseline_out,
            model_out,
        } => {
            let rows: Vec<dx_eval::PageTextRow> = std::fs::read_to_string(&pages)?
                .lines()
                .filter(|l| !l.trim().is_empty())
                .map(serde_json::from_str)
                .collect::<Result<_, _>>()?;
            let catalog = dx_classify::Catalog::load(&dataset.join("catalog/types.yaml"))
                .map_err(|e| anyhow!(e))?;
            let (fast, base) = dx_eval::classify_fast(
                &dataset,
                &rows,
                &catalog,
                &train,
                &test,
                &out,
                &baseline_out,
                model_out.as_deref(),
            )
            .await
            .map_err(|e| anyhow!(e))?;
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!([fast, base]))?
            );
        }
        EvalCmd::Calibrate {
            dataset,
            pred,
            split,
            out,
        } => {
            let sel = dx_eval::Selection {
                split: Some(split),
                ..Default::default()
            };
            let (cal, n) = dx_eval::calibrate(&dataset, &pred, &sel).map_err(|e| anyhow!(e))?;
            std::fs::write(&out, serde_json::to_string_pretty(&cal)?)?;
            eprintln!(
                "fitted on {n} fields -> {} (set DX_CALIBRATION to use it)",
                out.display()
            );
        }
        EvalCmd::Cases {
            dataset,
            workflows,
            split,
        } => {
            let p = dx_eval::check_cases_on_gold(&dataset, &workflows, split.as_deref())
                .map_err(|e| anyhow!(e))?;
            for d in p.differences.iter().take(30) {
                eprintln!("{d}");
            }
            println!(
                "cases {}/{}  flags {}/{}  rules {}/{}",
                p.status_ok, p.cases, p.flags_ok, p.flags, p.rules_ok, p.rules
            );
            if p.status_ok != p.cases {
                std::process::exit(1);
            }
        }
    }
    Ok(())
}
