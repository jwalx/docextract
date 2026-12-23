//! OCR: words with boxes and confidences from a page image.
//!
//! [`OcrEngine`] is implemented by [`OarOcr`] (feature `oar`: PP-OCR
//! detection and recognition ONNX models run in-process by `oar-ocr` on ONNX
//! Runtime) and by [`FixedOcr`] for tests. Engines are synchronous and
//! CPU-bound; the orchestrator runs them on its blocking pool.

#[cfg(feature = "oar")]
mod oar;
#[cfg(feature = "oar")]
pub use oar::{OarOcr, OarOcrConfig};
#[cfg(feature = "oar")]
mod orient;
#[cfg(feature = "oar")]
pub use orient::Orienter;
#[cfg(feature = "oar")]
mod unwarp;
#[cfg(feature = "oar")]
pub use unwarp::Unwarper;

use dx_contracts::{BBox, OcrResult, StageError, StageResult, Word};

pub trait OcrEngine: Send + Sync {
    fn name(&self) -> &str;
    /// Recognises a page image (PNG/JPEG bytes). `px_to_pt` converts image
    /// pixels to page points so words line up with native text and layout.
    fn recognize(&self, image: &[u8], px_to_pt: f32) -> StageResult<OcrResult>;
}

/// Splits a recognised text line into words. Uses the engine's word boxes
/// when they match the words one to one, otherwise spreads the line's box
/// over the words in proportion to their length.
pub fn line_to_words(text: &str, line: BBox, conf: f32, word_boxes: Option<&[BBox]>) -> Vec<Word> {
    let parts: Vec<&str> = text.split_whitespace().collect();
    if parts.is_empty() {
        return vec![];
    }
    if let Some(wb) = word_boxes
        && wb.len() == parts.len()
    {
        return parts
            .iter()
            .zip(wb)
            .map(|(t, b)| Word::ocr(*t, *b, conf))
            .collect();
    }
    let total: usize = parts.iter().map(|p| p.chars().count()).sum::<usize>() + parts.len() - 1;
    let unit = line.width() / total.max(1) as f32;
    let mut x = line.x0;
    parts
        .iter()
        .map(|p| {
            let w = p.chars().count() as f32 * unit;
            let b = BBox::new(x, line.y0, x + w, line.y1);
            x += w + unit;
            Word::ocr(*p, b, conf)
        })
        .collect()
}

/// Returns preset words, for tests and for replaying recorded OCR.
#[derive(Debug, Clone, Default)]
pub struct FixedOcr {
    pub words: Vec<Word>,
}

impl OcrEngine for FixedOcr {
    fn name(&self) -> &str {
        "fixed"
    }
    fn recognize(&self, _image: &[u8], _px_to_pt: f32) -> StageResult<OcrResult> {
        Ok(OcrResult {
            lines: vec![],
            words: self.words.clone(),
            engine: "fixed".into(),
        })
    }
}

/// Used when no OCR engine is configured: scanned pages fail clearly.
#[derive(Debug, Clone, Default)]
pub struct NoOcr;

impl OcrEngine for NoOcr {
    fn name(&self) -> &str {
        "none"
    }
    fn recognize(&self, _image: &[u8], _px_to_pt: f32) -> StageResult<OcrResult> {
        Err(StageError::ModelUnavailable("this page needs OCR but no OCR engine is configured (build with --features oar and set DX_OCR_MODEL_DIR)".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_lines_into_words() {
        let w = line_to_words("Total 120.00", BBox::new(0.0, 0.0, 120.0, 10.0), 0.9, None);
        assert_eq!(w.len(), 2);
        assert!(w[0].bbox.x1 < w[1].bbox.x0);
        assert!((w[1].bbox.x1 - 120.0).abs() < 1e-3);
        let boxes = [
            BBox::new(0.0, 0.0, 10.0, 10.0),
            BBox::new(50.0, 0.0, 90.0, 10.0),
        ];
        let w2 = line_to_words("a b", BBox::new(0.0, 0.0, 90.0, 10.0), 0.8, Some(&boxes));
        assert_eq!(w2[1].bbox, boxes[1]);
    }
}
