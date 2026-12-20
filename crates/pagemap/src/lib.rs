//! Page model builder.
//!
//! Turns words (native PDF text or OCR) and layout regions into a [`PageModel`]
//! with stable block, line and cell ids, in reading order, and writes the
//! compact page text the extraction LLM reads.
//!
//! The module is pure Rust with no models, so it is fully covered by unit,
//! property and golden tests.

mod lines;
mod order;
mod text;

pub use lines::{LineGroup, group_lines};
pub use order::xy_cut_order;
pub use text::{carry_out, write_page_text};

use dx_contracts::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Input of the `pagemap` stage.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PageMapInput {
    pub document_id: String,
    pub number: u32,
    pub width: f32,
    pub height: f32,
    pub words: Vec<Word>,
    #[serde(default)]
    pub regions: Vec<Region>,
    /// Tables already rebuilt by the `tables` stage, keyed by region index.
    #[serde(default)]
    pub tables: Vec<RegionTable>,
    #[serde(default)]
    pub text_source: TextSourceMix,
    #[serde(default)]
    pub image_ref: Option<String>,
    #[serde(default)]
    pub carry_in: Option<CarryOver>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RegionTable {
    pub region: usize,
    pub table: Table,
}

/// Output of the `pagemap` stage.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PageMapOutput {
    pub page: PageModel,
    pub text: PageText,
    pub carry_out: CarryOver,
}

/// Layout regions below this score are ignored.
pub const MIN_REGION_SCORE: f32 = 0.35;
/// A word belongs to the region covering at least this share of its box.
pub const MIN_WORD_COVER: f32 = 0.5;

/// A table region this much inside a larger table region is dropped.
pub const NESTED_TABLE_COVER: f32 = 0.7;

