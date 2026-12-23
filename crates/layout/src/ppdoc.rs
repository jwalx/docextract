//! PP-DocLayoutV4 (PaddlePaddle, Apache-2.0) through `oar-ocr`.
//!
//! An RT-DETR model with 25 region classes (titles, text, tables, headers,
//! footers, seals, formulas, figures...), reading order predicted by the
//! model itself, and page skew handled by its deformation head. It also
//! loads PP-DocLayoutV2 and V3 exports. Runs on CPU or, with an
//! `onnxruntime-gpu` library, on an NVIDIA GPU.

use crate::{LayoutEngine, ppdoc_kind};
use dx_contracts::{BBox, LayoutResult, Region, StageError, StageResult};
use oar_ocr::core::config::{OrtExecutionProvider, OrtSessionConfig};
use oar_ocr::predictors::{LayoutDetectionConfig, LayoutDetectionPredictor};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PpDocLayoutConfig {
    /// ONNX file (`pp-doclayoutv4.onnx` from `scripts/pull_models.sh`).
    pub model: PathBuf,
    /// `PP-DocLayoutV4` (default), `PP-DocLayoutV3` or `PP-DocLayoutV2`.
    #[serde(default = "default_name")]
    pub model_name: String,
    /// Regions below this score are dropped.
    #[serde(default = "default_threshold")]
    pub threshold: f32,
    /// CUDA device to run on; `None` runs on the CPU.
    #[serde(default)]
    pub cuda_device: Option<i32>,
    /// CPU threads per inference; `None` = all cores.
    #[serde(default)]
    pub threads: Option<usize>,
}

fn default_name() -> String {
    "PP-DocLayoutV4".into()
}
fn default_threshold() -> f32 {
    0.3
}

pub struct PpDocLayout {
    predictor: LayoutDetectionPredictor,
    name: String,
}

/// ONNX Runtime settings shared by the layout and OCR engines.
pub fn ort_config(cuda_device: Option<i32>, threads: Option<usize>) -> OrtSessionConfig {
    let mut c = OrtSessionConfig::new();
    if let Some(t) = threads {
        c = c.with_intra_threads(t.max(1)).with_inter_threads(1);
    }
    if let Some(id) = cuda_device {
        c = c.with_execution_providers(vec![
            OrtExecutionProvider::CUDA {
                device_id: Some(id),
                gpu_mem_limit: None,
                arena_extend_strategy: Some("SameAsRequested".into()),
                cudnn_conv_algo_search: Some("Heuristic".into()),
                cudnn_conv_use_max_workspace: Some(false),
            },
            OrtExecutionProvider::CPU,
        ]);
    }
    c
}

impl PpDocLayout {
    pub fn new(cfg: &PpDocLayoutConfig) -> StageResult<Self> {
        if !cfg.model.exists() {
            return Err(StageError::ModelUnavailable(format!(
                "layout model missing: {}",
                cfg.model.display()
            )));
        }
        let predictor = LayoutDetectionPredictor::builder()
            .model_name(cfg.model_name.clone())
            .with_config(
                match cfg
                    .model_name
                    .to_lowercase()
                    .replace(['-', '_'], "")
                    .as_str()
                {
                    "ppdoclayoutv2" => LayoutDetectionConfig::with_pp_doclayoutv2_defaults(),
                    "ppdoclayoutv3" => LayoutDetectionConfig::with_pp_doclayoutv3_defaults(),
                    _ => LayoutDetectionConfig::with_pp_doclayoutv4_defaults(),
                }
                .with_score_threshold(cfg.threshold),
            )
            .with_ort_config(ort_config(cfg.cuda_device, cfg.threads))
            .build(cfg.model.clone())
            .map_err(|e| StageError::ModelUnavailable(format!("layout model: {e}")))?;
        Ok(Self {
            predictor,
            name: cfg.model_name.to_lowercase(),
        })
    }
}

impl LayoutEngine for PpDocLayout {
    fn name(&self) -> &str {
        &self.name
    }

    fn detect(&self, image: &[u8], px_to_pt: f32) -> StageResult<LayoutResult> {
        let img = image::load_from_memory(image)
            .map_err(|e| StageError::InvalidInput(format!("image: {e}")))?
            .to_rgb8();
        let r = self
            .predictor
            .predict(&[img])
            .map_err(|e| StageError::Internal(format!("layout: {e}")))?;
        let ordered = r.is_reading_order_sorted;
        let regions = r
            .elements
            .into_iter()
            .next()
            .unwrap_or_default()
            .into_iter()
            .enumerate()
            .map(|(i, e)| Region {
                kind: ppdoc_kind(&e.element_type),
                bbox: BBox::new(
                    e.bbox.x_min() * px_to_pt,
                    e.bbox.y_min() * px_to_pt,
                    e.bbox.x_max() * px_to_pt,
                    e.bbox.y_max() * px_to_pt,
                ),
                score: e.score,
                order: ordered.then_some(i as u32),
                label: Some(e.element_type.clone()),
            })
            .collect();
        Ok(LayoutResult {
            regions,
            engine: self.name.clone(),
        })
    }
}
