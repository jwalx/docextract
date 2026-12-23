use dx_contracts::{Mode, ModelSet};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Engine settings. Read from `docextract.toml` and `DX_*` environment
/// variables (environment wins), e.g. `DX_LLM_URL=http://llm:8080`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct EngineConfig {
    pub mode: Mode,
    pub model_set: ModelSet,
    pub review_threshold: f32,
    /// Resolution for OCR and layout.
    pub render_dpi: f32,
    /// Resolution of the image the second look crops from.
    pub crop_dpi: f32,
    pub max_pages: u32,
    pub max_bytes: usize,
    /// Per-page time limit; a page over it is returned as failed.
    pub page_timeout_secs: u64,
    /// Whole-document limit; pages after it are skipped and the result is partial.
    pub document_timeout_secs: u64,
    /// Threads for CPU stages (render, OCR, layout). 0 = number of cores.
    pub cpu_workers: usize,

    pub llm_url: String,
    pub llm_model: String,
    pub llm_slots: usize,
    /// Pages of one document read by the language model at once (pages are
    /// still prepared in order). Set it to the model server's free slots.
    pub page_parallelism: usize,
    pub llm_api_key: Option<String>,
    /// Sent as `chat_template_kwargs.enable_thinking`. Qwen3.5 thinks by
    /// default; extraction wants direct, grammar-forced answers, so false.
    pub llm_thinking: bool,
    /// The text model also reads images (Qwen3.5 is natively multimodal and
    /// the server is started with `--mmproj`): use it for the second look
    /// when no separate `vlm_url` is set, so one model serves both roles.
    pub llm_vision: bool,
    /// Separate vision model for the second look, for example
    /// PaddleOCR-VL-1.6 or GLM-OCR; overrides `llm_vision`.
    pub vlm_url: Option<String>,
    pub vlm_model: String,
    pub vlm_slots: usize,
    /// OCRia endpoint, used as the vision model when `model_set = ocria`.
    pub ocria_url: Option<String>,
    pub ocria_model: String,
    /// Embeddings endpoint; the built-in hashing embedder is used when unset.
    pub embed_url: Option<String>,
    pub embed_model: String,
    pub embed_dims: usize,

    pub ocr_model_dir: Option<PathBuf>,
    /// Fast first-pass classifier (JSON from `docextract eval classify-fast
    /// --model-out`). Confident pages skip the LLM.
    pub classifier_model: Option<PathBuf>,
    /// OCR tuning: threads per inference, lines per recognition batch,
    /// longest detection side in pixels, width bucketing. Unset: defaults.
    pub ocr_threads: Option<usize>,
    pub ocr_batch: Option<usize>,
    pub ocr_det_max_side: Option<u32>,
    pub ocr_width_bucketing: bool,
    /// With a layout model, read each text region of a scan from its own
    /// crop at `crop_dpi` (plus a full-page pass for anything outside the
    /// regions).
    pub ocr_by_region: bool,
    /// Report stamps, signatures, logos, photos, charts and barcodes in
    /// `graphics`. The vision model reads them in accurate mode.
    pub graphics: bool,
    /// Read table cells from printed grid lines where a table has them.
    pub ruled_tables: bool,
    /// Straighten tilted scans before layout and OCR.
    pub deskew: bool,
    /// UVDoc model that flattens photographed pages (curl, perspective).
    pub unwarp_model: Option<std::path::PathBuf>,
    /// Without regions, read lines whose OCR score is below this again from
    /// a crop at `crop_dpi`. 0 turns it off.
    pub ocr_refine_below: f32,
    /// `cpu`, or `cuda` / `cuda:N` to run OCR and layout on an NVIDIA GPU
    /// (needs the onnxruntime-gpu library in `ORT_DYLIB_PATH`).
    pub device: String,
    /// Layout model family for `layout_model`: `auto` (from the file name),
    /// `PP-DocLayoutV4`, `PP-DocLayoutV3`, `PP-DocLayoutV2` or `heron`.
    pub layout_model_name: String,
    pub layout_model: Option<PathBuf>,
    pub pdfium_path: Option<String>,
    pub catalog: PathBuf,
    pub workflows_dir: PathBuf,
    /// Page results are cached by content, schema and settings.
    pub cache_pages: u64,
    /// Confidence calibration from `docextract eval calibrate` (JSON).
    pub calibration: Option<PathBuf>,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            mode: Mode::Accurate,
            model_set: ModelSet::Open,
            review_threshold: 0.75,
            render_dpi: 200.0,
            crop_dpi: 300.0,
            max_pages: 200,
            max_bytes: 50 * 1024 * 1024,
            page_timeout_secs: 300,
            document_timeout_secs: 3600,
            cpu_workers: 0,
            llm_url: "http://127.0.0.1:8081".into(),
            llm_model: "qwen3.5-4b".into(),
            llm_slots: 2,
            page_parallelism: 2,
            llm_api_key: None,
            llm_thinking: false,
            llm_vision: true,
            vlm_url: None,
            vlm_model: "paddleocr-vl-1.6".into(),
            vlm_slots: 1,
            ocria_url: None,
            ocria_model: "ocria".into(),
            embed_url: None,
            embed_model: "qwen3-embedding-0.6b".into(),
            embed_dims: 1024,
            ocr_model_dir: None,
            classifier_model: None,
            ocr_threads: None,
            // Measured on this dataset's scans: 8% faster, same accuracy.
            ocr_batch: Some(16),
            ocr_det_max_side: None,
            ocr_width_bucketing: true,
            ocr_by_region: true,
            graphics: true,
            ruled_tables: true,
            deskew: true,
            unwarp_model: None,
            ocr_refine_below: 0.0,
            device: "cpu".into(),
            layout_model_name: "auto".into(),
            layout_model: None,
            pdfium_path: None,
            catalog: "catalog/types.yaml".into(),
            workflows_dir: "workflows".into(),
            cache_pages: 10_000,
            calibration: None,
        }
    }
}

impl EngineConfig {
    /// CUDA device id when `device` asks for a GPU.
    pub fn cuda_device(&self) -> Option<i32> {
        let d = self.device.trim().to_lowercase();
        if d == "cuda" || d == "gpu" {
            Some(0)
        } else {
            d.strip_prefix("cuda:").and_then(|n| n.parse().ok())
        }
    }

    /// Loads `path` (if it exists) then `DX_*` variables.
    pub fn load(path: Option<&std::path::Path>) -> Result<Self, String> {
        use figment::Figment;
        use figment::providers::{Env, Format, Serialized, Toml};
        let mut f = Figment::from(Serialized::defaults(EngineConfig::default()));
        if let Some(p) = path
            && p.exists()
        {
            f = f.merge(Toml::file(p));
        }
        f.merge(Env::prefixed("DX_").ignore(&["API_KEYS", "DATABASE_URL", "BIND", "LOG"]))
            .extract()
            .map_err(|e| e.to_string())
    }

    pub fn cpu_threads(&self) -> usize {
        if self.cpu_workers > 0 {
            self.cpu_workers
        } else {
            std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(4)
        }
    }
}
