use crate::BBox;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Where a word's text came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "snake_case")]
pub enum TextSource {
    /// The PDF's own text layer.
    #[default]
    Native,
    /// OCR of the rendered page.
    Ocr,
    /// The second-look vision re-read.
    Reread,
}

/// A word with its box and confidence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Word {
    pub text: String,
    pub bbox: BBox,
    /// 1.0 for native PDF text, the OCR score otherwise.
    #[serde(default = "one")]
    pub confidence: f32,
    #[serde(default)]
    pub source: TextSource,
}

fn one() -> f32 {
    1.0
}

impl Word {
    pub fn new(text: impl Into<String>, bbox: BBox) -> Self {
        Word {
            text: text.into(),
            bbox,
            confidence: 1.0,
            source: TextSource::Native,
        }
    }
    pub fn ocr(text: impl Into<String>, bbox: BBox, confidence: f32) -> Self {
        Word {
            text: text.into(),
            bbox,
            confidence,
            source: TextSource::Ocr,
        }
    }
}

/// A line of words inside a block. Its id (`B7.2`) is what the LLM cites.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Line {
    pub id: String,
    pub text: String,
    pub bbox: BBox,
    pub words: Vec<Word>,
    /// True when the line reads as `label: value` or label and value side by side.
    #[serde(default)]
    pub key_value: bool,
}

impl Line {
    pub fn mean_confidence(&self) -> f32 {
        if self.words.is_empty() {
            return 1.0;
        }
        self.words.iter().map(|w| w.confidence).sum::<f32>() / self.words.len() as f32
    }
}

/// A table cell.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Cell {
    /// `B9.r3c2`
    pub id: String,
    pub row: u32,
    pub col: u32,
    #[serde(default = "one_u32")]
    pub rowspan: u32,
    #[serde(default = "one_u32")]
    pub colspan: u32,
    pub text: String,
    pub bbox: BBox,
    #[serde(default)]
    pub header: bool,
}

fn one_u32() -> u32 {
    1
}

/// A table rebuilt into rows and columns.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, Default)]
pub struct Table {
    pub rows: u32,
    pub cols: u32,
    pub cells: Vec<Cell>,
    /// True when the last row reaches the bottom of the page and the table may continue.
    #[serde(default)]
    pub open_at_bottom: bool,
}

impl Table {
    /// Cell text by row and column, `""` if empty.
    pub fn text_at(&self, row: u32, col: u32) -> &str {
        self.cells
            .iter()
            .find(|c| {
                row >= c.row && row < c.row + c.rowspan && col >= c.col && col < c.col + c.colspan
            })
            .map(|c| c.text.as_str())
            .unwrap_or("")
    }

    /// Header row texts (row 0 when marked as header).
    pub fn header_texts(&self) -> Vec<String> {
        (0..self.cols)
            .map(|c| self.text_at(0, c).to_string())
            .collect()
    }
}

/// Kind of a layout block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BlockKind {
    Title,
    Heading,
    Paragraph,
    ListItem,
    Table,
    Figure,
    Caption,
    PageHeader,
    PageFooter,
    KeyValue,
    Formula,
    Other,
}

impl BlockKind {
    /// Blocks left out of the LLM's page text.
    pub fn is_furniture(self) -> bool {
        matches!(self, BlockKind::PageHeader | BlockKind::PageFooter)
    }
}

/// A layout block with its lines (and cells, for tables).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Block {
    /// `B7`, unique within the page, numbered in reading order.
    pub id: String,
    pub kind: BlockKind,
    pub bbox: BBox,
    /// Position in reading order (0-based).
    pub order: u32,
    #[serde(default)]
    pub lines: Vec<Line>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<Table>,
    /// Layout detector score; 1.0 for rule-based blocks.
    #[serde(default = "one")]
    pub layout_score: f32,
    /// Heading level for headings (1 = top).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<u8>,
}

impl Block {
    pub fn text(&self) -> String {
        self.lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// Mix of text sources on a page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "snake_case")]
pub enum TextSourceMix {
    #[default]
    Native,
    Ocr,
    Mixed,
}

/// The page model: every later stage, and every value in the answer, points back here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PageModel {
    pub document_id: String,
    /// 1-based page number.
    pub number: u32,
    pub width: f32,
    pub height: f32,
    pub text_source: TextSourceMix,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ocr_mean_confidence: Option<f32>,
    /// Cache key of the rendered page image, used for crops.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_ref: Option<String>,
    pub blocks: Vec<Block>,
    #[serde(default)]
    pub warnings: Vec<String>,
}

impl PageModel {
    pub fn lines(&self) -> impl Iterator<Item = &Line> {
        self.blocks.iter().flat_map(|b| b.lines.iter())
    }

    pub fn line(&self, id: &str) -> Option<&Line> {
        self.lines().find(|l| l.id == id)
    }

    /// Finds the block owning a line or cell id (`B7.2` or `B9.r3c2` belong to `B7`/`B9`).
    pub fn block_of(&self, id: &str) -> Option<&Block> {
        let bid = id.split('.').next().unwrap_or(id);
        self.blocks.iter().find(|b| b.id == bid)
    }

    pub fn word_count(&self) -> usize {
        self.lines().map(|l| l.words.len()).sum()
    }

    pub fn full_text(&self) -> String {
        self.blocks
            .iter()
            .filter(|b| !b.kind.is_furniture())
            .map(|b| b.text())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// A layout region as found by a layout model, before words are assigned.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Region {
    pub kind: BlockKind,
    pub bbox: BBox,
    pub score: f32,
    /// Reading order from the model, when it provides one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<u32>,
    /// The model's own class name (`seal`, `chart`, `header_image`...), finer
    /// than `kind`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// A rendered page image, referenced by cache key or held inline as PNG bytes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PageImage {
    pub width_px: u32,
    pub height_px: u32,
    pub dpi: f32,
    /// Cache key under which the PNG bytes are stored.
    pub key: String,
}

impl PageImage {
    /// Factor that turns pixel coordinates into PDF points.
    pub fn px_to_pt(&self) -> f32 {
        72.0 / self.dpi
    }
}

/// Output of the render stage for one page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RenderedPage {
    pub number: u32,
    pub width: f32,
    pub height: f32,
    /// Words from the PDF's text layer (empty for images).
    pub native_words: Vec<Word>,
    /// Whether the text layer passed DocExtract's quality check.
    pub text_layer_ok: bool,
    #[serde(default)]
    pub text_layer_reasons: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<PageImage>,
}

/// Output of the OCR stage.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, Default)]
pub struct OcrResult {
    pub words: Vec<Word>,
    pub engine: String,
    /// The recognised lines, when the engine reports them: each line's box,
    /// score and its words as a range of `words`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lines: Vec<OcrLine>,
}

/// One recognised text line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct OcrLine {
    pub bbox: BBox,
    pub confidence: f32,
    /// First word of the line in `OcrResult::words`.
    pub first_word: usize,
    pub word_count: usize,
}

/// Output of the layout stage.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, Default)]
pub struct LayoutResult {
    pub regions: Vec<Region>,
    pub engine: String,
}

/// The page text the LLM reads, with the carry-over from the previous page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, Default)]
pub struct PageText {
    pub page: u32,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub carry_over: Option<CarryOver>,
    /// Rough token count (characters / 4).
    pub approx_tokens: usize,
}

/// Context carried from one page to the next.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, Default)]
pub struct CarryOver {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_table: Option<OpenTable>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_heading: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, Default)]
pub struct OpenTable {
    pub block_id: String,
    pub page: u32,
    pub header: Vec<String>,
}
