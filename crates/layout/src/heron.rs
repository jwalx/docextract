use crate::{HERON_LABELS, LayoutEngine, kind_for_label, nms};
use dx_contracts::{BBox, LayoutResult, Region, StageError, StageResult};
use ort::session::Session;
use ort::value::Tensor;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Mutex;

/// Settings for the Heron layout model (ONNX export of
/// `ds4sd/docling-layout-heron`, see `tools/export/export_heron.py`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HeronConfig {
    pub model: PathBuf,
    /// Square input size the model was exported with.
    #[serde(default = "default_size")]
    pub input_size: u32,
    #[serde(default = "default_threshold")]
    pub threshold: f32,
    #[serde(default = "default_threads")]
    pub threads: usize,
}

fn default_size() -> u32 {
    640
}
fn default_threshold() -> f32 {
    0.4
}
fn default_threads() -> usize {
    2
}

/// RT-DETRv2 layout detection on ONNX Runtime.
///
/// Accepts both export styles: raw outputs (`logits` [1, Q, C] and
/// `pred_boxes` [1, Q, 4] as normalised cx, cy, w, h) and post-processed
/// outputs (`labels`, `boxes` in input pixels, `scores`), with an optional
/// `orig_target_sizes` input.
pub struct HeronOnnx {
    session: Mutex<Session>,
    cfg: HeronConfig,
}

fn ort_err(e: impl std::fmt::Display) -> StageError {
    StageError::Internal(format!("layout model: {e}"))
}

impl HeronOnnx {
    pub fn new(cfg: HeronConfig) -> StageResult<Self> {
        if !cfg.model.exists() {
            return Err(StageError::ModelUnavailable(format!(
                "layout model missing: {}",
                cfg.model.display()
            )));
        }
        // ONNX Runtime allows one environment per process; when the OCR
        // engine (oar-ocr) is built in, share the one it owns.
        #[cfg(feature = "oar")]
        let env = oar_ocr::core::inference::initialize_ort_environment().map_err(ort_err)?;
        #[cfg(not(feature = "oar"))]
        let env = ort::init()
            .with_name("docextract-layout")
            .build()
            .map_err(ort_err)?;
        let session = Session::builder(&env)
            .map_err(ort_err)?
            .with_intra_threads(cfg.threads)
            .map_err(|e| ort_err(e.to_string()))?
            .commit_from_file(&cfg.model)
            .map_err(ort_err)?;
        Ok(Self {
            session: Mutex::new(session),
            cfg,
        })
    }
}

impl LayoutEngine for HeronOnnx {
    fn name(&self) -> &str {
        "heron"
    }

    fn detect(&self, image: &[u8], px_to_pt: f32) -> StageResult<LayoutResult> {
        let img = image::load_from_memory(image)
            .map_err(|e| StageError::InvalidInput(format!("image: {e}")))?
            .to_rgb8();
        let (w, h) = (img.width() as f32, img.height() as f32);
        let s = self.cfg.input_size;
        let resized = image::imageops::resize(&img, s, s, image::imageops::FilterType::Triangle);
        let n = (s * s) as usize;
        let mut data = vec![0f32; 3 * n];
        for (i, p) in resized.pixels().enumerate() {
            for c in 0..3 {
                data[c * n + i] = p.0[c] as f32 / 255.0;
            }
        }
        let images =
            Tensor::from_array(([1usize, 3, s as usize, s as usize], data)).map_err(ort_err)?;
        let mut session = self
            .session
            .lock()
            .map_err(|_| StageError::Internal("layout session lock poisoned".into()))?;
        let input_names: Vec<String> = session
            .inputs()
            .iter()
            .map(|o| o.name().to_string())
            .collect();
        // Docling's own ONNX export takes raw uint8 pixels named `images`
        // (scaling happens inside the graph); `tools/export` takes floats.
        let raw_u8 = input_names.first().is_some_and(|n| n == "images");
        let images = if raw_u8 {
            let mut px = vec![0u8; 3 * n];
            for (i, p) in resized.pixels().enumerate() {
                for c in 0..3 {
                    px[c * n + i] = p.0[c];
                }
            }
            Tensor::from_array(([1usize, 3, s as usize, s as usize], px))
                .map_err(ort_err)?
                .into_dyn()
        } else {
            images.into_dyn()
        };
        let outputs = if input_names.len() >= 2 {
            let sizes =
                Tensor::from_array(([1usize, 2], vec![s as i64, s as i64])).map_err(ort_err)?;
            session.run(ort::inputs![input_names[0].as_str() => images, input_names[1].as_str() => sizes]).map_err(ort_err)?
        } else {
            session
                .run(ort::inputs![input_names[0].as_str() => images])
                .map_err(ort_err)?
        };
        // Scale from model input pixels to page points.
        let (sx, sy) = (w / s as f32 * px_to_pt, h / s as f32 * px_to_pt);
        let mut dets = Vec::new();
        if let (Some(logits), Some(boxes)) = (outputs.get("logits"), outputs.get("pred_boxes")) {
            let (lshape, l) = logits.try_extract_tensor::<f32>().map_err(ort_err)?;
            let (_, b) = boxes.try_extract_tensor::<f32>().map_err(ort_err)?;
            let (q, c) = (lshape[1] as usize, lshape[2] as usize);
            for i in 0..q {
                let row = &l[i * c..(i + 1) * c];
                let (cls, logit) = row
                    .iter()
                    .enumerate()
                    .max_by(|a, b| a.1.total_cmp(b.1))
                    .map(|(k, v)| (k, *v))
                    .unwrap_or((0, f32::MIN));
                let score = 1.0 / (1.0 + (-logit).exp());
                if score < self.cfg.threshold {
                    continue;
                }
                let (cx, cy, bw, bh) = (b[i * 4], b[i * 4 + 1], b[i * 4 + 2], b[i * 4 + 3]);
                let px = s as f32;
                let bb = BBox::new(
                    (cx - bw / 2.0) * px * sx,
                    (cy - bh / 2.0) * px * sy,
                    (cx + bw / 2.0) * px * sx,
                    (cy + bh / 2.0) * px * sy,
                );
                dets.push((bb, score, cls));
            }
        } else if let (Some(labels), Some(boxes), Some(scores)) = (
            outputs.get("labels"),
            outputs.get("boxes"),
            outputs.get("scores"),
        ) {
            let (_, lab) = labels.try_extract_tensor::<i64>().map_err(ort_err)?;
            let (_, b) = boxes.try_extract_tensor::<f32>().map_err(ort_err)?;
            let (_, sc) = scores.try_extract_tensor::<f32>().map_err(ort_err)?;
            for i in 0..sc.len() {
                if sc[i] < self.cfg.threshold {
                    continue;
                }
                let bb = BBox::new(
                    b[i * 4] * sx,
                    b[i * 4 + 1] * sy,
                    b[i * 4 + 2] * sx,
                    b[i * 4 + 3] * sy,
                );
                dets.push((bb, sc[i], lab[i].max(0) as usize));
            }
        } else {
            return Err(StageError::Unsupported("layout model outputs not recognised (expected logits/pred_boxes or labels/boxes/scores)".into()));
        }
        let regions = nms(dets, 0.6)
            .into_iter()
            .map(|(bbox, score, cls)| Region {
                kind: kind_for_label(HERON_LABELS.get(cls).copied().unwrap_or("Text")),
                bbox,
                score,
                order: None,
                label: HERON_LABELS.get(cls).map(|l| l.to_lowercase()),
            })
            .collect();
        Ok(LayoutResult {
            regions,
            engine: "heron".into(),
        })
    }
}
