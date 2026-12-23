//! Which way up is the page? PP-LCNet document orientation classifier.

use dx_contracts::{StageError, StageResult};
use oar_ocr::predictors::DocumentOrientationPredictor;
use std::path::Path;

fn err(e: impl std::fmt::Display) -> StageError {
    StageError::Internal(format!("page orientation: {e}"))
}

/// PP-LCNet_x1_0_doc_ori (PaddlePaddle, Apache-2.0). Always on the CPU: it
/// takes milliseconds there and leaves the GPU's memory alone.
pub struct Orienter {
    predictor: DocumentOrientationPredictor,
}

impl Orienter {
    pub fn new(model: &Path) -> StageResult<Self> {
        if !model.exists() {
            return Err(StageError::ModelUnavailable(format!(
                "orientation model missing: {}",
                model.display()
            )));
        }
        let predictor = DocumentOrientationPredictor::builder()
            .score_threshold(0.0)
            .topk(1)
            .build(model.to_path_buf())
            .map_err(err)?;
        Ok(Self { predictor })
    }

    /// Counter-clockwise quarter turns that bring the page upright, and how
    /// sure the model is.
    pub fn quarter_turns(&self, png: &[u8]) -> StageResult<(u8, f32)> {
        let img = image::load_from_memory(png).map_err(err)?.to_rgb8();
        let r = self.predictor.predict(&[img]).map_err(err)?;
        let top = r
            .orientations
            .into_iter()
            .next()
            .and_then(|v| v.into_iter().next())
            .ok_or_else(|| err("no prediction"))?;
        let turns = match top.label.as_str() {
            "90" => 1,
            "180" => 2,
            "270" => 3,
            _ => 0,
        };
        Ok((turns, top.score))
    }
}
