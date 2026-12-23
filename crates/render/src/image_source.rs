use crate::{PageRender, PageSource};
use dx_contracts::{PageImage, RenderedPage, StageError, StageResult};
use std::io::Cursor;

/// An image (photo, scan or screenshot) as a document. It is one page, unless
/// it is much taller than any sheet: then it is pages stacked in one picture
/// (a long screenshot, photos joined together) and is cut back into pages.
pub struct ImageSource {
    img: image::DynamicImage,
    /// Top and height of each page, in pixels.
    pages: Vec<(u32, u32)>,
    /// Resolution the image is assumed to have, for converting to points.
    assumed_dpi: f32,
}

impl ImageSource {
    /// Decodes an image. Phone photos and scans carry no reliable DPI, so a
    /// resolution is assumed: 300 for large images, 150 for small ones.
    pub fn new(bytes: &[u8]) -> StageResult<Self> {
        let img = image::load_from_memory(bytes)
            .map_err(|e| StageError::InvalidInput(format!("cannot decode the image: {e}")))?;
        let long = img.width().max(img.height());
        if long < 300 {
            return Err(StageError::InvalidInput(format!(
                "the image is too small to read ({}x{} pixels)",
                img.width(),
                img.height()
            )));
        }
        let pages = page_cuts(&img);
        // Of one page, not of the whole stack.
        let long = pages
            .iter()
            .map(|p| p.1.max(img.width()))
            .max()
            .unwrap_or(long);
        let assumed_dpi = embedded_dpi(bytes).filter(|_| pages.len() == 1).unwrap_or(
            if long >= 2000 && pages.len() == 1 {
                300.0
            } else {
                150.0
            },
        );
        Ok(Self {
            img,
            pages,
            assumed_dpi,
        })
    }
}

/// Resolution stored in the file: JPEG JFIF density or PNG `pHYs`.
pub fn embedded_dpi(b: &[u8]) -> Option<f32> {
    let ok = |d: f32| (50.0..=1200.0).contains(&d).then_some(d);
    if b.len() > 18
        && b[0] == 0xFF
        && b[1] == 0xD8
        && b[2] == 0xFF
        && b[3] == 0xE0
        && &b[6..11] == b"JFIF\0"
    {
        let units = b[13];
        let x = u16::from_be_bytes([b[14], b[15]]) as f32;
        return match units {
            1 => ok(x),
            2 => ok(x * 2.54),
            _ => None,
        };
    }
    if b.starts_with(&[0x89, b'P', b'N', b'G']) {
        let mut i = 8;
        while i + 12 <= b.len() {
            let len = u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) as usize;
            let kind = &b[i + 4..i + 8];
            if kind == b"pHYs" && len == 9 && i + 17 <= b.len() {
                let ppm = u32::from_be_bytes([b[i + 8], b[i + 9], b[i + 10], b[i + 11]]) as f32;
                return if b[i + 16] == 1 {
                    ok(ppm * 0.0254)
                } else {
                    None
                };
            }
            if kind == b"IDAT" {
                break;
            }
            i += 12 + len;
        }
    }
    None
}

impl PageSource for ImageSource {
    fn page_count(&self) -> u32 {
        self.pages.len() as u32
    }

    fn render(&self, number: u32, dpi: f32) -> StageResult<PageRender> {
        let Some(&(top, height)) = (number as usize)
            .checked_sub(1)
            .and_then(|i| self.pages.get(i))
        else {
            return Err(StageError::InvalidInput(format!(
                "the image has {} page(s), not page {number}",
                self.pages.len()
            )));
        };
        let cut;
        let page = if self.pages.len() == 1 {
            &self.img
        } else {
            cut = self.img.crop_imm(0, top, self.img.width(), height);
            &cut
        };
        let (w_pt, h_pt) = (
            page.width() as f32 * 72.0 / self.assumed_dpi,
            page.height() as f32 * 72.0 / self.assumed_dpi,
        );
        // Never upscale the original; downscale when a lower dpi is asked.
        let scale = (dpi / self.assumed_dpi).min(1.0);
        let img = if scale < 0.999 {
            page.resize(
                (page.width() as f32 * scale) as u32,
                (page.height() as f32 * scale) as u32,
                image::imageops::FilterType::Triangle,
            )
        } else {
            page.clone()
        };
        let effective_dpi = self.assumed_dpi * scale;
        let mut png = Vec::new();
        img.to_rgb8()
            .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .map_err(|e| StageError::Internal(e.to_string()))?;
        Ok(PageRender {
            page: RenderedPage {
                number,
                width: w_pt,
                height: h_pt,
                native_words: vec![],
                text_layer_ok: false,
                text_layer_reasons: vec![IMAGE_INPUT.into()],
                image: Some(PageImage {
                    width_px: img.width(),
                    height_px: img.height(),
                    dpi: effective_dpi,
                    key: String::new(),
                }),
            },
            png,
        })
    }
}

