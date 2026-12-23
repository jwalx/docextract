use crate::cache::PageCache;
use crate::config::EngineConfig;
use dx_classify::{Classifier, ClassifyInput, apply_fit, key_field_fit};
use dx_contracts::*;
use dx_extract::{Extractor, TypeHint};
use dx_ingest::{FileKind, Limits, ingest};
use dx_layout::LayoutEngine;
use dx_ocr::OcrEngine;
use dx_pagemap::{PageMapInput, RegionTable};
use dx_render::{ImageSource, PageRender, PageSource};
use dx_reread::{PageRaster, Rereader};
use dx_schema::CompiledSchema;
use dx_split::{SplitPage, Splitter};
use dx_verify::{VerifyOptions, revalidate, verify_page};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;

/// Flattens a page image (PNG in, PNG out).
pub type UnwarpFn = Arc<dyn Fn(&[u8]) -> StageResult<Vec<u8>> + Send + Sync>;

/// Counter-clockwise quarter turns that bring a page image (PNG) upright, and
/// how sure the model is.
pub type OrientFn = Arc<dyn Fn(&[u8]) -> StageResult<(u8, f32)> + Send + Sync>;

/// Surer than this before a page is turned: turning an upright page loses it.
const MIN_ORIENTATION_SCORE: f32 = 0.6;

/// The models and engines the pipeline uses.
#[derive(Clone)]
pub struct Models {
    pub ocr: Arc<dyn OcrEngine>,
    pub layout: Arc<dyn LayoutEngine>,
    pub extractor: Extractor,
    pub rereader: Option<Arc<Rereader>>,
    pub classifier: Option<Arc<Classifier>>,
    pub splitter: Option<Arc<Splitter>>,
    /// Flattens photographed pages (UVDoc) before layout and OCR.
    pub unwarp: Option<UnwarpFn>,
    /// Turns sideways and upside-down scans upright.
    pub orient: Option<OrientFn>,
    /// Reads stamps, signatures, logos and charts from their crops.
    pub vision: Option<Arc<dyn dx_llm::ChatModel>>,
}

/// What to extract.
#[derive(Debug, Clone, Default, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ExtractRequest {
    /// Catalog type id; its schema is used.
    #[serde(default)]
    pub type_id: Option<String>,
    /// An explicit schema (overrides the type's).
    #[serde(default)]
    pub schema: Option<Value>,
    #[serde(default)]
    pub mode: Option<Mode>,
    /// Only these pages (1-based); all pages when empty.
    #[serde(default)]
    pub pages: Vec<u32>,
}

/// One document found in a file by `process`.
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct SegmentResult {
    pub pages: Vec<u32>,
    pub label: String,
    pub classification: Classification,
    /// Extracted data in the type's schema (generic fields for `unknown`).
    pub data: Value,
    pub result: ExtractionResult,
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ProcessResult {
    pub document_id: String,
    pub segments: Vec<SegmentResult>,
    pub timings_ms: BTreeMap<String, u64>,
    pub version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ClassifyResult {
    pub document_id: String,
    pub segments: Vec<SegmentLabel>,
    #[serde(default)]
    pub breaks: Vec<dx_split::BreakScore>,
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct SegmentLabel {
    pub pages: Vec<u32>,
    pub label: String,
    pub classification: Classification,
}

/// Schema used for documents of unknown type: the generic facts every
/// document has, so an unknown document still yields something useful.
pub fn generic_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "title": {"type": "string", "description": "The document's title or heading"},
            "document_number": {"type": "string", "description": "Its own reference or number, if any"},
            "document_date": {"type": "string", "format": "date"},
            "issuer": {"type": "string", "description": "Who issued or sent it"},
            "recipient": {"type": "string", "description": "Who it is addressed to"},
            "total_amount": {"type": "number", "x-format": "amount"},
            "currency": {"type": "string", "x-format": "currency"},
            "key_values": {"type": "array", "description": "Other labelled values printed on the page", "maxItems": 30,
                "items": {"type": "object", "properties": {"label": {"type": "string"}, "value": {"type": "string"}}}}
        }
    })
}

