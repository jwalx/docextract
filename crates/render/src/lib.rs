//! Render: one page at a time, its native text layer (when it can be trusted)
//! and its image.
//!
//! [`PageSource`] is implemented for images (always available) and, with the
//! `pdfium` feature, for PDFs through PDFium. The text layer is accepted only
//! when it passes [`check_text_layer`]: enough characters, almost no
//! replacement or private-use characters, and words covering the page.
//! Otherwise the page goes to OCR.

mod image_source;
#[cfg(feature = "pdfium")]
mod pdf;
mod tiff_source;

pub use image_source::ImageSource;
#[cfg(feature = "pdfium")]
pub use pdf::{PdfSource, PdfiumLib};
pub use tiff_source::TiffSource;

use dx_contracts::{BBox, RenderedPage, StageResult, Word};

/// A rendered page plus its image bytes (PNG).
#[derive(Debug, Clone)]
pub struct PageRender {
    pub page: RenderedPage,
    /// PNG bytes at `page.image.dpi`.
    pub png: Vec<u8>,
}

/// Anything that can produce pages one at a time.
pub trait PageSource: Send + Sync {
    fn page_count(&self) -> u32;
    /// Renders page `number` (1-based) at `dpi`.
    fn render(&self, number: u32, dpi: f32) -> StageResult<PageRender>;
}

/// Thresholds for trusting a PDF text layer.
#[derive(Debug, Clone, Copy)]
pub struct TextLayerRules {
    pub min_chars: usize,
    pub max_bad_ratio: f32,
    /// Words must spread over at least this share of the page height.
    pub min_vertical_spread: f32,
}

impl Default for TextLayerRules {
    fn default() -> Self {
        Self {
            min_chars: 20,
            max_bad_ratio: 0.05,
            min_vertical_spread: 0.05,
        }
    }
}

/// Decides whether a page's native text can be used instead of OCR.
/// Returns (ok, reasons when not ok).
pub fn check_text_layer(
    words: &[Word],
    page_height: f32,
    rules: &TextLayerRules,
) -> (bool, Vec<String>) {
    let mut reasons = Vec::new();
    let chars: Vec<char> = words
        .iter()
        .flat_map(|w| w.text.chars())
        .filter(|c| !c.is_whitespace())
        .collect();
    if chars.len() < rules.min_chars {
        reasons.push(format!("only {} characters in the text layer", chars.len()));
    }
    let bad = chars
        .iter()
        .filter(|c| **c == '\u{FFFD}' || ('\u{E000}'..='\u{F8FF}').contains(*c) || (c.is_control()))
        .count();
    if !chars.is_empty() && bad as f32 / chars.len() as f32 > rules.max_bad_ratio {
        reasons.push(format!(
            "{bad} unreadable characters (font without a Unicode map)"
        ));
    }
    if let Some(u) = BBox::union_all(words.iter().map(|w| &w.bbox)) {
        if page_height > 0.0
            && u.height() / page_height < rules.min_vertical_spread
            && words.len() > 3
        {
            reasons.push(
                "text is confined to a thin strip (likely a scan with a stamp or header only)"
                    .into(),
            );
        }
    }
    (reasons.is_empty(), reasons)
}

/// Groups PDF characters with boxes into words (whitespace or a gap ends a word).
pub fn chars_to_words(chars: &[(char, BBox)]) -> Vec<Word> {
    let mut words = Vec::new();
    let mut text = String::new();
    let mut bbox: Option<BBox> = None;
    let flush = |text: &mut String, bbox: &mut Option<BBox>, words: &mut Vec<Word>| {
        if let Some(b) = bbox.take() {
            if !text.trim().is_empty() {
                words.push(Word::new(text.trim().to_string(), b));
            }
        }
        text.clear();
    };
    for (c, b) in chars {
        if c.is_whitespace() {
            flush(&mut text, &mut bbox, &mut words);
            continue;
        }
        if let Some(cur) = bbox {
            let h = cur.height().max(b.height()).max(1.0);
            let gap = b.x0 - cur.x1;
            let same_line = cur.v_overlap(b) > 0.5;
            if !same_line || gap > h * 0.35 || gap < -h {
                flush(&mut text, &mut bbox, &mut words);
            }
        }
        text.push(*c);
        bbox = Some(match bbox {
            Some(cur) => cur.union(b),
            None => *b,
        });
    }
    flush(&mut text, &mut bbox, &mut words);
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_from_chars() {
        let mut chars = Vec::new();
        let mut x = 10.0;
        for c in "Total  120.00".chars() {
            chars.push((c, BBox::new(x, 100.0, x + 5.0, 110.0)));
            x += 5.0;
        }
        // A far-away character on the same line starts a new word.
        chars.push(('X', BBox::new(400.0, 100.0, 405.0, 110.0)));
        let w = chars_to_words(&chars);
        let t: Vec<&str> = w.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(t, vec!["Total", "120.00", "X"]);
    }

    #[test]
    fn text_layer_rules() {
        let w = |t: &str, y: f32| Word::new(t, BBox::new(10.0, y, 100.0, y + 10.0));
        let good: Vec<Word> = (0..10)
            .map(|i| w("Invoice", 50.0 + i as f32 * 60.0))
            .collect();
        assert!(check_text_layer(&good, 800.0, &TextLayerRules::default()).0);
        let empty = vec![w("x", 10.0)];
        assert!(!check_text_layer(&empty, 800.0, &TextLayerRules::default()).0);
        let garbled: Vec<Word> = (0..10)
            .map(|i| w("\u{E001}\u{E002}ab", 50.0 + i as f32 * 60.0))
            .collect();
        let (ok, why) = check_text_layer(&garbled, 800.0, &TextLayerRules::default());
        assert!(!ok && why[0].contains("unreadable"));
    }
}
