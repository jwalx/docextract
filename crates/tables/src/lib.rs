//! Tables: rebuild rows, columns and cells from the words inside a table
//! region.
//!
//! The grid method works on native and OCR text alike: rows are visual lines
//! (merged when a cell wraps onto a second line), and column boundaries are
//! vertical gaps that run through most rows. Header rows are detected from
//! their position and text. A table touching the bottom of the page is marked
//! open, so the next page knows its columns.

use dx_contracts::{BBox, Cell, Table, Word};
use dx_pagemap::group_lines;

#[derive(Debug, Clone, Copy)]
pub struct GridConfig {
    /// A vertical gap must be free of words in at least this share of rows.
    pub column_support: f32,
    /// Minimum gap width, as a multiple of the median line height.
    pub min_gap: f32,
}

impl Default for GridConfig {
    fn default() -> Self {
        Self {
            column_support: 0.8,
            min_gap: 1.0,
        }
    }
}

/// Rebuilds a table from the words in `region`. Returns `None` when the words
/// do not form at least two rows and two columns.
pub fn grid_table(
    words: &[Word],
    region: &BBox,
    page_height: f32,
    cfg: &GridConfig,
) -> Option<Table> {
    let inside: Vec<Word> = words
        .iter()
        .filter(|w| w.bbox.covered_by(region) >= 0.5)
        .cloned()
        .collect();
    if inside.len() < 4 {
        return None;
    }
    // On a photographed or tilted page a table's rows slope; level them first
    // so a row is not read together with its neighbour.
    let mid_x = (region.x0 + region.x1) / 2.0;
    let slope = row_slope(&inside);
    let inside: Vec<Word> = if slope == 0.0 {
        inside
    } else {
        inside
            .into_iter()
            .map(|mut w| {
                let dy = (w.bbox.center().0 - mid_x) * slope;
                w.bbox = BBox::new(w.bbox.x0, w.bbox.y0 - dy, w.bbox.x1, w.bbox.y1 - dy);
                w
            })
            .collect()
    };
    let unlevel = |b: BBox| {
        let dy = (b.center().0 - mid_x) * slope;
        BBox::new(b.x0, b.y0 + dy, b.x1, b.y1 + dy)
    };
    let lines = group_lines(inside);
    let mut heights: Vec<f32> = lines.iter().map(|l| l.bbox.height()).collect();
    heights.sort_by(|a, b| a.total_cmp(b));
    let mh = heights[heights.len() / 2].max(1.0);

    // Column gaps: x positions not covered by any word, in most lines.
    let x0 = region.x0.floor() as i32;
    let x1 = region.x1.ceil() as i32;
    let width = (x1 - x0).max(1) as usize;
    let mut covered = vec![0u32; width];
    for l in &lines {
        let mut row = vec![false; width];
        for w in &l.words {
            let a = ((w.bbox.x0 as i32 - x0).max(0) as usize).min(width - 1);
            let b = ((w.bbox.x1.ceil() as i32 - x0).max(0) as usize).min(width);
            row[a..b].iter_mut().for_each(|x| *x = true);
        }
        for (i, c) in row.iter().enumerate() {
            if *c {
                covered[i] += 1;
            }
        }
    }
    let allowed = ((1.0 - cfg.column_support) * lines.len() as f32).floor() as u32;
    let mut cuts = Vec::new();
    let mut i = 0;
    while i < width {
        if covered[i] <= allowed {
            let st = i;
            while i < width && covered[i] <= allowed {
                i += 1;
            }
            let gap = (i - st) as f32;
            if st > 0 && i < width && gap >= cfg.min_gap * mh {
                cuts.push(x0 as f32 + (st + i) as f32 / 2.0);
            }
        } else {
            i += 1;
        }
    }
    let cols = cuts.len() + 1;
    if cols < 2 || lines.len() < 2 {
        return None;
    }
    let col_of = |w: &Word| cuts.iter().filter(|c| w.bbox.center().0 > **c).count();

    // Rows: a line whose first column is empty continues the row above
    // (wrapped description), unless it is the first line.
    let mut rows: Vec<Vec<Vec<&Word>>> = Vec::new();
    let mut row_boxes: Vec<BBox> = Vec::new();
    for l in &lines {
        let mut cells: Vec<Vec<&Word>> = vec![Vec::new(); cols];
        for w in &l.words {
            cells[col_of(w)].push(w);
        }
        let filled = cells.iter().filter(|c| !c.is_empty()).count();
        // A lone, non-numeric fragment right under a fuller row is a wrapped cell.
        let lone_text = cells
            .iter()
            .find(|c| !c.is_empty())
            .map(|c| c.iter().map(|w| w.text.as_str()).collect::<String>())
            .unwrap_or_default();
        let numeric = lone_text.chars().filter(|c| c.is_ascii_digit()).count() * 2
            > lone_text.chars().count();
        let prev_filled = rows
            .last()
            .map(|r| r.iter().filter(|c| !c.is_empty()).count())
            .unwrap_or(0);
        let continues = rows.len() > 1 && filled == 1 && !numeric && prev_filled > 1 && {
            let gap = l.bbox.y0 - row_boxes.last().map(|b| b.y1).unwrap_or(0.0);
            gap < mh * 0.8
        };
        if continues {
            let last = rows.last_mut().expect("non-empty");
            for (c, ws) in cells.into_iter().enumerate() {
                last[c].extend(ws);
            }
            let lb = row_boxes.last_mut().expect("non-empty");
            *lb = lb.union(&l.bbox);
        } else {
            rows.push(cells);
            row_boxes.push(l.bbox);
        }
    }

    let header_row = looks_like_header(&rows[0]);
    let mut cells = Vec::new();
    for (r, row) in rows.iter().enumerate() {
        for (c, ws) in row.iter().enumerate() {
            if ws.is_empty() {
                continue;
            }
            let text = ws
                .iter()
                .map(|w| w.text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            let bbox = unlevel(BBox::union_all(ws.iter().map(|w| &w.bbox)).unwrap_or_default());
            cells.push(Cell {
                id: String::new(),
                row: r as u32,
                col: c as u32,
                rowspan: 1,
                colspan: 1,
                text,
                bbox,
                header: r == 0 && header_row,
            });
        }
    }
    let bottom = row_boxes.last().map(|b| b.y1).unwrap_or(region.y1);
    Some(Table {
        rows: rows.len() as u32,
        cols: cols as u32,
        cells,
        open_at_bottom: page_height > 0.0 && bottom > page_height * 0.9,
    })
}

/// Smallest row slope (rise over run) worth levelling: about 0.3 degrees.
pub const MIN_ROW_SLOPE: f32 = 0.005;

/// The slope of a table's rows, from its words: the slope at which word
/// centres pile into the sharpest rows. 0 when the rows are level or there
/// are too few words to tell.
pub fn row_slope(words: &[Word]) -> f32 {
    if words.len() < 8 {
        return 0.0;
    }
    let mut hs: Vec<f32> = words.iter().map(|w| w.bbox.height()).collect();
    hs.sort_by(|a, b| a.total_cmp(b));
    let bin = (hs[hs.len() / 2] / 3.0).max(0.5);
    let x_mid = words.iter().map(|w| w.bbox.center().0).sum::<f32>() / words.len() as f32;
    let score = |t: f32| -> f64 {
        let mut bins: std::collections::HashMap<i64, f64> = std::collections::HashMap::new();
        for w in words {
            let (cx, cy) = w.bbox.center();
            let y = cy - (cx - x_mid) * t;
            *bins.entry((y / bin).floor() as i64).or_default() += w.bbox.width() as f64;
        }
        bins.values().map(|v| v * v).sum()
    };
    let (mut best_t, mut best_s) = (0.0f32, score(0.0));
    // About -4 to +4 degrees, in steps of about 0.1 degree.
    for i in -70..=70 {
        let t = i as f32 * 0.001;
        let sc = score(t);
        if sc > best_s * 1.0001 {
            best_s = sc;
            best_t = t;
        }
    }
    if best_t.abs() < MIN_ROW_SLOPE {
        0.0
    } else {
        best_t
    }
}

/// A header row has text in most columns and few numbers.
fn looks_like_header(row: &[Vec<&Word>]) -> bool {
    let texts: Vec<String> = row
        .iter()
        .filter(|c| !c.is_empty())
        .map(|c| {
            c.iter()
                .map(|w| w.text.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect();
    if texts.len() * 2 < row.len() {
        return false;
    }
    let numeric = texts
        .iter()
        .filter(|t| t.chars().filter(|c| c.is_ascii_digit()).count() * 2 > t.chars().count())
        .count();
    numeric * 3 < texts.len().max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tilted_rows_stay_rows() {
        // Three rows of four cells, rising 3 pt per 100 pt to the right.
        let mut words = Vec::new();
        let rows = [
            ["Sodium", "131", "135-145", "L"],
            ["CRP", "26.1", "0-5", "H"],
            ["Platelets", "431", "150-400", "H"],
        ];
        for (r, cells) in rows.iter().enumerate() {
            for (c, t) in cells.iter().enumerate() {
                let x = 50.0 + c as f32 * 120.0;
                let y = 100.0 + r as f32 * 16.0 - x * 0.06;
                words.push(Word::new(*t, BBox::new(x, y, x + 40.0, y + 10.0)));
            }
        }
        let region = BBox::new(40.0, 50.0, 500.0, 200.0);
        let t = grid_table(&words, &region, 800.0, &GridConfig::default()).expect("table");
        assert_eq!((t.rows, t.cols), (3, 4));
        let cell = |r: u32, c: u32| {
            t.cells
                .iter()
                .find(|x| x.row == r && x.col == c)
                .map(|x| x.text.as_str())
        };
        assert_eq!(cell(1, 0), Some("CRP"));
        assert_eq!(cell(1, 1), Some("26.1"));
        assert_eq!(cell(2, 3), Some("H"));
    }

    #[test]
    fn level_rows_have_no_slope() {
        let words: Vec<Word> = (0..12)
            .map(|i| {
                let (x, y) = ((i % 4) as f32 * 100.0, (i / 4) as f32 * 20.0);
                Word::new("12.50", BBox::new(x, y, x + 30.0, y + 10.0))
            })
            .collect();
        assert_eq!(row_slope(&words), 0.0);
    }

    fn w(t: &str, x: f32, y: f32) -> Word {
        Word::new(t, BBox::new(x, y, x + 8.0 * t.len() as f32 * 0.6, y + 10.0))
    }

    #[test]
    fn rebuilds_a_simple_table() {
        let words = vec![
            w("Item", 50.0, 100.0),
            w("Qty", 250.0, 100.0),
            w("Amount", 350.0, 100.0),
            w("Steel", 50.0, 115.0),
            w("bolts", 80.0, 115.0),
            w("4", 250.0, 115.0),
            w("12.00", 350.0, 115.0),
            w("M8", 50.0, 127.0), // wrapped description
            w("Nuts", 50.0, 145.0),
            w("8", 250.0, 145.0),
            w("4.00", 350.0, 145.0),
        ];
        let t = grid_table(
            &words,
            &BBox::new(40.0, 95.0, 420.0, 160.0),
            800.0,
            &GridConfig::default(),
        )
        .unwrap();
        assert_eq!((t.rows, t.cols), (3, 3));
        assert_eq!(t.text_at(1, 0), "Steel bolts M8");
        assert_eq!(t.text_at(2, 2), "4.00");
        assert_eq!(
            t.header_texts(),
            vec!["Item".to_string(), "Qty".to_string(), "Amount".to_string()]
        );
        assert!(!t.open_at_bottom);
    }

    #[test]
    fn refuses_non_tables() {
        let words = vec![
            w("Just", 50.0, 100.0),
            w("a", 80.0, 100.0),
            w("sentence", 95.0, 100.0),
            w("here", 150.0, 100.0),
        ];
        assert!(
            grid_table(
                &words,
                &BBox::new(0.0, 0.0, 600.0, 800.0),
                800.0,
                &GridConfig::default()
            )
            .is_none()
        );
    }
}
