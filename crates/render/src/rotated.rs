use crate::{PageRender, PageSource};
use dx_contracts::{StageError, StageResult};
use std::io::Cursor;
use std::sync::Arc;

/// A page source whose page images are turned upright: every render, at any
/// resolution, comes back rotated counter-clockwise by the same quarter turns,
/// so layout, OCR and the crops all share one set of coordinates.
///
/// For pages read by OCR only: native words keep the file's own coordinates,
/// so they are dropped.
pub struct RotatedSource {
    inner: Arc<dyn PageSource>,
    quarter_turns: u8,
}

impl RotatedSource {
    pub fn new(inner: Arc<dyn PageSource>, quarter_turns: u8) -> Self {
        Self {
            inner,
            quarter_turns: quarter_turns % 4,
        }
    }
}

impl PageSource for RotatedSource {
    fn page_count(&self) -> u32 {
        self.inner.page_count()
    }

    fn render(&self, number: u32, dpi: f32) -> StageResult<PageRender> {
        let mut r = self.inner.render(number, dpi)?;
        if self.quarter_turns == 0 {
            return Ok(r);
        }
        let img = image::load_from_memory(&r.png)
            .map_err(|e| StageError::Internal(format!("page image: {e}")))?;
        let img = match self.quarter_turns {
            1 => img.rotate270(),
            2 => img.rotate180(),
            _ => img.rotate90(),
        };
        let mut png = Vec::new();
        img.to_rgb8()
            .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .map_err(|e| StageError::Internal(e.to_string()))?;
        r.png = png;
        r.page.native_words.clear();
        if self.quarter_turns % 2 == 1 {
            std::mem::swap(&mut r.page.width, &mut r.page.height);
        }
        if let Some(i) = &mut r.page.image {
            (i.width_px, i.height_px) = (img.width(), img.height());
        }
        Ok(r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ImageSource;

    #[test]
    fn a_sideways_page_comes_back_upright() {
        // Red in the top right corner: a counter-clockwise turn puts it top left.
        let mut img = image::RgbImage::from_pixel(400, 300, image::Rgb([255, 255, 255]));
        for x in 390..400 {
            for y in 0..10 {
                img.put_pixel(x, y, image::Rgb([255, 0, 0]));
            }
        }
        let mut b = Vec::new();
        img.write_to(&mut Cursor::new(&mut b), image::ImageFormat::Png)
            .unwrap();
        let src: Arc<dyn PageSource> = Arc::new(ImageSource::new(&b).unwrap());
        let before = src.render(1, 150.0).unwrap();
        let r = RotatedSource::new(src, 1).render(1, 150.0).unwrap();
        assert_eq!(
            (r.page.width, r.page.height),
            (before.page.height, before.page.width)
        );
        let i = r.page.image.unwrap();
        assert_eq!((i.width_px, i.height_px), (300, 400));
        let out = image::load_from_memory(&r.png).unwrap().to_rgb8();
        assert_eq!(out.get_pixel(2, 2).0, [255, 0, 0]);
    }
}
