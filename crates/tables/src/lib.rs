//! Tables: rebuild rows, columns and cells from the words inside a table
//! region.
//!
//! The grid method works on native and OCR text alike: rows are visual lines
//! (merged when a cell wraps onto a second line), and column boundaries are
//! vertical gaps that run through most rows. Header rows are detected from
//! their position and text. A table touching the bottom of the page is marked
//! open, so the next page knows its columns.

mod ruled;

pub use ruled::{Gray, ruled_table};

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
    let slope = row_slope(&inside);
    grid_with_slope(&inside, region, page_height, cfg, slope)
}

/// [`grid_table`] for words already chosen, with a known row slope.
pub(crate) fn grid_with_slope(
    inside: &[Word],
    region: &BBox,
    page_height: f32,
    cfg: &GridConfig,
    slope: f32,
) -> Option<Table> {
    if inside.len() < 4 {
        return None;
    }
    let inside = inside.to_vec();
    // On a photographed or tilted page a table's rows slope; level them first
    // so a row is not read together with its neighbour.
    let mid_x = (region.x0 + region.x1) / 2.0;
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
                cuts.extend(
                    sparse_column_cuts(&covered[st..i], cfg.min_gap * mh)
                        .into_iter()
                        .map(|c| x0 as f32 + (st + c) as f32),
                );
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

/// Picks between the table read from printed lines and the one read from
/// the gaps between words. Lines win, except where the gaps find more
/// columns over about the same rows and at least a third of the lined rows
/// hold a cell that runs across one of those columns. Then the lines are only
/// rules between rows (or broken by scan noise), and keeping them would put
/// money out, money in and balance in one cell.
pub fn pick_table(ruled: Option<Table>, grid: Option<Table>) -> Option<Table> {
    match (ruled, grid) {
        (Some(r), Some(g))
            if r.rows >= MIN_ROWS_TO_PREFER_GAPS
                && g.cols > r.cols
                && (g.rows as f32 - r.rows as f32).abs() <= 0.15 * r.rows as f32
                && rows_across_columns(&r, &g) * 3 >= r.rows =>
        {
            Some(g)
        }
        (Some(r), _) => Some(r),
        (None, g) => g,
    }
}

/// Tables with fewer rows always keep their lines.
const MIN_ROWS_TO_PREFER_GAPS: u32 = 4;

/// How many rows of `ruled` hold a cell whose words run across a column
/// boundary of `grid`.
fn rows_across_columns(ruled: &Table, grid: &Table) -> u32 {
    // Each grid column's extent, then the free middle between neighbours.
    let mut spans: Vec<Option<(f32, f32)>> = vec![None; grid.cols as usize];
    for c in &grid.cells {
        let e = &mut spans[c.col as usize];
        *e = Some(match *e {
            None => (c.bbox.x0, c.bbox.x1),
            Some((a, b)) => (a.min(c.bbox.x0), b.max(c.bbox.x1)),
        });
    }
    let spans: Vec<(f32, f32)> = spans.into_iter().flatten().collect();
    let bounds: Vec<f32> = spans
        .windows(2)
        .filter(|w| w[0].1 < w[1].0)
        .map(|w| (w[0].1 + w[1].0) / 2.0)
        .collect();
    let mut rows: Vec<u32> = ruled
        .cells
        .iter()
        .filter(|c| {
            bounds
                .iter()
                .any(|b| c.bbox.x0 < b - BOUNDARY_SLACK && c.bbox.x1 > b + BOUNDARY_SLACK)
        })
        .map(|c| c.row)
        .collect();
    rows.sort_unstable();
    rows.dedup();
    rows.len() as u32
}

/// Points a cell must reach past a column boundary to count as crossing it.
const BOUNDARY_SLACK: f32 = 2.0;

/// Cut positions (offsets into `covered`) for one gap. A column that only
/// some rows fill (money in on a statement where most rows are money out) is
/// covered in too few rows to stop the gap, so the gap runs right across it.
/// When stretches no word touches, each at least `min_gap` wide, have words
/// of at least two rows between them, every such stretch gets a cut and the
/// sparse column keeps its place; otherwise the gap gets one cut, in its
/// middle.
fn sparse_column_cuts(covered: &[u32], min_gap: f32) -> Vec<usize> {
    let mut free: Vec<(usize, usize)> = Vec::new();
    let mut i = 0;
    while i < covered.len() {
        if covered[i] == 0 {
            let st = i;
            while i < covered.len() && covered[i] == 0 {
                i += 1;
            }
            if (i - st) as f32 >= min_gap {
                free.push((st, i));
            }
        } else {
            i += 1;
        }
    }
    let columns_between = free
        .windows(2)
        .all(|w| covered[w[0].1..w[1].0].iter().copied().max().unwrap_or(0) >= 2);
    if free.len() >= 2 && columns_between {
        free.iter().map(|(a, b)| (a + b) / 2).collect()
    } else {
        vec![covered.len() / 2]
    }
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

/// Splits one printed row into its item lines. Many invoices rule only the
/// columns, so all items share one tall row. A new item starts at each line
/// that fills at least half of the filled columns, two of them with numbers; other
/// lines are wrapped text of the item above. `cells` are the words of each
/// cell; the result has the same order, each with one entry per item.
pub(crate) fn rows_of_lines(cells: &[&[Word]]) -> Vec<Vec<Vec<Word>>> {
    let whole = || cells.iter().map(|c| vec![c.to_vec()]).collect();
    if cells.len() < 3 {
        return whole();
    }
    let all: Vec<Word> = cells.iter().flat_map(|c| c.iter().cloned()).collect();
    let mid = BBox::union_all(all.iter().map(|w| &w.bbox)).map_or(0.0, |b| b.center().0);
    let slope = row_slope(&all);
    let y = |w: &Word| w.bbox.center().1 - (w.bbox.center().0 - mid) * slope;
    let mut hs: Vec<f32> = all.iter().map(|w| w.bbox.height()).collect();
    hs.sort_by(f32::total_cmp);
    let tol = hs[hs.len() / 2] * 0.5;
    let mut ys: Vec<f32> = all.iter().map(y).collect();
    ys.sort_by(f32::total_cmp);
    let mut lines: Vec<(f32, f32)> = Vec::new();
    for v in ys {
        match lines.last_mut() {
            Some((first, last)) if v - *last <= tol && v - *first <= 1.5 * tol => *last = v,
            _ => lines.push((v, v)),
        }
    }
    let starts: Vec<f32> = lines
        .iter()
        .filter(|(a, b)| {
            let on = |w: &&Word| (*a..=*b).contains(&y(w));
            let full = cells.iter().filter(|c| c.iter().any(|w| on(&w))).count();
            let number = |c: &&&[Word]| {
                let t: String = c.iter().filter(on).map(|w| w.text.as_str()).collect();
                let d = t.chars().filter(char::is_ascii_digit).count();
                d > 0 && d * 2 >= t.chars().count()
            };
            full * 2 >= cells.len() && cells.iter().filter(number).count() >= 2
        })
        .map(|(a, _)| *a)
        .collect();
    if starts.len() < 2 {
        return whole();
    }
    cells
        .iter()
        .map(|c| {
            let mut parts = vec![Vec::new(); starts.len()];
            for w in c.iter() {
                let i = starts.iter().filter(|s| y(w) >= **s).count();
                parts[i.saturating_sub(1)].push(w.clone());
            }
            parts
        })
        .collect()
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

    /// A page with lines drawn at the given pixel positions (1 px = 1 pt).
    fn page(h: &[(usize, usize, usize)], v: &[(usize, usize, usize)]) -> Vec<u8> {
        let mut p = vec![230u8; 400 * 300];
        for &(y, a, b) in h {
            for x in a..b {
                p[y * 400 + x] = 40;
            }
        }
        for &(x, a, b) in v {
            for y in a..b {
                p[y * 400 + x] = 40;
            }
        }
        p
    }

    fn ruled(p: &[u8], words: &[Word]) -> Option<Table> {
        let img = Gray {
            data: p,
            width: 400,
            height: 300,
        };
        ruled_table(img, 1.0, words, &BBox::new(20.0, 20.0, 380.0, 200.0), 300.0)
    }

    #[test]
    fn text_wrapped_in_a_printed_cell_stays_in_it() {
        // Two label/value pairs whose labels wrap at different heights.
        let p = page(
            &[(20, 20, 380), (60, 20, 380), (90, 20, 380)],
            &[
                (20, 20, 90),
                (110, 20, 90),
                (200, 20, 90),
                (290, 20, 90),
                (379, 20, 90),
            ],
        );
        let t = ruled(
            &p,
            &[
                w("Consignee", 25.0, 28.0),
                w("GST", 25.0, 42.0),
                w("AAA", 120.0, 34.0),
                w("Consigner", 205.0, 26.0),
                w("GST", 205.0, 40.0),
                w("BBB", 300.0, 33.0),
                w("Date", 25.0, 70.0),
                w("1", 120.0, 70.0),
                w("Code", 205.0, 70.0),
                w("2", 300.0, 70.0),
            ],
        )
        .unwrap();
        assert_eq!((t.rows, t.cols), (2, 4));
        assert_eq!(t.text_at(0, 0), "Consignee GST");
        assert_eq!(t.text_at(0, 1), "AAA");
        assert_eq!(t.text_at(0, 2), "Consigner GST");
        assert_eq!(t.text_at(0, 3), "BBB");
        assert_eq!(t.text_at(1, 3), "2");
    }

    #[test]
    fn items_sharing_one_printed_row_become_rows() {
        let p = page(
            &[(20, 20, 380), (45, 20, 380), (150, 20, 380)],
            &[
                (20, 20, 150),
                (150, 20, 150),
                (260, 20, 150),
                (379, 20, 150),
            ],
        );
        let t = ruled(
            &p,
            &[
                w("Item", 25.0, 28.0),
                w("Qty", 160.0, 28.0),
                w("Price", 270.0, 28.0),
                w("Coil", 25.0, 55.0),
                w("10", 160.0, 55.0),
                w("99", 270.0, 55.0),
                w("wide", 25.0, 69.0),
                w("Sheet", 25.0, 90.0),
                w("20", 160.0, 90.0),
                w("88", 270.0, 90.0),
            ],
        )
        .unwrap();
        assert_eq!((t.rows, t.cols), (3, 3));
        assert_eq!(t.text_at(1, 0), "Coil wide");
        assert_eq!(t.text_at(2, 0), "Sheet");
        assert_eq!(t.text_at(2, 2), "88");
    }

    #[test]
    fn no_printed_lines_no_ruled_table() {
        let words = [
            w("a", 30.0, 30.0),
            w("1", 200.0, 30.0),
            w("b", 30.0, 60.0),
            w("2", 200.0, 60.0),
        ];
        assert!(ruled(&page(&[], &[]), &words).is_none());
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

    #[test]
    fn a_column_few_rows_fill_keeps_its_place() {
        // Date | Paid out | Paid in | Balance, with money in on 1 row of 12.
        let mut words = vec![
            Word::new("Date", BBox::new(40.0, 90.0, 70.0, 100.0)),
            Word::new("Out", BBox::new(200.0, 90.0, 230.0, 100.0)),
            Word::new("In", BBox::new(300.0, 90.0, 320.0, 100.0)),
            Word::new("Balance", BBox::new(400.0, 90.0, 450.0, 100.0)),
        ];
        for r in 0..12 {
            let y = 110.0 + r as f32 * 14.0;
            words.push(Word::new("01/02/2026", BBox::new(40.0, y, 90.0, y + 10.0)));
            if r == 3 {
                words.push(Word::new("89.72", BBox::new(295.0, y, 325.0, y + 10.0)));
            } else {
                words.push(Word::new("12.50", BBox::new(200.0, y, 230.0, y + 10.0)));
            }
            words.push(Word::new(
                "-34,840.10",
                BBox::new(400.0, y, 455.0, y + 10.0),
            ));
        }
        let region = BBox::new(35.0, 85.0, 470.0, 290.0);
        let t = grid_table(&words, &region, 800.0, &GridConfig::default()).expect("table");
        assert_eq!(t.cols, 4);
        let col_of = |text: &str| t.cells.iter().find(|c| c.text == text).map(|c| c.col);
        assert_eq!(col_of("89.72"), Some(2));
        assert_eq!(col_of("-34,840.10"), Some(3));
        assert_eq!(col_of("12.50"), Some(1));
    }

    fn cell(row: u32, col: u32, x0: f32, x1: f32) -> Cell {
        Cell {
            id: String::new(),
            row,
            col,
            rowspan: 1,
            colspan: 1,
            text: "x".into(),
            bbox: BBox::new(x0, 100.0 + row as f32 * 14.0, x1, 110.0 + row as f32 * 14.0),
            header: false,
        }
    }

    fn table(rows: u32, cols: u32, cells: Vec<Cell>) -> Table {
        Table {
            rows,
            cols,
            cells,
            open_at_bottom: false,
        }
    }

    #[test]
    fn row_rules_give_way_to_word_gaps_when_cells_run_across_columns() {
        // Word gaps: date | description | out | in | balance over 10 rows.
        let cols = [
            (40.0, 90.0),
            (110.0, 220.0),
            (360.0, 400.0),
            (440.0, 475.0),
            (505.0, 555.0),
        ];
        let grid_cells = (0..10)
            .flat_map(|r| {
                cols.iter()
                    .enumerate()
                    .map(move |(c, (a, b))| cell(r, c as u32, *a, *b))
            })
            .collect();
        let grid = table(10, 5, grid_cells);
        // Lines between rows only: date and description in one cell, the three
        // amounts in another.
        let merged = (0..10)
            .flat_map(|r| [cell(r, 0, 40.0, 220.0), cell(r, 1, 360.0, 555.0)])
            .collect();
        let p = pick_table(Some(table(10, 2, merged)), Some(grid.clone())).unwrap();
        assert_eq!(p.cols, 5);
        // A lined form whose cells stay inside the gap columns keeps its lines.
        let form = (0..10)
            .flat_map(|r| [cell(r, 0, 40.0, 90.0), cell(r, 1, 110.0, 220.0)])
            .collect();
        assert_eq!(
            pick_table(Some(table(10, 2, form)), Some(grid.clone()))
                .unwrap()
                .cols,
            2
        );
        // A short table keeps its lines; no lines means the gaps.
        let short = vec![cell(0, 0, 40.0, 555.0)];
        assert_eq!(
            pick_table(Some(table(2, 1, short)), Some(grid.clone()))
                .unwrap()
                .cols,
            1
        );
        assert_eq!(pick_table(None, Some(grid)).unwrap().cols, 5);
    }
}