/// Builds the page model and page text.
pub fn build(input: PageMapInput) -> PageMapOutput {
    let PageMapInput {
        document_id,
        number,
        width,
        height,
        words,
        regions,
        tables,
        text_source,
        image_ref,
        carry_in,
    } = input;

    // 1. Keep confident regions. A table region lying mostly inside a larger
    // table region is the same table seen twice: keep the larger one, so no
    // row is written twice.
    let confident: Vec<(usize, Region)> = regions
        .into_iter()
        .enumerate()
        .filter(|(_, r)| r.score >= MIN_REGION_SCORE)
        .collect();
    let regions: Vec<(usize, Region)> = confident
        .iter()
        .filter(|(i, r)| {
            r.kind != BlockKind::Table
                || !confident.iter().any(|(j, o)| {
                    j != i
                        && o.kind == BlockKind::Table
                        && (o.bbox.area() > r.bbox.area()
                            || (o.bbox.area() == r.bbox.area() && j < i))
                        && r.bbox.covered_by(&o.bbox) >= NESTED_TABLE_COVER
                })
        })
        .cloned()
        .collect();
    let region_table: Vec<Option<&Table>> = regions
        .iter()
        .map(|(orig, _)| tables.iter().find(|t| t.region == *orig).map(|t| &t.table))
        .collect();
    // Only a table that wrote the word may claim it; a word the table rebuild
    // left out stays ordinary text, so it is never lost.
    let table_wrote = |t: &Table, w: &Word| {
        let (x, y) = w.bbox.center();
        let text = w.text.trim();
        t.cells.iter().any(|c| {
            c.bbox.expand(1.0, f32::MAX, f32::MAX).contains_point(x, y) && c.text.contains(text)
        })
    };

    // 2. Assign words to regions; unclaimed words become orphans.
    let mut per_region: Vec<Vec<Word>> = vec![Vec::new(); regions.len()];
    let mut orphans: Vec<Word> = Vec::new();
    for w in words.into_iter().filter(|w| !w.text.trim().is_empty()) {
        // A word inside a rebuilt table belongs to the table, whatever other
        // region also covers it: the table already writes it.
        let best = regions
            .iter()
            .enumerate()
            .map(|(i, (_, r))| (i, w.bbox.covered_by(&r.bbox)))
            .filter(|(_, c)| *c >= MIN_WORD_COVER)
            .filter(|(i, _)| region_table[*i].is_none_or(|t| table_wrote(t, &w)))
            .max_by(|a, b| {
                (region_table[a.0].is_some(), a.1)
                    .partial_cmp(&(region_table[b.0].is_some(), b.1))
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
        match best {
            Some((i, _)) => per_region[i].push(w),
            None => orphans.push(w),
        }
    }

    // 3. Draft blocks from regions.
    struct Draft {
        kind: BlockKind,
        bbox: BBox,
        groups: Vec<LineGroup>,
        table: Option<Table>,
        score: f32,
        model_order: Option<u32>,
    }
    let mut drafts: Vec<Draft> = Vec::new();
    for (i, (orig_idx, region)) in regions.iter().enumerate() {
        let ws = std::mem::take(&mut per_region[i]);
        let table = tables
            .iter()
            .find(|t| t.region == *orig_idx)
            .map(|t| t.table.clone());
        if ws.is_empty() && table.is_none() && region.kind != BlockKind::Figure {
            continue;
        }
        let groups = group_lines(ws);
        let mut kind = region.kind;
        // A "table" holding a single line reads better as text.
        if kind == BlockKind::Table && table.is_none() && groups.len() <= 1 {
            kind = BlockKind::Paragraph;
        }
        drafts.push(Draft {
            kind,
            bbox: region.bbox,
            groups,
            table,
            score: region.score,
            model_order: region.order,
        });
    }

    // 4. Orphans form rule-based blocks, so a layout miss never drops text.
    let orphan_lines = group_lines(orphans);
    for block_lines in split_into_blocks(orphan_lines) {
        let bbox = BBox::union_all(block_lines.iter().map(|g| &g.bbox)).unwrap_or_default();
        drafts.push(Draft {
            kind: BlockKind::Other,
            bbox,
            groups: block_lines,
            table: None,
            score: 1.0,
            model_order: None,
        });
    }

    // 5. Classify rule-based blocks (and refine headers/footers) heuristically.
    let median_h = median(
        drafts
            .iter()
            .flat_map(|d| d.groups.iter().map(|g| g.bbox.height()))
            .collect(),
    );
    for d in drafts.iter_mut() {
        if d.kind == BlockKind::Other {
            d.kind = guess_kind(&d.bbox, &d.groups, width, height, median_h);
        }
    }

    // 6. Reading order: the model's when every region has one, otherwise XY-cut.
    let order: Vec<usize> = if !drafts.is_empty() && drafts.iter().all(|d| d.model_order.is_some())
    {
        let mut idx: Vec<usize> = (0..drafts.len()).collect();
        idx.sort_by_key(|&i| drafts[i].model_order.unwrap_or(u32::MAX));
        idx
    } else {
        let boxes: Vec<BBox> = drafts.iter().map(|d| d.bbox).collect();
        xy_cut_order(&boxes)
    };
    // Furniture goes last so ids of content blocks stay stable.
    let mut ordered: Vec<usize> = order
        .iter()
        .copied()
        .filter(|&i| !drafts[i].kind.is_furniture())
        .collect();
    ordered.extend(
        order
            .iter()
            .copied()
            .filter(|&i| drafts[i].kind.is_furniture()),
    );

    // 7. Assign ids.
    let mut blocks = Vec::with_capacity(drafts.len());
    let mut taken: Vec<Option<Draft>> = drafts.into_iter().map(Some).collect();
    for (pos, &i) in ordered.iter().enumerate() {
        let d = taken[i].take().expect("each draft used once");
        let bid = format!("B{}", pos + 1);
        let lines: Vec<Line> = d
            .groups
            .into_iter()
            .enumerate()
            .map(|(li, g)| g.into_line(format!("{bid}.{}", li + 1)))
            .collect();
        let table = d.table.map(|mut t| {
            for c in t.cells.iter_mut() {
                c.id = format!("{bid}.r{}c{}", c.row, c.col);
            }
            t
        });
        let level = (d.kind == BlockKind::Heading || d.kind == BlockKind::Title)
            .then(|| if d.kind == BlockKind::Title { 1 } else { 2 });
        blocks.push(Block {
            id: bid,
            kind: d.kind,
            bbox: d.bbox,
            order: pos as u32,
            lines,
            table,
            layout_score: d.score,
            level,
        });
    }

    let ocr_mean_confidence = {
        let ocr: Vec<f32> = blocks
            .iter()
            .flat_map(|b| b.lines.iter())
            .flat_map(|l| l.words.iter())
            .filter(|w| w.source == TextSource::Ocr)
            .map(|w| w.confidence)
            .collect();
        (!ocr.is_empty()).then(|| ocr.iter().sum::<f32>() / ocr.len() as f32)
    };

    let page = PageModel {
        document_id,
        number,
        width,
        height,
        text_source,
        ocr_mean_confidence,
        image_ref,
        blocks,
        warnings: vec![],
    };
    let text = write_page_text(&page, carry_in.as_ref());
    let carry_out = carry_out(&page);
    PageMapOutput {
        page,
        text,
        carry_out,
    }
}

/// Groups lines into blocks by vertical gaps and horizontal overlap.
fn split_into_blocks(mut lines: Vec<LineGroup>) -> Vec<Vec<LineGroup>> {
    lines.sort_by(|a, b| {
        a.bbox
            .y0
            .total_cmp(&b.bbox.y0)
            .then(a.bbox.x0.total_cmp(&b.bbox.x0))
    });
    let mut blocks: Vec<Vec<LineGroup>> = Vec::new();
    'outer: for l in lines {
        let lh = l.bbox.height().max(1.0);
        for b in blocks.iter_mut().rev() {
            let last = b.last().expect("non-empty");
            let gap = l.bbox.y0 - last.bbox.y1;
            let h_overlap = (l.bbox.x1.min(last.bbox.x1) - l.bbox.x0.max(last.bbox.x0)).max(0.0);
            let similar_size = (l.bbox.height() / last.bbox.height().max(1.0) - 1.0).abs() < 0.35;
            if gap >= -lh * 0.3 && gap <= lh * 0.9 && h_overlap > 0.0 && similar_size {
                b.push(l);
                continue 'outer;
            }
            if gap > lh * 3.0 {
                break;
            }
        }
        blocks.push(vec![l]);
    }
    blocks
}

fn guess_kind(bbox: &BBox, lines: &[LineGroup], w: f32, h: f32, median_h: f32) -> BlockKind {
    let text: String = lines.iter().map(|g| g.text()).collect::<Vec<_>>().join(" ");
    let short = text.chars().count() < 80;
    let is_page_number = text
        .trim()
        .chars()
        .all(|c| c.is_ascii_digit() || c.is_whitespace() || "/-.".contains(c))
        || text.to_lowercase().starts_with("page ");
    if bbox.y1 < h * 0.06 && short {
        return BlockKind::PageHeader;
    }
    if bbox.y0 > h * 0.94 && (short || is_page_number) {
        return BlockKind::PageFooter;
    }
    let mean_h = lines.iter().map(|g| g.bbox.height()).sum::<f32>() / lines.len().max(1) as f32;
    if lines.len() <= 2 && short && median_h > 0.0 && mean_h > median_h * 1.6 {
        return if bbox.y0 < h * 0.25 && mean_h > median_h * 2.0 {
            BlockKind::Title
        } else {
            BlockKind::Heading
        };
    }
    if lines.iter().all(|g| g.is_key_value()) {
        return BlockKind::KeyValue;
    }
    if lines.len() == 1
        && (text.trim_start().starts_with('•') || text.trim_start().starts_with("- "))
    {
        return BlockKind::ListItem;
    }
    let _ = w;
    BlockKind::Paragraph
}

fn median(mut v: Vec<f32>) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    v[v.len() / 2]
}

/// The `pagemap` stage.
pub struct PageMapStage;

#[dx_contracts::async_trait]
impl Stage for PageMapStage {
    type Input = PageMapInput;
    type Output = PageMapOutput;
    const NAME: &'static str = "pagemap";
    const VERSION: u32 = 1;
    async fn run(&self, input: PageMapInput, ctx: &StageCtx) -> StageResult<PageMapOutput> {
        ctx.check()?;
        Ok(build(input))
    }
}

#[cfg(test)]
mod tests;
