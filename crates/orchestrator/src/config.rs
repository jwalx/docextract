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
