use crate::{PageRender, PageSource, TextLayerRules, chars_to_words, check_text_layer};
use dx_contracts::{BBox, PageImage, RenderedPage, StageError, StageResult};
use pdfium_render::prelude::*;
use std::io::Cursor;
use std::sync::Mutex;
use std::sync::{Arc, OnceLock};

/// The PDFium library, bound once per process. PDFium is not thread-safe,
/// so every call goes through one lock; pages are cheap to render compared
/// with the model stages, so this is not the bottleneck.
pub struct PdfiumLib {
    inner: Mutex<Pdfium>,
}

static LIB: OnceLock<Arc<PdfiumLib>> = OnceLock::new();

impl PdfiumLib {
    /// Binds `libpdfium` from `path` (a directory or file), or from the system.
    pub fn get(path: Option<&str>) -> StageResult<Arc<PdfiumLib>> {
        if let Some(l) = LIB.get() {
            return Ok(l.clone());
        }
        let bindings = match path {
            Some(p) => {
                let p = std::path::Path::new(p);
                let file = if p.is_dir() {
                    Pdfium::pdfium_platform_library_name_at_path(p)
                } else {
                    p.to_path_buf()
                };
                Pdfium::bind_to_library(file)
            }
            None => Pdfium::bind_to_system_library(),
        }
        .map_err(|e| StageError::ModelUnavailable(format!("cannot load PDFium: {e}")))?;
        let lib = Arc::new(PdfiumLib {
            inner: Mutex::new(Pdfium::new(bindings)),
        });
        Ok(LIB.get_or_init(|| lib).clone())
    }
}

/// A PDF document. The bytes are kept and the document reopened per call,
/// which keeps the type `Send + Sync` without holding PDFium handles.
pub struct PdfSource {
    lib: Arc<PdfiumLib>,
    bytes: Arc<Vec<u8>>,
    pages: u32,
    rules: TextLayerRules,
}

fn pdf_err(e: PdfiumError) -> StageError {
    StageError::InvalidInput(format!("PDF: {e}"))
}

impl PdfSource {
    pub fn open(lib: Arc<PdfiumLib>, bytes: Vec<u8>) -> StageResult<Self> {
        let pages = {
            let p = lib
                .inner
                .lock()
                .map_err(|_| StageError::Internal("pdfium lock poisoned".into()))?;
            let doc = p
                .load_pdf_from_byte_slice(&bytes, None)
                .map_err(|e| match e {
                    PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError) => {
                        StageError::InvalidInput("the PDF is password-protected".into())
                    }
                    other => pdf_err(other),
                })?;
            doc.pages().len() as u32
        };
        Ok(Self {
            lib,
            bytes: Arc::new(bytes),
            pages,
            rules: TextLayerRules::default(),
        })
    }
}

impl PageSource for PdfSource {
    fn page_count(&self) -> u32 {
        self.pages
    }

    fn render(&self, number: u32, dpi: f32) -> StageResult<PageRender> {
        if number == 0 || number > self.pages {
            return Err(StageError::InvalidInput(format!(
                "page {number} does not exist"
            )));
        }
        let p = self
            .lib
            .inner
            .lock()
            .map_err(|_| StageError::Internal("pdfium lock poisoned".into()))?;
        let doc = p
            .load_pdf_from_byte_slice(&self.bytes, None)
            .map_err(pdf_err)?;
        let page = doc
            .pages()
            .get((number - 1) as PdfPageIndex)
            .map_err(pdf_err)?;
        let (w, h) = (page.width().value, page.height().value);

        // Native text: characters with boxes, flipped to top-left origin.
        let mut chars = Vec::new();
        if let Ok(text) = page.text() {
            for ch in text.chars().iter() {
                let Some(c) = ch.unicode_char() else { continue };
                match ch.loose_bounds() {
                    Ok(r) => chars.push((
                        c,
                        BBox::new(
                            r.left().value,
                            h - r.top().value,
                            r.right().value,
                            h - r.bottom().value,
                        ),
                    )),
                    Err(_) if c.is_whitespace() => chars.push((c, BBox::default())),
                    Err(_) => {}
                }
            }
        }
        let native_words = chars_to_words(&chars);
        let (ok, reasons) = check_text_layer(&native_words, h, &self.rules);

        let target_w = (w * dpi / 72.0).round() as i32;
        let bitmap = page
            .render_with_config(
                &PdfRenderConfig::new()
                    .set_target_width(target_w)
                    .render_form_data(true),
            )
            .map_err(pdf_err)?;
        let img = bitmap.as_image().map_err(pdf_err)?.to_rgb8();
        let mut png = Vec::new();
        img.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .map_err(|e| StageError::Internal(e.to_string()))?;
        Ok(PageRender {
            page: RenderedPage {
                number,
                width: w,
                height: h,
                native_words,
                text_layer_ok: ok,
                text_layer_reasons: reasons,
                image: Some(PageImage {
                    width_px: img.width(),
                    height_px: img.height(),
                    dpi,
                    key: String::new(),
                }),
            },
            png,
        })
    }
}
