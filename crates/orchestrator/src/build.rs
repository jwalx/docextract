use crate::config::EngineConfig;
use crate::engine::{Engine, Models};
use dx_classify::{Catalog, Classifier, ClassifyConfig};
use dx_contracts::{ModelSet, StageError, StageResult};
use dx_embed::{HashingEmbedder, HttpEmbedder, HttpEmbedderConfig, TextEmbedder, ThumbEmbedder};
use dx_extract::{ExtractConfig, Extractor};
use dx_layout::LayoutEngine;
use dx_llm::{ChatModel, Limited, LlamaServer, LlamaServerConfig};
use dx_ocr::OcrEngine;
use dx_reread::{RereadConfig, Rereader};
use dx_split::{SplitConfig, Splitter};
use std::sync::Arc;

/// What was configured, for logs and `/v1/info`.
#[derive(Debug, Clone, serde::Serialize)]
pub struct BuildReport {
    pub ocr: String,
    pub layout: String,
    pub llm: String,
    pub vision: Option<String>,
    pub embeddings: String,
    pub catalog_types: usize,
    pub model_set: ModelSet,
    pub pdf: bool,
    pub notes: Vec<String>,
}

fn llama(
    url: &str,
    model: &str,
    key: Option<String>,
    vision: bool,
    slots: usize,
    thinking: Option<bool>,
    page_timeout_secs: u64,
) -> StageResult<Arc<dyn ChatModel>> {
    let m = LlamaServer::new(LlamaServerConfig {
        url: url.into(),
        model: model.into(),
        api_key: key,
        vision,
        thinking,
        // A slow machine may be given longer pages; one call may use them.
        timeout_secs: page_timeout_secs.max(600),
    })?;
    Ok(Arc::new(Limited::new(m, slots)))
}

/// Builds the engine from configuration. Missing optional models degrade
/// gracefully (no layout model: rule-based blocks; no vision model: no
/// second look); a missing required piece is an error.
pub async fn build_engine(cfg: EngineConfig) -> StageResult<(Engine, BuildReport)> {
    let mut notes = Vec::new();
    let llm = llama(
        &cfg.llm_url,
        &cfg.llm_model,
        cfg.llm_api_key.clone(),
        cfg.llm_vision,
        cfg.llm_slots,
        Some(cfg.llm_thinking),
        cfg.page_timeout_secs,
    )?;

    let (vision, vision_name) = match cfg.model_set {
        ModelSet::Ocria => {
            let url = cfg.ocria_url.clone().ok_or_else(|| {
                StageError::InvalidInput("model_set = ocria needs DX_OCRIA_URL".into())
            })?;
            notes.push("OCRia selected: its licence requires a commercial agreement with LlamaIndex for document-extraction products".into());
            (
                Some(llama(
                    &url,
                    &cfg.ocria_model,
                    cfg.llm_api_key.clone(),
                    true,
                    cfg.vlm_slots,
                    None,
                    cfg.page_timeout_secs,
                )?),
                Some(cfg.ocria_model.clone()),
            )
        }
        ModelSet::Open => match &cfg.vlm_url {
            Some(url) => (
                Some(llama(
                    url,
                    &cfg.vlm_model,
                    cfg.llm_api_key.clone(),
                    true,
                    cfg.vlm_slots,
                    Some(false),
                    cfg.page_timeout_secs,
                )?),
                Some(cfg.vlm_model.clone()),
            ),
            None if cfg.llm_vision => (
                // One multimodal model for both roles: saves the RAM of a
                // second model. Its own slot limit keeps crops from starving
                // extraction.
                Some(llama(
                    &cfg.llm_url,
                    &cfg.llm_model,
                    cfg.llm_api_key.clone(),
                    true,
                    cfg.vlm_slots,
                    Some(cfg.llm_thinking),
                    cfg.page_timeout_secs,
                )?),
                Some(format!("{} (text model, vision)", cfg.llm_model)),
            ),
            None => {
                notes.push(
                    "no vision model configured: the second look at weak fields is off".into(),
                );
                (None, None)
            }
        },
    };

    let (ocr, ocr_name): (Arc<dyn OcrEngine>, String) = make_ocr(&cfg, &mut notes)?;
    let (layout, layout_name): (Arc<dyn LayoutEngine>, String) = make_layout(&cfg, &mut notes)?;

    let embed: Arc<dyn TextEmbedder> = match &cfg.embed_url {
        Some(url) => Arc::new(HttpEmbedder::new(HttpEmbedderConfig {
            url: url.clone(),
            model: cfg.embed_model.clone(),
            api_key: cfg.llm_api_key.clone(),
            query_prefix: String::new(),
            dims: cfg.embed_dims,
        })?),
        None => Arc::new(HashingEmbedder::default()),
    };
    let embed_name = embed.name().to_string();

    let classifier = if cfg.catalog.exists() {
        let catalog = Catalog::load(&cfg.catalog)?;
        let mut c = Classifier::new(
            catalog,
            embed.clone(),
            Some(Arc::new(ThumbEmbedder)),
            llm.clone(),
            ClassifyConfig::default(),
        )
        .await?;
        if let Some(path) = &cfg.classifier_model {
            let text = std::fs::read_to_string(path).map_err(|e| {
                StageError::ModelUnavailable(format!("classifier model {}: {e}", path.display()))
            })?;
            let m = dx_classify::fast::FastClassifier::from_json(&text).map_err(|e| {
                StageError::ModelUnavailable(format!("classifier model {}: {e}", path.display()))
            })?;
            notes.push(format!("fast classifier: {} labelled pages", m.len()));
            c = c.with_fast(m);
        }
        Some(Arc::new(c))
    } else {
        notes.push(format!(
            "no catalog at {}: classification is off; extraction needs an explicit schema",
            cfg.catalog.display()
        ));
        None
    };
    let catalog_types = classifier
        .as_ref()
        .map(|c| c.catalog().types.len())
        .unwrap_or(0);
    let splitter = Some(Arc::new(Splitter::new(
        embed.clone(),
        Some(llm.clone()),
        SplitConfig::default(),
    )));
    let rereader = vision
        .clone()
        .map(|v| Arc::new(Rereader::new(v, llm.clone(), RereadConfig::default())));
    let extractor = Extractor::new(llm, ExtractConfig::default());

    let unwarp = make_unwarp(&cfg, &mut notes)?;
    let orient = make_orient(&cfg, &mut notes)?;
    let report = BuildReport {
        ocr: ocr_name,
        layout: layout_name,
        llm: cfg.llm_model.clone(),
        vision: vision_name,
        embeddings: embed_name,
        catalog_types,
        model_set: cfg.model_set,
        pdf: cfg!(feature = "pdfium"),
        notes,
    };
    let models = Models {
        ocr,
        layout,
        extractor,
        rereader,
        classifier,
        splitter,
        unwarp,
        orient,
        vision,
    };
    Ok((Engine::new(cfg, models), report))
}

