//! Ingest: accept a file, recognise its format from its bytes, enforce
//! limits, and give it a content hash.

use dx_contracts::{StageError, StageResult, content_hash};
use serde::{Deserialize, Serialize};

/// File formats DocExtract reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FileKind {
    Pdf,
    Png,
    Jpeg,
    Tiff,
    Webp,
    Bmp,
}

impl FileKind {
    pub fn is_image(self) -> bool {
        self != FileKind::Pdf
    }
    pub fn mime(self) -> &'static str {
        match self {
            FileKind::Pdf => "application/pdf",
            FileKind::Png => "image/png",
            FileKind::Jpeg => "image/jpeg",
            FileKind::Tiff => "image/tiff",
            FileKind::Webp => "image/webp",
            FileKind::Bmp => "image/bmp",
        }
    }
}

/// Recognises the format from magic bytes (never from the file name).
pub fn sniff(bytes: &[u8]) -> Option<FileKind> {
    let head = &bytes[..bytes.len().min(1024)];
    if head.windows(5).any(|w| w == b"%PDF-") {
        return Some(FileKind::Pdf);
    }
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => Some(FileKind::Png),
        [0xFF, 0xD8, 0xFF, ..] => Some(FileKind::Jpeg),
        [b'I', b'I', 42, 0, ..] | [b'M', b'M', 0, 42, ..] => Some(FileKind::Tiff),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some(FileKind::Webp),
        [b'B', b'M', ..] => Some(FileKind::Bmp),
        _ => None,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Limits {
    pub max_bytes: usize,
    pub max_pages: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_bytes: 50 * 1024 * 1024,
            max_pages: 200,
        }
    }
}

/// An accepted file.
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Ingested {
    pub kind: FileKind,
    /// `b3:` content hash; doubles as the document id and cache key.
    pub hash: String,
    pub size: usize,
    #[serde(default)]
    pub file_name: Option<String>,
}

/// Checks a file and returns its kind and hash.
pub fn ingest(bytes: &[u8], file_name: Option<&str>, limits: &Limits) -> StageResult<Ingested> {
    if bytes.is_empty() {
        return Err(StageError::InvalidInput("the file is empty".into()));
    }
    if bytes.len() > limits.max_bytes {
        return Err(StageError::InvalidInput(format!(
            "the file is {} bytes; the limit is {}",
            bytes.len(),
            limits.max_bytes
        )));
    }
    let kind = sniff(bytes).ok_or_else(|| {
        StageError::Unsupported(
            "unsupported file type; send a PDF or an image (PNG, JPEG, TIFF, WebP, BMP)".into(),
        )
    })?;
    if kind == FileKind::Pdf && bytes.windows(8).take(4096).any(|w| w == b"/Encrypt") {
        tracing::debug!(
            "PDF declares encryption; rendering will tell whether it opens without a password"
        );
    }
    Ok(Ingested {
        kind,
        hash: content_hash(bytes),
        size: bytes.len(),
        file_name: file_name.map(sanitize_name),
    })
}

/// Keeps a file name safe to log and display.
fn sanitize_name(n: &str) -> String {
    let base = n.rsplit(['/', '\\']).next().unwrap_or(n);
    base.chars().filter(|c| !c.is_control()).take(200).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sniffs_and_limits() {
        assert_eq!(sniff(b"%PDF-1.7\n..."), Some(FileKind::Pdf));
        assert_eq!(sniff(&[0x89, b'P', b'N', b'G', 1, 2]), Some(FileKind::Png));
        assert_eq!(sniff(b"hello"), None);
        let l = Limits {
            max_bytes: 10,
            max_pages: 1,
        };
        assert!(ingest(b"", None, &l).is_err());
        assert!(ingest(b"%PDF-1.7 0123456789", None, &l).is_err());
        let ok = ingest(
            b"%PDF-1.7",
            Some("../../etc/inv\u{7}.pdf"),
            &Limits::default(),
        )
        .unwrap();
        assert_eq!(ok.file_name.as_deref(), Some("inv.pdf"));
        assert!(ok.hash.starts_with("b3:"));
        assert!(matches!(
            ingest(b"plain text", None, &Limits::default()),
            Err(StageError::Unsupported(_))
        ));
    }
}
