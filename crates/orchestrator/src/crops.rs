//! Region and line crops for OCR: read each part of a scanned page from a
//! sharper render, at the size the recogniser reads best.

use dx_contracts::{BBox, BlockKind, OcrResult, Region, StageError, StageResult, Word};
use dx_ocr::OcrEngine;
use std::io::Cursor;

/// Kinds whose text is worth reading from a crop.
pub fn has_text(kind: BlockKind) -> bool {
    !matches!(kind, BlockKind::Figure | BlockKind::Formula)
}

/// A decoded page image with its scale.
pub struct HiRes {
    img: image::RgbImage,
    /// Pixels per point.
    scale: f32,
}

impl HiRes {
    pub fn new(png: &[u8], dpi: f32) -> StageResult<Self> {
        let img = image::load_from_memory(png)
            .map_err(|e| StageError::Internal(format!("page image: {e}")))?
            .to_rgb8();
        Ok(Self {
            img,
            scale: dpi / 72.0,
        })
    }

    /// PNG of `bbox` (points) grown by the margins, and its top-left corner
    /// in points. `None` when the box is empty or off the page.
    pub fn crop(&self, bbox: &BBox, margin_x: f32, margin_y: f32) -> Option<(Vec<u8>, f32, f32)> {
        let (w, h) = (self.img.width() as f32, self.img.height() as f32);
        let x0 = ((bbox.x0 - margin_x) * self.scale).clamp(0.0, w);
        let y0 = ((bbox.y0 - margin_y) * self.scale).clamp(0.0, h);
        let x1 = ((bbox.x1 + margin_x) * self.scale).clamp(0.0, w);
        let y1 = ((bbox.y1 + margin_y) * self.scale).clamp(0.0, h);
        if x1 - x0 < 4.0 || y1 - y0 < 4.0 {
            return None;
        }
        let sub = image::imageops::crop_imm(
            &self.img,
            x0 as u32,
            y0 as u32,
            (x1 - x0) as u32,
            (y1 - y0) as u32,
        )
        .to_image();
        let mut out = Vec::new();
        image::DynamicImage::ImageRgb8(sub)
            .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
            .ok()?;
        Some((out, x0 / self.scale, y0 / self.scale))
    }

    /// OCR of one crop, with word boxes moved back to page points.
    pub fn read(
        &self,
        ocr: &dyn OcrEngine,
        bbox: &BBox,
        margin_x: f32,
        margin_y: f32,
    ) -> StageResult<Option<OcrResult>> {
        let Some((png, ox, oy)) = self.crop(bbox, margin_x, margin_y) else {
            return Ok(None);
        };
        let mut r = ocr.recognize(&png, 1.0 / self.scale)?;
        for w in &mut r.words {
            w.bbox = shift(&w.bbox, ox, oy);
        }
        for l in &mut r.lines {
            l.bbox = shift(&l.bbox, ox, oy);
        }
        Ok(Some(r))
    }
}

fn shift(b: &BBox, dx: f32, dy: f32) -> BBox {
    BBox::new(b.x0 + dx, b.y0 + dy, b.x1 + dx, b.y1 + dy)
}

fn center_in(w: &Word, b: &BBox) -> bool {
    let (x, y) = w.bbox.center();
    b.contains_point(x, y)
}

/// Reads every text region from its own crop. Each word belongs to the
/// first region (in reading order) that holds its centre, so overlapping
/// regions don't repeat text. A region's crop reading replaces the full-page
/// words in it only when it is at least as complete and as sure; otherwise
/// the full-page words stay, so a crop can only add accuracy, never lose text.
/// Full-page words outside every region are always kept.
pub fn read_regions(
    ocr: &dyn OcrEngine,
    hi: &HiRes,
    regions: &[Region],
    page_words: Vec<Word>,
) -> StageResult<Vec<Word>> {
    let mut ordered: Vec<&Region> = regions.iter().filter(|r| has_text(r.kind)).collect();
    ordered.sort_by_key(|r| r.order.unwrap_or(u32::MAX));
    let owner = |w: &Word| ordered.iter().position(|r| center_in(w, &r.bbox));
    let mut first_pass: Vec<Vec<Word>> = vec![Vec::new(); ordered.len()];
    let mut out: Vec<Word> = Vec::new();
    for w in page_words {
        match owner(&w) {
            Some(i) => first_pass[i].push(w),
            None => out.push(w),
        }
    }
    for (i, r) in ordered.iter().enumerate() {
        let old = std::mem::take(&mut first_pass[i]);
        let crop: Vec<Word> = match hi.read(ocr, &r.bbox, 4.0, 3.0)? {
            Some(res) => res
                .words
                .into_iter()
                .filter(|w| owner(w) == Some(i))
                .collect(),
            None => Vec::new(),
        };
        if crop_is_better(&old, &crop) {
            out.extend(crop);
        } else {
            out.extend(old);
        }
    }
    Ok(out)
}

