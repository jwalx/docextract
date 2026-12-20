use crate::{OcrEngine, line_to_words};
use dx_contracts::{BBox, OcrResult, StageError, StageResult};
use oar_ocr::oarocr::{OAROCR, OAROCRBuilder};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Model files for PP-OCR (open, Apache-2.0).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OarOcrConfig {
    pub detection_model: PathBuf,
    pub recognition_model: PathBuf,
    pub dictionary: PathBuf,
    /// Threads per inference (ONNX Runtime intra-op). `None`: all cores.
    #[serde(default)]
    pub threads: Option<usize>,
    /// Text lines recognised per batch. `None`: the library's CPU default.
    #[serde(default)]
    pub region_batch: Option<usize>,
    /// Longest side of the image given to detection, in pixels. `None`: as
    /// rendered.
    #[serde(default)]
    pub detection_max_side: Option<u32>,
    /// Group line crops by width so shapes are reused (faster; may change a
    /// few low-confidence characters).
    #[serde(default)]
    pub width_bucketing: bool,
    /// CUDA device; `None` runs on the CPU.
    #[serde(default)]
    pub cuda_device: Option<i32>,
}

impl OarOcrConfig {
    /// `det.onnx`, `rec.onnx` and `dict.txt` in one directory
    /// (what `scripts/pull_models.sh` writes).
    pub fn from_dir(dir: impl Into<PathBuf>) -> Self {
        let d = dir.into();
        Self {
            detection_model: d.join("det.onnx"),
            recognition_model: d.join("rec.onnx"),
            dictionary: d.join("dict.txt"),
            threads: None,
            region_batch: None,
            detection_max_side: None,
            width_bucketing: false,
            cuda_device: None,
        }
    }
}

/// PP-OCR through `oar-ocr`.
pub struct OarOcr {
    ocr: OAROCR,
}

impl OarOcr {
    pub fn new(cfg: &OarOcrConfig) -> StageResult<Self> {
        for p in [
            &cfg.detection_model,
            &cfg.recognition_model,
            &cfg.dictionary,
        ] {
            if !p.exists() {
                return Err(StageError::ModelUnavailable(format!(
                    "OCR model file missing: {}",
                    p.display()
                )));
            }
        }
        let mut b = OAROCRBuilder::new(
            cfg.detection_model.clone(),
            cfg.recognition_model.clone(),
            cfg.dictionary.clone(),
        )
        .return_word_box(true)
        .with_recognition_width_bucketing(cfg.width_bucketing);
        if cfg.threads.is_some() || cfg.cuda_device.is_some() {
            let mut c = oar_ocr::core::config::OrtSessionConfig::new();
            if let Some(t) = cfg.threads {
                c = c.with_intra_threads(t.max(1)).with_inter_threads(1);
            }
            if let Some(id) = cfg.cuda_device {
                use oar_ocr::core::config::OrtExecutionProvider as Ep;
                c = c.with_execution_providers(vec![
                    Ep::CUDA {
                        device_id: Some(id),
                        gpu_mem_limit: None,
                        arena_extend_strategy: Some("SameAsRequested".into()),
                        cudnn_conv_algo_search: Some("Heuristic".into()),
                        cudnn_conv_use_max_workspace: Some(false),
                    },
                    Ep::CPU,
                ]);
                // Batch more lines per call on a GPU.
                if cfg.region_batch.is_none() {
                    b = b.region_batch_size(64);
                }
            }
            b = b.ort_session(c);
        }
        if let Some(n) = cfg.region_batch {
            b = b.region_batch_size(n.max(1));
        }
        if let Some(side) = cfg.detection_max_side {
            b = b.text_detection_config(oar_ocr::predictors::TextDetectionConfig {
                limit_side_len: Some(side),
                limit_type: Some(oar_ocr::processors::LimitType::Max),
                max_side_len: Some(side),
                ..Default::default()
            });
        }
        let ocr = b
            .build()
            .map_err(|e| StageError::ModelUnavailable(format!("OCR models: {e}")))?;
        Ok(Self { ocr })
    }
}

impl OcrEngine for OarOcr {
    fn name(&self) -> &str {
        "pp-ocr"
    }

    fn recognize(&self, image: &[u8], px_to_pt: f32) -> StageResult<OcrResult> {
        let img = image::load_from_memory(image)
            .map_err(|e| StageError::InvalidInput(format!("image: {e}")))?
            .to_rgb8();
        let mut results = self
            .ocr
            .predict(&[img])
            .map_err(|e| StageError::Internal(format!("OCR: {e}")))?;
        let page = results
            .pop()
            .ok_or_else(|| StageError::Internal("OCR returned no page".into()))?;
        let to_pt = |b: &oar_ocr::processors::BoundingBox| {
            BBox::new(
                b.x_min() * px_to_pt,
                b.y_min() * px_to_pt,
                b.x_max() * px_to_pt,
                b.y_max() * px_to_pt,
            )
        };
        let mut words = Vec::new();
        let mut lines = Vec::new();
        for r in &page.text_regions {
            let (Some(text), Some(conf)) = (&r.text, r.confidence) else {
                continue;
            };
            let line = to_pt(&r.bounding_box);
            let wb: Option<Vec<BBox>> =
                r.word_boxes.as_ref().map(|v| v.iter().map(to_pt).collect());
            let w = line_to_words(text, line, conf, wb.as_deref());
            lines.push(dx_contracts::OcrLine {
                bbox: line,
                confidence: conf,
                first_word: words.len(),
                word_count: w.len(),
            });
            words.extend(w);
        }
        Ok(OcrResult {
            words,
            lines,
            engine: "pp-ocr".into(),
        })
    }
}
