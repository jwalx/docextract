use crate::{PageRender, PageSource};
use dx_contracts::{PageImage, RenderedPage, StageError, StageResult};
use std::io::Cursor;

/// A single image (photo or scan) as a one-page document.
pub struct ImageSource {
    img: image::DynamicImage,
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
        let assumed_dpi = embedded_dpi(bytes).unwrap_or(if long >= 2000 { 300.0 } else { 150.0 });
        Ok(Self { img, assumed_dpi })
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
        1
    }

    fn render(&self, number: u32, dpi: f32) -> StageResult<PageRender> {
        if number != 1 {
            return Err(StageError::InvalidInput(format!(
                "an image has one page, not page {number}"
            )));
        }
        let (w_pt, h_pt) = (
            self.img.width() as f32 * 72.0 / self.assumed_dpi,
            self.img.height() as f32 * 72.0 / self.assumed_dpi,
        );
        // Never upscale the original; downscale when a lower dpi is asked.
        let scale = (dpi / self.assumed_dpi).min(1.0);
        let img = if scale < 0.999 {
            self.img.resize(
                (self.img.width() as f32 * scale) as u32,
                (self.img.height() as f32 * scale) as u32,
                image::imageops::FilterType::Triangle,
            )
        } else {
            self.img.clone()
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

/// The text-layer reason an image input (a photo or picture, not a TIFF scan)
/// carries; the engine flattens such pages when an unwarp model is set.
pub const IMAGE_INPUT: &str = "image input has no text layer";

#[cfg(test)]
mod tests {
    #[test]
    fn reads_jfif_density() {
        let mut j = vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 16];
        j.extend_from_slice(b"JFIF\0");
        j.extend_from_slice(&[1, 1, 1, 0, 200, 0, 200, 0, 0, 0, 0]);
        assert_eq!(super::embedded_dpi(&j), Some(200.0));
        assert_eq!(super::embedded_dpi(b"nothing at all here"), None);
    }
}