/// Characters and mean confidence of a reading.
fn stats(words: &[Word]) -> (usize, f32) {
    let chars = words.iter().map(|w| w.text.chars().count()).sum();
    let conf = if words.is_empty() {
        0.0
    } else {
        words.iter().map(|w| w.confidence).sum::<f32>() / words.len() as f32
    };
    (chars, conf)
}

/// The crop wins when it read about as much text (at least 90% of the
/// characters) and is at least as sure.
pub fn crop_is_better(old: &[Word], crop: &[Word]) -> bool {
    let (oc, of) = stats(old);
    let (cc, cf) = stats(crop);
    if cc == 0 {
        return false;
    }
    if oc == 0 {
        return true;
    }
    cc as f32 >= 0.9 * oc as f32 && cf >= of
}

/// Reads lines the first pass was unsure of again, from a sharper crop, and
/// keeps the new reading when it is surer. Returns how many lines changed.
pub fn refine_lines(
    ocr: &dyn OcrEngine,
    hi: &HiRes,
    first: &mut OcrResult,
    below: f32,
) -> StageResult<usize> {
    let mut changed = 0;
    // Replacements: (first word, count, new words).
    let mut swaps: Vec<(usize, usize, Vec<Word>)> = Vec::new();
    for l in first
        .lines
        .iter()
        .filter(|l| l.confidence < below && l.word_count > 0)
    {
        let my = l.bbox.height() * 0.35;
        let Some(res) = hi.read(ocr, &l.bbox, 4.0, my)? else {
            continue;
        };
        let words: Vec<Word> = res
            .words
            .into_iter()
            .filter(|w| center_in(w, &l.bbox.expand(my, f32::MAX, f32::MAX)))
            .collect();
        if words.is_empty() {
            continue;
        }
        let conf = words.iter().map(|w| w.confidence).sum::<f32>() / words.len() as f32;
        if conf > l.confidence + 0.02 {
            swaps.push((l.first_word, l.word_count, words));
            changed += 1;
        }
    }
    // Apply from the end so earlier ranges stay valid.
    swaps.sort_by_key(|s| std::cmp::Reverse(s.0));
    for (start, n, words) in swaps {
        let end = (start + n).min(first.words.len());
        first.words.splice(start..end, words);
    }
    first.lines.clear();
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(t: &str, conf: f32) -> Word {
        let mut w = Word::new(t, BBox::new(0.0, 0.0, 10.0, 10.0));
        w.confidence = conf;
        w
    }

    #[test]
    fn a_crop_only_wins_when_as_complete_and_as_sure() {
        let old = vec![w("Invoice", 0.90), w("INV-7", 0.80)];
        assert!(crop_is_better(
            &old,
            &[w("Invoice", 0.95), w("INV-7", 0.92)]
        ));
        // Lost a word: keep the first reading.
        assert!(!crop_is_better(&old, &[w("Invoice", 0.99)]));
        // Less sure: keep the first reading.
        assert!(!crop_is_better(
            &old,
            &[w("Invoice", 0.70), w("INV-7", 0.70)]
        ));
        // Nothing read from the crop.
        assert!(!crop_is_better(&old, &[]));
        // The first pass missed the region entirely.
        assert!(crop_is_better(&[], &[w("Total", 0.5)]));
    }
}
