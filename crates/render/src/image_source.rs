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
        let assumed_dpi = if long >= 2000 { 300.0 } else { 150.0 };
        Ok(Self { img, assumed_dpi })
    }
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
                text_layer_reasons: vec!["image input has no text layer".into()],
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
