//! Helpers for tests and demos: blank page images, scripted models and a
//! complete engine with fake OCR, so pipelines run without model files.

use dx_contracts::{BBox, Word};
use dx_llm::ScriptedModel;
use std::io::Cursor;

pub use dx_llm::ScriptedModel as FakeModel;
pub use dx_ocr::FixedOcr;

/// A white A4 page at 150 dpi, as PNG.
pub fn blank_png() -> Vec<u8> {
    let img = image::GrayImage::from_pixel(1240, 1754, image::Luma([255]));
    let mut out = Vec::new();
    image::DynamicImage::ImageLuma8(img)
        .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
        .expect("png");
    out
}

/// Words laid out as lines: each `(text, y)` becomes one OCR line at x = 50.
pub fn lines(spec: &[(&str, f32)]) -> Vec<Word> {
    let mut out = Vec::new();
    for (text, y) in spec {
        let mut x = 50.0;
        for part in text.split_whitespace() {
            let w = 6.0 * part.chars().count() as f32;
            out.push(Word::ocr(part, BBox::new(x, *y, x + w, y + 10.0), 0.98));
            x += w + 5.0;
        }
    }
    out
}

/// A model that always answers with `reply`.
pub fn constant_model(reply: &str) -> ScriptedModel {
    let r = reply.to_string();
    ScriptedModel::new("fake").with_responder(move |_| Some(r.clone()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn helpers() {
        assert!(super::blank_png().len() > 100);
        assert_eq!(super::lines(&[("a b", 10.0)]).len(), 2);
    }
}