/// Images taller than this many widths are cut into pages.
const TALL: f32 = 2.2;
/// Longest page kept in one piece, in widths, and the shortest cut off.
const PAGE_MAX: f32 = 1.9;
const PAGE_MIN: f32 = 0.5;
/// Height of an A4 sheet in widths: where a cut goes when nothing is blank.
const SHEET: f32 = 1.414;

/// Where the pages of a tall image start, and their heights. Cuts go through
/// the tallest blank band in reach, so no line of text is cut.
fn page_cuts(img: &image::DynamicImage) -> Vec<(u32, u32)> {
    let (w, h) = (img.width(), img.height());
    if (h as f32) < TALL * w as f32 || w < 200 {
        return vec![(0, h)];
    }
    let grey = img.to_luma8();
    let step = (w / 200).max(1) as usize;
    // A row is blank when it has one shade from edge to edge.
    let spread: Vec<u8> = grey
        .rows()
        .map(|r| {
            let (mut lo, mut hi) = (255u8, 0u8);
            for p in r.step_by(step) {
                lo = lo.min(p.0[0]);
                hi = hi.max(p.0[0]);
            }
            hi.saturating_sub(lo)
        })
        .collect();
    let mut pages = Vec::new();
    let mut top = 0u32;
    while (h - top) as f32 > PAGE_MAX * w as f32 {
        let from = top + (PAGE_MIN * w as f32) as u32;
        let to = (top + (PAGE_MAX * w as f32) as u32).min(h - (w / 8).min(h - from - 1));
        let sheet = top + (SHEET * w as f32) as u32;
        // (height of the band, its middle)
        let mut best: Option<(u32, u32)> = None;
        let mut run = 0u32;
        for y in from..=to {
            if y < to && spread[y as usize] <= 12 {
                run += 1;
                continue;
            }
            if run >= 4 && best.is_none_or(|b| run > b.0) {
                best = Some((run, y - run / 2));
            }
            run = 0;
        }
        let cut = best.map_or_else(
            || {
                let near = w / 8;
                (sheet.saturating_sub(near).max(from)..(sheet + near).min(to))
                    .min_by_key(|y| spread[*y as usize])
                    .unwrap_or(sheet.min(to))
            },
            |b| b.1,
        );
        pages.push((top, cut - top));
        top = cut;
    }
    pages.push((top, h - top));
    pages
}

/// The text-layer reason an image input (a photo or picture, not a TIFF scan)
/// carries; the engine flattens such pages when an unwarp model is set.
pub const IMAGE_INPUT: &str = "image input has no text layer";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stacked_photos_become_pages() {
        // Three dark sheets of 400x560 with white gaps of 40 between them.
        let mut img = image::RgbImage::from_pixel(400, 1760, image::Rgb([255, 255, 255]));
        for (x, y, p) in img.enumerate_pixels_mut() {
            if y % 600 < 560 {
                *p = image::Rgb([(x % 200) as u8, 30, 30]);
            }
        }
        let img = image::DynamicImage::ImageRgb8(img);
        let cuts = page_cuts(&img);
        assert_eq!(cuts.len(), 3, "{cuts:?}");
        assert!((560..=600).contains(&cuts[1].0), "{cuts:?}");
        assert!((1160..=1200).contains(&cuts[2].0), "{cuts:?}");
        assert_eq!(cuts.iter().map(|c| c.1).sum::<u32>(), 1760);
    }

    #[test]
    fn an_ordinary_sheet_is_one_page() {
        let img = image::DynamicImage::new_rgb8(1000, 1414);
        assert_eq!(page_cuts(&img), vec![(0, 1414)]);
    }

    #[test]
    fn reads_jfif_density() {
        let mut j = vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 16];
        j.extend_from_slice(b"JFIF\0");
        j.extend_from_slice(&[1, 1, 1, 0, 200, 0, 200, 0, 0, 0, 0]);
        assert_eq!(super::embedded_dpi(&j), Some(200.0));
        assert_eq!(super::embedded_dpi(b"nothing at all here"), None);
    }
}
