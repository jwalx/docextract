use crate::{PageRender, PageSource};
use dx_contracts::{PageImage, RenderedPage, StageError, StageResult};
use std::io::Cursor;
use tiff::ColorType;
use tiff::decoder::{Decoder, DecodingResult};
use tiff::tags::Tag;

/// A TIFF file, one page per image directory (multi-page faxes and scans,
/// including CCITT Group 4).
pub struct TiffSource {
    pages: Vec<(image::GrayImage, f32)>,
}

fn terr(e: tiff::TiffError) -> StageError {
    StageError::InvalidInput(format!("TIFF: {e}"))
}

impl TiffSource {
    pub fn new(bytes: &[u8]) -> StageResult<Self> {
        let mut d = Decoder::new(Cursor::new(bytes)).map_err(terr)?;
        let mut pages = Vec::new();
        loop {
            let (w, h) = d.dimensions().map_err(terr)?;
            let ct = d.colortype().map_err(terr)?;
            let white_is_zero = d
                .find_tag_unsigned::<u32>(Tag::PhotometricInterpretation)
                .ok()
                .flatten()
                == Some(0);
            let dpi = d
                .get_tag_f32(Tag::XResolution)
                .ok()
                .filter(|r| *r >= 50.0 && *r <= 1200.0)
                .unwrap_or(200.0);
            let data = match d.read_image().map_err(terr)? {
                DecodingResult::U8(v) => v,
                DecodingResult::U16(v) => v.into_iter().map(|x| (x >> 8) as u8).collect(),
                _ => {
                    return Err(StageError::Unsupported(
                        "TIFF sample format not supported".into(),
                    ));
                }
            };
            let gray: Vec<u8> = match ct {
                ColorType::Gray(1) => {
                    let stride = (w as usize).div_ceil(8);
                    let mut out = Vec::with_capacity((w * h) as usize);
                    for y in 0..h as usize {
                        for x in 0..w as usize {
                            let bit = (data.get(y * stride + x / 8).copied().unwrap_or(0)
                                >> (7 - (x % 8)))
                                & 1;
                            // BlackIsZero: 1 is white. WhiteIsZero: 1 is black.
                            let white = if white_is_zero { bit == 0 } else { bit == 1 };
                            out.push(if white { 255 } else { 0 });
                        }
                    }
                    out
                }
                ColorType::Gray(8) => {
                    if white_is_zero {
                        data.iter().map(|v| 255 - v).collect()
                    } else {
                        data
                    }
                }
                ColorType::RGB(8) => data
                    .chunks(3)
                    .map(|c| {
                        ((c[0] as u32 * 299 + c[1] as u32 * 587 + c[2] as u32 * 114) / 1000) as u8
                    })
                    .collect(),
                ColorType::RGBA(8) => data
                    .chunks(4)
                    .map(|c| {
                        ((c[0] as u32 * 299 + c[1] as u32 * 587 + c[2] as u32 * 114) / 1000) as u8
                    })
                    .collect(),
                other => {
                    return Err(StageError::Unsupported(format!(
                        "TIFF colour type {other:?} not supported"
                    )));
                }
            };
            let img = image::GrayImage::from_raw(w, h, gray)
                .ok_or_else(|| StageError::InvalidInput("TIFF size mismatch".into()))?;
            pages.push((img, dpi));
            if !d.more_images() {
                break;
            }
            d.next_image().map_err(terr)?;
        }
        Ok(Self { pages })
    }
}

impl PageSource for TiffSource {
    fn page_count(&self) -> u32 {
        self.pages.len() as u32
    }

    fn render(&self, number: u32, dpi: f32) -> StageResult<PageRender> {
        let (img, native_dpi) = self
            .pages
            .get((number as usize).wrapping_sub(1))
            .ok_or_else(|| StageError::InvalidInput(format!("page {number} does not exist")))?;
        let scale = (dpi / native_dpi).min(1.0);
        let out = if scale < 0.999 {
            image::imageops::resize(
                img,
                (img.width() as f32 * scale) as u32,
                (img.height() as f32 * scale) as u32,
                image::imageops::FilterType::Triangle,
            )
        } else {
            img.clone()
        };
        let mut png = Vec::new();
        image::DynamicImage::ImageLuma8(out.clone())
            .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .map_err(|e| StageError::Internal(e.to_string()))?;
        Ok(PageRender {
            page: RenderedPage {
                number,
                width: img.width() as f32 * 72.0 / native_dpi,
                height: img.height() as f32 * 72.0 / native_dpi,
                native_words: vec![],
                text_layer_ok: false,
                text_layer_reasons: vec!["scanned TIFF input has no text layer".into()],
                image: Some(PageImage {
                    width_px: out.width(),
                    height_px: out.height(),
                    dpi: native_dpi * scale,
                    key: String::new(),
                }),
            },
            png,
        })
    }
}
