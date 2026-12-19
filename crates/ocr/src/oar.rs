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
        let ocr = OAROCRBuilder::new(
            cfg.detection_model.clone(),
            cfg.recognition_model.clone(),
            cfg.dictionary.clone(),
        )
        .return_word_box(true)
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
        for r in &page.text_regions {
            let (Some(text), Some(conf)) = (&r.text, r.confidence) else {
                continue;
            };
            let line = to_pt(&r.bounding_box);
            let wb: Option<Vec<BBox>> =
                r.word_boxes.as_ref().map(|v| v.iter().map(to_pt).collect());
            words.extend(line_to_words(text, line, conf, wb.as_deref()));
        }
        Ok(OcrResult {
            words,
            engine: "pp-ocr".into(),
        })
    }
}
