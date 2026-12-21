//! Flattens photographed pages (curled paper, perspective) with UVDoc, so
//! lines and table rows run straight before layout and OCR.

use dx_contracts::{StageError, StageResult};
use oar_ocr::predictors::DocumentRectificationPredictor;
use std::io::Cursor;
use std::path::Path;

fn err(e: impl std::fmt::Display) -> StageError {
    StageError::Internal(format!("unwarp: {e}"))
}

/// UVDoc document rectification.
pub struct Unwarper {
    predictor: DocumentRectificationPredictor,
}

impl Unwarper {
    pub fn new(
        model: &Path,
        cuda_device: Option<i32>,
        threads: Option<usize>,
    ) -> StageResult<Self> {
        if !model.exists() {
            return Err(StageError::ModelUnavailable(format!(
                "unwarp model missing: {}",
                model.display()
            )));
        }
        let mut b = DocumentRectificationPredictor::builder();
        if cuda_device.is_some() || threads.is_some() {
            let mut c = oar_ocr::core::config::OrtSessionConfig::new();
            if let Some(t) = threads {
                c = c.with_intra_threads(t.max(1)).with_inter_threads(1);
            }
            if let Some(id) = cuda_device {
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
            }
            b = b.with_ort_config(c);
        }
        let predictor = b.build(model.to_path_buf()).map_err(err)?;
        Ok(Self { predictor })
    }

    /// The flattened page, at the size of the input so page coordinates keep
    /// their scale.
    pub fn unwarp_png(&self, png: &[u8]) -> StageResult<Vec<u8>> {
        let img = image::load_from_memory(png).map_err(err)?.to_rgb8();
        let (w, h) = img.dimensions();
        let mut out = self
            .predictor
            .predict(&[img])
            .map_err(err)?
            .images
            .pop()
            .ok_or_else(|| err("no image returned"))?;
        if out.dimensions() != (w, h) {
            out = image::imageops::resize(&out, w, h, image::imageops::FilterType::Triangle);
        }
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgb8(out)
            .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
            .map_err(err)?;
        Ok(bytes)
    }
}