#[allow(unused_variables)]
fn make_ocr(
    cfg: &EngineConfig,
    notes: &mut Vec<String>,
) -> StageResult<(Arc<dyn OcrEngine>, String)> {
    #[cfg(feature = "oar")]
    if let Some(dir) = &cfg.ocr_model_dir {
        let mut oc = dx_ocr::OarOcrConfig::from_dir(dir);
        oc.threads = cfg.ocr_threads;
        oc.region_batch = cfg.ocr_batch;
        oc.detection_max_side = cfg.ocr_det_max_side;
        oc.width_bucketing = cfg.ocr_width_bucketing;
        oc.cuda_device = cfg.cuda_device();
        let e = dx_ocr::OarOcr::new(&oc)?;
        return Ok((Arc::new(e), "pp-ocr".into()));
    }
    notes.push("no OCR engine: scanned pages and images will fail (build with --features oar and set DX_OCR_MODEL_DIR)".into());
    Ok((Arc::new(dx_ocr::NoOcr), "none".into()))
}

#[allow(unused_variables)]
fn make_layout(
    cfg: &EngineConfig,
    notes: &mut Vec<String>,
) -> StageResult<(Arc<dyn LayoutEngine>, String)> {
    if let Some(m) = &cfg.layout_model {
        let family = if cfg.layout_model_name.eq_ignore_ascii_case("auto") {
            let f = m
                .file_name()
                .map(|f| f.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            if f.contains("doclayoutv2") {
                "PP-DocLayoutV2"
            } else if f.contains("doclayoutv3") {
                "PP-DocLayoutV3"
            } else if f.contains("doclayout") {
                "PP-DocLayoutV4"
            } else {
                "heron"
            }
            .to_string()
        } else {
            cfg.layout_model_name.clone()
        };
        #[cfg(feature = "oar")]
        if family.to_lowercase().starts_with("pp-doclayout") {
            let e = dx_layout::PpDocLayout::new(&dx_layout::PpDocLayoutConfig {
                model: m.clone(),
                model_name: family.clone(),
                threshold: 0.3,
                cuda_device: cfg.cuda_device(),
                threads: None,
            })?;
            return Ok((Arc::new(e), family.to_lowercase()));
        }
        #[cfg(feature = "onnx")]
        if family.eq_ignore_ascii_case("heron") {
            let e = dx_layout::HeronOnnx::new(dx_layout::HeronConfig {
                model: m.clone(),
                input_size: 640,
                threshold: 0.4,
                threads: 2,
            })?;
            return Ok((Arc::new(e), "heron".into()));
        }
        notes.push(format!(
            "layout model {family} needs a build with its feature (oar or onnx)"
        ));
    }
    notes.push("no layout model: blocks come from text geometry".into());
    Ok((Arc::new(dx_layout::NoLayout), "none".into()))
}

/// UVDoc page flattening for photographed pages, when `unwarp_model` is set.
#[allow(unused_variables)]
fn make_unwarp(
    cfg: &EngineConfig,
    notes: &mut Vec<String>,
) -> StageResult<Option<crate::engine::UnwarpFn>> {
    let Some(path) = &cfg.unwarp_model else {
        return Ok(None);
    };
    #[cfg(feature = "oar")]
    {
        let u = Arc::new(dx_ocr::Unwarper::new(
            path,
            cfg.cuda_device(),
            cfg.ocr_threads,
        )?);
        notes.push("photographed pages are flattened (UVDoc) before layout and OCR".into());
        Ok(Some(Arc::new(move |png: &[u8]| u.unwarp_png(png))))
    }
    #[cfg(not(feature = "oar"))]
    {
        notes.push("unwarp_model ignored: built without the oar feature".into());
        Ok(None)
    }
}

/// Page orientation: `doc_ori.onnx` next to the OCR models. Without it pages
/// are read as they come.
#[allow(unused_variables)]
fn make_orient(
    cfg: &EngineConfig,
    notes: &mut Vec<String>,
) -> StageResult<Option<crate::engine::OrientFn>> {
    #[cfg(feature = "oar")]
    if let Some(dir) = &cfg.ocr_model_dir {
        let path = dir.join("doc_ori.onnx");
        if path.exists() {
            let o = Arc::new(dx_ocr::Orienter::new(&path)?);
            return Ok(Some(Arc::new(move |png: &[u8]| o.quarter_turns(png))));
        }
        notes.push("no doc_ori.onnx with the OCR models: sideways pages are not turned".into());
    }
    Ok(None)
}