/// One page, prepared for extraction.
pub struct PreparedPage {
    pub model: PageModel,
    pub text: PageText,
    pub carry_out: CarryOver,
    /// PNG at `render_dpi`.
    pub png: Vec<u8>,
    pub px_to_pt: f32,
    /// Pictures, stamps, charts and signature areas to read.
    pub graphics: Vec<dx_graphics::Candidate>,
    pub timings: BTreeMap<String, u64>,
}

/// The pipeline: CPU stages on a bounded blocking pool, model stages through
/// slot-limited clients, results cached by content.
pub struct Engine {
    pub cfg: EngineConfig,
    pub models: Models,
    cpu: Arc<Semaphore>,
    schemas: parking_lot::RwLock<HashMap<String, Arc<CompiledSchema>>>,
    cache: PageCache,
    version: String,
    calibrator: dx_verify::Calibrator,
}

fn ms(t: Instant) -> u64 {
    t.elapsed().as_millis() as u64
}

impl Engine {
    pub fn new(cfg: EngineConfig, models: Models) -> Self {
        let cpu = Arc::new(Semaphore::new(cfg.cpu_threads()));
        let cache = PageCache::new(cfg.cache_pages);
        let calibrator = cfg
            .calibration
            .as_ref()
            .and_then(|p| {
                match std::fs::read_to_string(p)
                    .map_err(|e| e.to_string())
                    .and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string()))
                {
                    Ok(c) => Some(c),
                    Err(e) => {
                        tracing::warn!("calibration file {} not used: {e}", p.display());
                        None
                    }
                }
            })
            .unwrap_or_default();
        Self {
            cfg,
            models,
            cpu,
            schemas: Default::default(),
            cache,
            version: env!("CARGO_PKG_VERSION").to_string(),
            calibrator,
        }
    }

    pub fn version(&self) -> &str {
        &self.version
    }

    /// Opens a file as a page source.
    pub fn open(
        &self,
        bytes: Vec<u8>,
        name: Option<&str>,
    ) -> StageResult<(dx_ingest::Ingested, Arc<dyn PageSource>)> {
        let info = ingest(
            &bytes,
            name,
            &Limits {
                max_bytes: self.cfg.max_bytes,
                max_pages: self.cfg.max_pages,
            },
        )?;
        let src: Arc<dyn PageSource> = match info.kind {
            FileKind::Pdf => self.open_pdf(bytes)?,
            FileKind::Tiff => Arc::new(dx_render::TiffSource::new(&bytes)?),
            _ => Arc::new(ImageSource::new(&bytes)?),
        };
        if src.page_count() == 0 {
            return Err(StageError::InvalidInput("the document has no pages".into()));
        }
        if src.page_count() > self.cfg.max_pages {
            return Err(StageError::InvalidInput(format!(
                "{} pages; the limit is {}",
                src.page_count(),
                self.cfg.max_pages
            )));
        }
        Ok((info, src))
    }

    #[cfg(feature = "pdfium")]
    fn open_pdf(&self, bytes: Vec<u8>) -> StageResult<Arc<dyn PageSource>> {
        let lib = dx_render::PdfiumLib::get(self.cfg.pdfium_path.as_deref())?;
        Ok(Arc::new(dx_render::PdfSource::open(lib, bytes)?))
    }

    #[cfg(not(feature = "pdfium"))]
    fn open_pdf(&self, _bytes: Vec<u8>) -> StageResult<Arc<dyn PageSource>> {
        Err(StageError::Unsupported(
            "PDF support needs the `pdfium` build feature".into(),
        ))
    }

    /// The compiled schema for a catalog type.
    pub fn schema_for_type(&self, type_id: &str) -> StageResult<Arc<CompiledSchema>> {
        if let Some(s) = self.schemas.read().get(type_id) {
            return Ok(s.clone());
        }
        let compiled = if type_id == Classification::UNKNOWN {
            CompiledSchema::compile(&generic_schema())?
        } else {
            let cls = self
                .models
                .classifier
                .as_ref()
                .ok_or_else(|| StageError::InvalidInput("no catalog loaded".into()))?;
            if cls.catalog().get(type_id).is_none() {
                return Err(StageError::InvalidInput(format!(
                    "unknown document type {type_id}"
                )));
            }
            match cls.catalog().schema_path(type_id) {
                Some(path) => {
                    let text = std::fs::read_to_string(&path)
                        .map_err(|e| StageError::Internal(format!("{}: {e}", path.display())))?;
                    CompiledSchema::from_text(&text)?
                }
                // A type that is only recognised so far: the generic facts.
                None => CompiledSchema::compile(&generic_schema())?,
            }
        };
        let a = Arc::new(compiled);
        self.schemas.write().insert(type_id.to_string(), a.clone());
        Ok(a)
    }

    fn type_hint(&self, type_id: Option<&str>) -> TypeHint {
        let t = type_id.and_then(|id| self.models.classifier.as_ref()?.catalog().get(id).cloned());
        match t {
            Some(t) => TypeHint {
                name: t.name,
                description: Some(t.description),
            },
            None => TypeHint {
                name: type_id.unwrap_or_default().replace('_', " "),
                description: None,
            },
        }
    }

    async fn blocking<T: Send + 'static>(
        &self,
        ctx: &StageCtx,
        f: impl FnOnce() -> StageResult<T> + Send + 'static,
    ) -> StageResult<T> {
        let _permit = tokio::select! {
            p = self.cpu.clone().acquire_owned() => p.map_err(|_| StageError::Internal("cpu pool closed".into()))?,
            _ = ctx.cancel.cancelled() => return Err(StageError::Cancelled),
        };
        tokio::task::spawn_blocking(f)
            .await
            .map_err(|e| StageError::Internal(format!("worker panicked: {e}")))?
    }

    /// Render, read (native text or OCR), detect layout, rebuild tables and
    /// build the page model for one page.
    pub async fn prepare_page(
        &self,
        src: Arc<dyn PageSource>,
        doc_id: &str,
        number: u32,
        carry_in: Option<CarryOver>,
        ctx: &StageCtx,
    ) -> StageResult<PreparedPage> {
        let mut timings = BTreeMap::new();
        let t = Instant::now();
        let dpi = self.cfg.render_dpi;
        let s2 = src.clone();
        let PageRender { page, png } = self.blocking(ctx, move || s2.render(number, dpi)).await?;
        timings.insert("render".into(), ms(t));
        // A page scanned or photographed sideways is turned first; every later
        // render of it comes from the turned source.
        let mut turned = 0;
        let (src, page, png) = match &self.models.orient {
            Some(f) if !page.text_layer_ok => {
                let t = Instant::now();
                let f = f.clone();
                let r = self
                    .blocking(ctx, move || {
                        let (turns, score) = f(&png)?;
                        if turns == 0 || score < MIN_ORIENTATION_SCORE {
                            return Ok((0, src, page, png));
                        }
                        let src: Arc<dyn PageSource> =
                            Arc::new(dx_render::RotatedSource::new(src, turns));
                        let PageRender { page, png } = src.render(number, dpi)?;
                        Ok((turns, src, page, png))
                    })
                    .await?;
                timings.insert("orient".into(), ms(t));
                turned = r.0;
                (r.1, r.2, r.3)
            }
            _ => (src, page, png),
        };
        // A photographed page is flattened first (curl, perspective).
        let png = match &self.models.unwarp {
            Some(f)
                if page
                    .text_layer_reasons
                    .iter()
                    .any(|r| r == dx_render::IMAGE_INPUT) =>
            {
                let t = Instant::now();
                let f = f.clone();
                let r = self.blocking(ctx, move || f(&png)).await?;
                timings.insert("unwarp".into(), ms(t));
                r
            }
            _ => png,
        };
        // A scan fed in at a slant is straightened first, so table rows stay
        // rows for layout, OCR and the crops.
        let (png, skew) = if !page.text_layer_ok && self.cfg.deskew {
            let t = Instant::now();
            let r = self
                .blocking(ctx, move || crate::deskew::deskew_png(png))
                .await?;
            timings.insert("deskew".into(), ms(t));
            r
        } else {
            (png, 0.0)
        };
        let px_to_pt = page
            .image
            .as_ref()
            .map(|i| i.px_to_pt())
            .unwrap_or(72.0 / dpi);

        // Layout first: on scans its regions decide what is read from crops.
        let t = Instant::now();
        let layout = self.models.layout.clone();
        let img = png.clone();
        let regions = self
            .blocking(ctx, move || layout.detect(&img, px_to_pt))
            .await?
            .regions;
        timings.insert("layout".into(), ms(t));

        let t = Instant::now();
        let (words, source) = if page.text_layer_ok {
            (page.native_words.clone(), TextSourceMix::Native)
        } else {
            let text_regions: Vec<Region> = regions
                .iter()
                .filter(|r| {
                    crate::crops::has_text(r.kind) && r.score >= dx_pagemap::MIN_REGION_SCORE
                })
                .cloned()
                .collect();
            let by_region = self.cfg.ocr_by_region && !text_regions.is_empty();
            let refine = self.cfg.ocr_refine_below;
            let crop_dpi = self.cfg.crop_dpi;
            let ocr = self.models.ocr.clone();
            let img = png.clone();
            let s3 = src.clone();
            let words = self
                .blocking(ctx, move || {
                    let mut first = ocr.recognize(&img, px_to_pt)?;
                    if by_region {
                        let hi = s3.render(number, crop_dpi)?;
                        // Images are never upscaled: use the dpi actually rendered.
                        let dpi = hi.page.image.as_ref().map_or(crop_dpi, |i| i.dpi);
                        let hi_png = crate::deskew::rotate_png(hi.png, skew)?;
                        let hi = crate::crops::HiRes::new(&hi_png, dpi)?;
                        return crate::crops::read_regions(
                            ocr.as_ref(),
                            &hi,
                            &text_regions,
                            first.words,
                        );
                    }
                    if refine > 0.0 && first.lines.iter().any(|l| l.confidence < refine) {
                        let hi = s3.render(number, crop_dpi)?;
                        // Images are never upscaled: use the dpi actually rendered.
                        let dpi = hi.page.image.as_ref().map_or(crop_dpi, |i| i.dpi);
                        let hi_png = crate::deskew::rotate_png(hi.png, skew)?;
                        let hi = crate::crops::HiRes::new(&hi_png, dpi)?;
                        crate::crops::refine_lines(ocr.as_ref(), &hi, &mut first, refine)?;
                    }
                    Ok(first.words)
                })
                .await?;
            timings.insert("ocr".into(), ms(t));
            (words, TextSourceMix::Ocr)
        };

        let t = Instant::now();
        let is_table =
            |r: &Region| r.kind == BlockKind::Table && r.score >= dx_pagemap::MIN_REGION_SCORE;
        // Printed grid lines first; the gaps between words when there are none.
        let grey = if self.cfg.ruled_tables && regions.iter().any(is_table) {
            let img = png.clone();
            self.blocking(ctx, move || Ok(image::load_from_memory(&img).ok()))
                .await?
                .map(|i| i.into_luma8())
        } else {
            None
        };
        let tables: Vec<RegionTable> = regions
            .iter()
            .enumerate()
            .filter(|(_, r)| is_table(r))
            .filter_map(|(i, r)| {
                let ruled = grey.as_ref().and_then(|g| {
                    let img = dx_tables::Gray {
                        data: g.as_raw(),
                        width: g.width() as usize,
                        height: g.height() as usize,
                    };
                    dx_tables::ruled_table(img, px_to_pt, &words, &r.bbox, page.height)
                });
                let grid = dx_tables::grid_table(&words, &r.bbox, page.height, &Default::default());
                dx_tables::pick_table(ruled, grid).map(|table| RegionTable { region: i, table })
            })
            .collect();
        timings.insert("tables".into(), ms(t));

        let t = Instant::now();
        let graphic_regions = if self.cfg.graphics {
            regions.clone()
        } else {
            vec![]
        };
        let out = dx_pagemap::build(PageMapInput {
            document_id: doc_id.to_string(),
            number,
            width: page.width,
            height: page.height,
            words,
            regions,
            tables,
            text_source: source,
            image_ref: None,
            carry_in,
        });
        timings.insert("pagemap".into(), ms(t));
        let mut model = out.page;
        if !page.text_layer_ok && !page.text_layer_reasons.is_empty() {
            model
                .warnings
                .push(format!("OCR used: {}", page.text_layer_reasons.join("; ")));
        }
        if turned != 0 {
            model.warnings.push(format!(
                "page turned {} degrees counter-clockwise to read it; boxes refer to the turned page",
                turned as u32 * 90
            ));
        }
        if model.word_count() == 0 {
            model.warnings.push("no text found on the page".into());
        }
        let graphics = if self.cfg.graphics {
            dx_graphics::candidates(&graphic_regions, &model, dx_pagemap::MIN_REGION_SCORE)
        } else {
            vec![]
        };
        Ok(PreparedPage {
            graphics,
            model,
            text: out.text,
            carry_out: out.carry_out,
            png,
            px_to_pt,
            timings,
        })
    }

    /// Reads the page's graphics. Kept out of the page cache, whose key is the
    /// page's text: two pages can carry the same text and different stamps.
    async fn read_graphics(
        &self,
        p: &PreparedPage,
        mode: Mode,
        r: &mut PageResult,
        ctx: &StageCtx,
    ) -> StageResult<()> {
        if p.graphics.is_empty() {
            return Ok(());
        }
        let t = Instant::now();
        let vision = (mode == Mode::Accurate)
            .then_some(self.models.vision.as_ref())
            .flatten();
        match dx_graphics::read_graphics(
            p.model.number,
            &p.png,
            1.0 / p.px_to_pt,
            p.graphics.clone(),
            vision,
            ctx,
        )
        .await
        {
            Ok((g, warnings)) => {
                r.graphics = g;
                r.warnings.extend(warnings);
            }
            Err(StageError::Cancelled) => return Err(StageError::Cancelled),
            // Values matter more than pictures: keep the page.
            Err(e) => r.warnings.push(format!("graphics skipped: {e}")),
        }
        r.timings_ms.insert("graphics".into(), ms(t));
        Ok(())
    }

    /// Extract → verify → (second look) for one prepared page.
    pub async fn extract_page(
        &self,
        p: &PreparedPage,
        schema: &CompiledSchema,
        hint: &TypeHint,
        mode: Mode,
        ctx: &StageCtx,
    ) -> StageResult<PageResult> {
        let key = self.cache.key(
            &p.model,
            &schema.hash(),
            mode,
            self.models.extractor.model_name(),
        );
        if let Some(hit) = self.cache.get(&key).await {
            return Ok(hit);
        }
        let mut timings = p.timings.clone();
        if p.model.word_count() == 0 {
            let mut r = PageResult {
                page: p.model.number,
                data: schema.null_skeleton(),
                warnings: p.model.warnings.clone(),
                ..Default::default()
            };
            r.timings_ms = timings;
            return Ok(r);
        }
        let t = Instant::now();
        let ex = self
            .models
            .extractor
            .extract(&p.text, schema, hint, ctx)
            .await?;
        timings.insert("extract".into(), ms(t));

        let t = Instant::now();
        let opts = VerifyOptions {
            review_threshold: self.cfg.review_threshold,
            calibrator: self.calibrator.clone(),
            ..Default::default()
        };
        let (mut result, weak) = verify_page(&p.model, schema, &ex.drafts, &opts);
        for path in &ex.disagreements {
            for (k, f) in result.fields.iter_mut() {
                if k == path || k.starts_with(&format!("{path}.")) {
                    f.confidence *= 0.9;
                    f.issues.push("windows of this page disagreed".into());
                }
            }
        }
        timings.insert("verify".into(), ms(t));

        if mode == Mode::Accurate
            && !weak.is_empty()
            && let Some(rr) = &self.models.rereader
        {
            let t = Instant::now();
            // Re-render at crop resolution only when needed.
            let raster = PageRaster {
                bytes: p.png.clone(),
                scale: 1.0 / p.px_to_pt,
                regions: p.model.blocks.iter().map(|b| b.bbox).collect(),
            };
            match rr.reread(&mut result, &weak, &raster, schema, ctx).await {
                Ok(_) => revalidate(schema, &mut result),
                Err(e) if !matches!(e, StageError::Cancelled) => {
                    result.warnings.push(format!("second look skipped: {e}"))
                }
                Err(e) => return Err(e),
            }
            timings.insert("reread".into(), ms(t));
        }
        result.warnings.extend(p.model.warnings.iter().cloned());
        result.timings_ms = timings;
        self.cache.put(key, result.clone()).await;
        Ok(result)
    }

    /// Extracts a whole file with one schema, page by page.
    pub async fn extract(
        &self,
        bytes: Vec<u8>,
        name: Option<&str>,
        req: &ExtractRequest,
        ctx: &StageCtx,
    ) -> StageResult<ExtractionResult> {
        ctx.check()?;
        let (info, src) = self.open(bytes, name)?;
        let schema = match (&req.schema, &req.type_id) {
            (Some(s), _) => Arc::new(CompiledSchema::compile(s)?),
            (None, Some(t)) => self.schema_for_type(t)?,
            (None, None) => {
                return Err(StageError::InvalidInput(
                    "give a document type or a schema".into(),
                ));
            }
        };
        let pages: Vec<u32> = if req.pages.is_empty() {
            (1..=src.page_count()).collect()
        } else {
            req.pages.clone()
        };
        let mut result = self
            .extract_pages(
                &info.hash,
                src,
                &pages,
                &schema,
                req.type_id.as_deref(),
                req.mode.unwrap_or(self.cfg.mode),
                ctx,
            )
            .await?;
        if let Some(t) = &req.type_id {
            result.classification = Some(Classification {
                label: t.clone(),
                confidence: 1.0,
                method: ClassMethod::Given,
                evidence: vec![],
                reason: "type given by the caller".into(),
                runner_up: None,
                candidates: vec![],
                fit: None,
                needs_review: false,
            });
        }
        Ok(result)
    }

    /// Runs pages one at a time (the next page receives the previous page's
    /// carry-over), then merges.
    #[allow(clippy::too_many_arguments)]
    pub async fn extract_pages(
        &self,
        doc_id: &str,
        src: Arc<dyn PageSource>,
        pages: &[u32],
        schema: &CompiledSchema,
        type_id: Option<&str>,
        mode: Mode,
        ctx: &StageCtx,
    ) -> StageResult<ExtractionResult> {
        let started = Instant::now();
        let doc_deadline = started + Duration::from_secs(self.cfg.document_timeout_secs);
        let hint = self.type_hint(type_id);
        let mut results = Vec::new();
        let mut summaries = Vec::new();
        let mut graphics = Vec::new();
        let mut timings: BTreeMap<String, u64> = BTreeMap::new();
        let mut carry: Option<CarryOver> = None;
        let mut partial = false;
        // Pages are prepared in order, because each needs the previous
        // page's layout (an open table's columns). Extraction only needs the
        // prepared page, so up to `page_parallelism` pages of one document
        // are read by the model at once, and results are kept in page order.
        type PageOutcome = (u32, Option<PreparedPage>, StageResult<PageResult>);
        let parallel = self.cfg.page_parallelism.max(1);
        let mut inflight: futures::stream::FuturesOrdered<
            std::pin::Pin<Box<dyn std::future::Future<Output = PageOutcome> + Send + '_>>,
        > = futures::stream::FuturesOrdered::new();
        let mut outcomes: Vec<PageOutcome> = Vec::with_capacity(pages.len());
        let hint = &hint;
        for &n in pages {
            ctx.check()?;
            if Instant::now() >= doc_deadline {
                partial = true;
                break;
            }
            let page_ctx = StageCtx {
                request_id: format!("{}:p{n}", ctx.request_id),
                cancel: ctx.cancel.child_token(),
                deadline: Some(
                    (Instant::now() + Duration::from_secs(self.cfg.page_timeout_secs))
                        .min(doc_deadline),
                ),
            };
            match self
                .prepare_page(src.clone(), doc_id, n, carry.clone(), &page_ctx)
                .await
            {
                Ok(prepared) => {
                    carry = Some(prepared.carry_out.clone());
                    inflight.push_back(Box::pin(async move {
                        let mut r = self
                            .extract_page(&prepared, schema, hint, mode, &page_ctx)
                            .await;
                        if let Ok(page) = &mut r
                            && let Err(e) =
                                self.read_graphics(&prepared, mode, page, &page_ctx).await
                        {
                            r = Err(e);
                        }
                        (n, Some(prepared), r)
                    }));
                }
                Err(StageError::Cancelled) => return Err(StageError::Cancelled),
                Err(e) => {
                    carry = None;
                    inflight.push_back(Box::pin(async move { (n, None, Err(e)) }));
                }
            }
            while inflight.len() >= parallel {
                if let Some(o) = futures::StreamExt::next(&mut inflight).await {
                    outcomes.push(o);
                }
            }
        }
        while let Some(o) = futures::StreamExt::next(&mut inflight).await {
            outcomes.push(o);
        }
        for (n, prepared, outcome) in outcomes {
            match (prepared, outcome) {
                (Some(prepared), Ok(mut r)) => {
                    graphics.append(&mut r.graphics);
                    for (k, v) in &r.timings_ms {
                        *timings.entry(k.clone()).or_default() += v;
                    }
                    summaries.push(PageSummary {
                        number: n,
                        text_source: prepared.model.text_source,
                        blocks: prepared.model.blocks.len() as u32,
                        rereads: r.rereads,
                        warnings: r.warnings.clone(),
                    });
                    results.push(r);
                }
                (_, Err(StageError::Cancelled)) => return Err(StageError::Cancelled),
                (_, Err(e)) => {
                    tracing::warn!(page = n, error = %e, "page failed");
                    summaries.push(PageSummary {
                        number: n,
                        warnings: vec![format!("page failed: {e}")],
                        ..Default::default()
                    });
                    partial = true;
                }
                (None, Ok(_)) => unreachable!("a page without preparation has no result"),
            }
        }
        if results.is_empty()
            && let Some(s) = summaries.first()
        {
            return Err(StageError::ModelUnavailable(s.warnings.join("; ")));
        }
        let merged = dx_merge::merge(schema, &results, self.cfg.review_threshold);
        timings.insert("total".into(), ms(started));
        // Results key fields by JSON-Pointer-style paths (`line_items/0/amount`).
        let fields = merged
            .fields
            .into_iter()
            .map(|(k, mut f)| {
                f.path = dx_schema::pointer(&f.path);
                (dx_schema::pointer(&k), f)
            })
            .collect();
        Ok(ExtractionResult {
            document_id: doc_id.to_string(),
            data: merged.data,
            fields,
            needs_review: merged
                .needs_review
                .iter()
                .map(|p| dx_schema::pointer(p))
                .collect(),
            validation: merged.validation,
            classification: None,
            pages: summaries,
            graphics,
            timings_ms: timings,
            mode,
            model_set: self.cfg.model_set,
            partial,
            version: self.version.clone(),
        })
    }

    /// Splits a file into documents and classifies each.
    pub async fn classify(
        &self,
        bytes: Vec<u8>,
        name: Option<&str>,
        mode: Mode,
        ctx: &StageCtx,
    ) -> StageResult<(ClassifyResult, Arc<dyn PageSource>, Vec<PreparedPage>)> {
        let (info, src) = self.open(bytes, name)?;
        let cls = self
            .models
            .classifier
            .clone()
            .ok_or_else(|| StageError::InvalidInput("no catalog loaded".into()))?;
        let mut prepared = Vec::new();
        for n in 1..=src.page_count() {
            prepared.push(
                self.prepare_page(src.clone(), &info.hash, n, None, ctx)
                    .await?,
            );
        }
        let split_pages: Vec<SplitPage> = prepared
            .iter()
            .map(|p| SplitPage {
                number: p.model.number,
                text: dx_classify::strip_ids(&p.text.text),
            })
            .collect();
        let (segments, breaks) = match &self.models.splitter {
            Some(s) => s.split(&split_pages, ctx).await?,
            None => (
                vec![Segment {
                    pages: split_pages.iter().map(|p| p.number).collect(),
                    classification: None,
                }],
                vec![],
            ),
        };
        // Starts of documents the fast first pass is sure of, which text
        // similarity alone can miss.
        let hints: Vec<Option<(String, bool)>> = prepared
            .iter()
            .map(|p| cls.fast_page(&p.text.text))
            .collect();
        let segments: Vec<Segment> =
            dx_classify::add_sure_breaks(segments.into_iter().map(|s| s.pages).collect(), &hints)
                .into_iter()
                .map(|pages| Segment {
                    pages,
                    classification: None,
                })
                .collect();
        let mut labels = Vec::new();
        for seg in segments {
            let first = &prepared[(seg.pages[0] - 1) as usize];
            let mut text = first.text.text.clone();
            if let Some(second) = seg
                .pages
                .get(1)
                .and_then(|n| prepared.get((*n - 1) as usize))
            {
                text.push_str("\n\n");
                text.push_str(&second.text.text);
            }
            let c = cls
                .classify(
                    &ClassifyInput {
                        text,
                        thumbnail: Some(first.png.clone()),
                        mode,
                    },
                    ctx,
                )
                .await?;
            labels.push(SegmentLabel {
                pages: seg.pages,
                label: c.label.clone(),
                classification: c,
            });
        }
        Ok((
            ClassifyResult {
                document_id: info.hash,
                segments: labels,
                breaks,
            },
            src,
            prepared,
        ))
    }

    /// Splits, classifies and extracts every document in a file, with the
    /// extraction-fit check confirming or correcting each label.
    pub async fn process(
        &self,
        bytes: Vec<u8>,
        name: Option<&str>,
        mode: Option<Mode>,
        ctx: &StageCtx,
    ) -> StageResult<ProcessResult> {
        let started = Instant::now();
        let mode = mode.unwrap_or(self.cfg.mode);
        let (cls, src, _prepared) = self.classify(bytes, name, mode, ctx).await?;
        let mut segments = Vec::new();
        for seg in cls.segments {
            let mut c = seg.classification;
            let schema = self.schema_for_type(&c.label)?;
            let mut result = self
                .extract_pages(
                    &cls.document_id,
                    src.clone(),
                    &seg.pages,
                    &schema,
                    Some(&c.label),
                    mode,
                    ctx,
                )
                .await?;
            if !c.is_unknown() {
                let key_fields = self
                    .models
                    .classifier
                    .as_ref()
                    .and_then(|k| k.catalog().get(&c.label))
                    .map(|t| t.key_fields.clone())
                    .unwrap_or_default();
                let fit = key_field_fit(&key_fields, &result.fields);
                let mut runner_fit = None;
                let mut runner_result = None;
                if fit < 0.6
                    && let Some(r) = c.runner_up.clone()
                {
                    let rs = self.schema_for_type(&r)?;
                    let rr = self
                        .extract_pages(
                            &cls.document_id,
                            src.clone(),
                            &seg.pages,
                            &rs,
                            Some(&r),
                            mode,
                            ctx,
                        )
                        .await?;
                    let rk = self
                        .models
                        .classifier
                        .as_ref()
                        .and_then(|k| k.catalog().get(&r))
                        .map(|t| t.key_fields.clone())
                        .unwrap_or_default();
                    runner_fit = Some(key_field_fit(&rk, &rr.fields));
                    runner_result = Some(rr);
                }
                if apply_fit(&mut c, fit, runner_fit, 0.6)
                    && let Some(rr) = runner_result
                {
                    result = rr;
                }
            }
            result.classification = Some(c.clone());
            segments.push(SegmentResult {
                pages: seg.pages,
                label: c.label.clone(),
                data: result.data.clone(),
                classification: c,
                result,
            });
        }
        let mut timings = BTreeMap::new();
        timings.insert("total".into(), ms(started));
        Ok(ProcessResult {
            document_id: cls.document_id,
            segments,
            timings_ms: timings,
            version: self.version.clone(),
        })
    }
}
