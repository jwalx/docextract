//! Layout: regions on the page (titles, paragraphs, tables, key-value
//! areas, headers and footers) with reading order.
//!
//! [`LayoutEngine`] is implemented by [`HeronOnnx`] (feature `onnx`: the
//! Docling Heron RT-DETRv2 layout model, Apache-2.0, run on ONNX Runtime),
//! [`PpDocLayout`] (feature `oar`: PP-DocLayoutV4, Apache-2.0, the default
//! when its file is present)
//! and by [`NoLayout`], which returns no regions so the page model falls back
//! to its rule-based blocks. Layout is a hint, never a gate: words outside
//! every region are kept.

#[cfg(feature = "onnx")]
mod heron;
#[cfg(feature = "onnx")]
pub use heron::{HeronConfig, HeronOnnx};
#[cfg(feature = "oar")]
mod ppdoc;
#[cfg(feature = "oar")]
pub use ppdoc::{PpDocLayout, PpDocLayoutConfig, ort_config};

use dx_contracts::{BlockKind, LayoutResult, StageResult};

pub trait LayoutEngine: Send + Sync {
    fn name(&self) -> &str;
    fn detect(&self, image: &[u8], px_to_pt: f32) -> StageResult<LayoutResult>;
}

/// No model: the page model builds blocks from text geometry alone.
#[derive(Debug, Clone, Default)]
pub struct NoLayout;

impl LayoutEngine for NoLayout {
    fn name(&self) -> &str {
        "none"
    }
    fn detect(&self, _image: &[u8], _px_to_pt: f32) -> StageResult<LayoutResult> {
        Ok(LayoutResult {
            regions: vec![],
            engine: "none".into(),
        })
    }
}

/// Docling / DocLayNet-style class names to block kinds.
pub fn kind_for_label(label: &str) -> BlockKind {
    match label.to_ascii_lowercase().replace(['-', '_'], " ").as_str() {
        "title" => BlockKind::Title,
        "section header" => BlockKind::Heading,
        "text" | "footnote" | "code" => BlockKind::Paragraph,
        "list item" => BlockKind::ListItem,
        "table" | "document index" => BlockKind::Table,
        "picture" | "figure" => BlockKind::Figure,
        "caption" => BlockKind::Caption,
        "page header" => BlockKind::PageHeader,
        "page footer" => BlockKind::PageFooter,
        "formula" => BlockKind::Formula,
        "key value region" | "form" => BlockKind::KeyValue,
        _ => BlockKind::Other,
    }
}

/// PP-DocLayout (V2, V3, V4) class names to block kinds.
pub fn ppdoc_kind(label: &str) -> BlockKind {
    match label {
        "doc_title" => BlockKind::Title,
        "paragraph_title" => BlockKind::Heading,
        "text" | "content" | "abstract" | "reference" | "reference_content" | "footnote"
        | "vision_footnote" | "aside_text" | "vertical_text" | "number" | "algorithm" => {
            BlockKind::Paragraph
        }
        "table" => BlockKind::Table,
        "image" | "chart" | "seal" | "header_image" | "footer_image" => BlockKind::Figure,
        "figure_title" => BlockKind::Caption,
        "header" => BlockKind::PageHeader,
        "footer" => BlockKind::PageFooter,
        "display_formula" | "inline_formula" | "formula_number" => BlockKind::Formula,
        _ => BlockKind::Other,
    }
}

/// Docling Heron class order (17 classes).
pub const HERON_LABELS: [&str; 17] = [
    "Caption",
    "Footnote",
    "Formula",
    "List-item",
    "Page-footer",
    "Page-header",
    "Picture",
    "Section-header",
    "Table",
    "Text",
    "Title",
    "Document Index",
    "Code",
    "Checkbox-Selected",
    "Checkbox-Unselected",
    "Form",
    "Key-Value Region",
];

/// Non-maximum suppression over (box, score, class) detections, per class.
pub fn nms(
    mut dets: Vec<(dx_contracts::BBox, f32, usize)>,
    iou: f32,
) -> Vec<(dx_contracts::BBox, f32, usize)> {
    dets.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut keep: Vec<(dx_contracts::BBox, f32, usize)> = Vec::new();
    for d in dets {
        if !keep.iter().any(|k| k.2 == d.2 && k.0.iou(&d.0) > iou) {
            keep.push(d);
        }
    }
    keep
}

#[cfg(test)]
mod tests {
    use super::*;
    use dx_contracts::BBox;

    #[test]
    fn labels_and_nms() {
        assert_eq!(kind_for_label("Section-header"), BlockKind::Heading);
        assert_eq!(kind_for_label("Key-Value Region"), BlockKind::KeyValue);
        assert_eq!(kind_for_label("Page-footer"), BlockKind::PageFooter);
        let d = vec![
            (BBox::new(0.0, 0.0, 10.0, 10.0), 0.9, 1),
            (BBox::new(1.0, 1.0, 10.0, 10.0), 0.8, 1),
            (BBox::new(1.0, 1.0, 10.0, 10.0), 0.7, 2),
        ];
        assert_eq!(nms(d, 0.5).len(), 2);
    }
}
