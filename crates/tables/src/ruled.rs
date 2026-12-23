//! Tables with printed grid lines: the cells are the white areas the lines
//! enclose.
//!
//! Dark pixels that form long thin runs are grid lines (letters are too short
//! to). Everything else is flooded; each closed area is a cell, so merged
//! cells, uneven rows and slightly bent lines of a photographed form need no
//! special handling. Text wrapped inside a cell stays in that cell instead of
//! mixing with its neighbour's.

use crate::{row_slope, rows_of_lines};
use dx_contracts::{BBox, Cell, Table, Word};

/// An 8-bit grey page image, row by row.
#[derive(Clone, Copy)]
pub struct Gray<'a> {
    pub data: &'a [u8],
    pub width: usize,
    pub height: usize,
}

/// At least this share of the region's words must sit in closed cells;
/// otherwise the lines are only decoration or partly missing.
const MIN_WORDS_IN_CELLS: f32 = 0.6;
/// A cell with more text lines than this is a box of its own (an address
/// block), not a table cell.
const MAX_CELL_LINES: usize = 3;

/// Rebuilds a table from its printed lines. `None` when the region has no
/// usable grid.
pub fn ruled_table(
    img: Gray,
    px_to_pt: f32,
    words: &[Word],
    region: &BBox,
    page_height: f32,
) -> Option<Table> {
    if px_to_pt <= 0.0 || img.data.len() < img.width * img.height {
        return None;
    }
    let inside: Vec<&Word> = words
        .iter()
        .filter(|w| w.bbox.covered_by(region) >= 0.5 && !w.text.trim().is_empty())
        .collect();
    if inside.len() < 4 {
        return None;
    }
    let mut hs: Vec<f32> = inside.iter().map(|w| w.bbox.height()).collect();
    hs.sort_by(f32::total_cmp);
    let line_h = (hs[hs.len() / 2] / px_to_pt).max(6.0);

    // Work on the region plus a margin, so the outer border is inside.
    let pad = line_h;
    let cx0 = ((region.x0 / px_to_pt - pad).max(0.0)) as usize;
    let cy0 = ((region.y0 / px_to_pt - pad).max(0.0)) as usize;
    let cx1 = ((region.x1 / px_to_pt + pad).max(0.0) as usize).min(img.width);
    let cy1 = ((region.y1 / px_to_pt + pad).max(0.0) as usize).min(img.height);
    if cx1 <= cx0 + 8 || cy1 <= cy0 + 8 {
        return None;
    }
    let (w, h) = (cx1 - cx0, cy1 - cy0);
    let dark = dark_pixels(img, cx0, cy0, w, h, line_h);
    let lines = grid_lines(&dark, w, h, line_h);
    let (label, areas) = closed_areas(&lines, w, h);

    let min_side = 0.6 * line_h;
    let usable: Vec<bool> = areas
        .iter()
        .map(|a| {
            let (aw, ah) = ((a.x1 - a.x0) as f32, (a.y1 - a.y0) as f32);
            aw >= min_side && ah >= min_side && a.size as f32 >= 0.5 * aw * ah
        })
        .collect();

    // Each word goes to the cell under its centre (or just beside it, when the
    // centre falls on a line).
    let area_at = |x: f32, y: f32| -> Option<usize> {
        let (px, py) = (x / px_to_pt - cx0 as f32, y / px_to_pt - cy0 as f32);
        let r = line_h * 0.3;
        [(0.0, 0.0), (0.0, -r), (0.0, r), (-r, 0.0), (r, 0.0)]
            .iter()
            .filter_map(|(dx, dy)| {
                let (x, y) = (px + dx, py + dy);
                if x < 0.0 || y < 0.0 || x as usize >= w || y as usize >= h {
                    return None;
                }
                let l = label[y as usize * w + x as usize];
                (l > 0 && usable[l as usize - 1]).then(|| l as usize - 1)
            })
            .next()
    };
    let mut held: Vec<Vec<Word>> = vec![Vec::new(); areas.len()];
    let mut n_held = 0;
    for word in &inside {
        let (x, y) = word.bbox.center();
        if let Some(a) = area_at(x, y) {
            held[a].push((*word).clone());
            n_held += 1;
        }
    }
    if (n_held as f32) < MIN_WORDS_IN_CELLS * inside.len() as f32 {
        return None;
    }

    // Bands: areas side by side. Levelled when the rows slope.
    let slope = row_slope(&inside.iter().map(|w| (*w).clone()).collect::<Vec<_>>());
    let mid = w as f32 / 2.0;
    let mut boxes: Vec<CellBox> = areas
        .iter()
        .zip(held)
        .filter(|(_, ws)| !ws.is_empty())
        .map(|(a, words)| {
            let dy = ((a.x0 + a.x1) as f32 / 2.0 - mid) * slope;
            // The slope adds its rise to the box's height.
            let lean = ((a.x1 - a.x0) as f32 * slope).abs() / 2.0;
            let lean = lean.min((a.y1 - a.y0) as f32 * 0.4);
            CellBox {
                x0: a.x0 as f32,
                y0: a.y0 as f32 - dy + lean,
                x1: a.x1 as f32,
                y1: a.y1 as f32 - dy - lean,
                lines: text_lines(&words, slope),
                words,
            }
        })
        .collect();
    if boxes.len() < 3 {
        return None;
    }
    boxes.sort_by(|a, b| a.y0.total_cmp(&b.y0));
    let mut bands: Vec<Vec<CellBox>> = Vec::new();
    let mut bottom = f32::MIN;
    for b in boxes {
        match bands.last_mut() {
            Some(band) if b.y0 < bottom - 0.4 * line_h.min(b.y1 - b.y0) => {
                bottom = bottom.max(b.y1);
                band.push(b);
            }
            _ => {
                bottom = b.y1;
                bands.push(vec![b]);
            }
        }
    }

    // Neighbouring bands of the same kind are read together.
    let mut cells: Vec<Cell> = Vec::new();
    let mut next_row = 0;
    let mut has_columns = false;
    let mut i = 0;
    while i < bands.len() {
        let kind = kind_of(&bands[i], line_h * px_to_pt);
        let mut group = std::mem::take(&mut bands[i]);
        i += 1;
        while kind != Kind::Boxes
            && kind != Kind::Title
            && i < bands.len()
            && kind_of(&bands[i], line_h * px_to_pt) == kind
        {
            group.append(&mut bands[i]);
            i += 1;
        }
        has_columns |= matches!(kind, Kind::Grid | Kind::Open);
        let mut part = match kind {
            Kind::Grid => grid_cells(group, line_h),
            Kind::Open => open_cells(&group, region, slope),
            Kind::Boxes | Kind::Title => {
                group.sort_by(|a, b| a.x0.total_cmp(&b.x0));
                line_cells(&group)
            }
        };
        let rows = part.iter().map(|c| c.row + c.rowspan).max().unwrap_or(0);
        for c in part.iter_mut() {
            c.row += next_row;
        }
        next_row += rows;
        cells.append(&mut part);
    }
    let cols = cells.iter().map(|c| c.col + c.colspan).max()?;
    // Framed running text (terms and conditions) is not a table.
    if !has_columns || cols < 2 || next_row < 2 || cells.len() < 4 {
        return None;
    }
    let bottom = cells.iter().map(|c| c.bbox.y1).fold(0.0, f32::max);
    Some(Table {
        rows: next_row,
        cols,
        cells,
        open_at_bottom: page_height > 0.0 && bottom > page_height * 0.9,
    })
}

/// A closed area with its words, in levelled pixels.
struct CellBox {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    lines: Vec<Vec<Word>>,
    words: Vec<Word>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Cells with a few lines of text each.
    Grid,
    /// Side-by-side boxes of many lines (addresses): read one at a time.
    Boxes,
    /// One wide area whose columns have no lines.
    Open,
    /// One area with a single phrase.
    Title,
}

fn kind_of(band: &[CellBox], line_pt: f32) -> Kind {
    if let [only] = band {
        let gaps = only.lines.iter().any(|l| {
            l.windows(2)
                .any(|p| p[1].bbox.x0 - p[0].bbox.x1 > 1.2 * line_pt)
        });
        return if gaps { Kind::Open } else { Kind::Title };
    }
    if band.iter().all(|b| b.lines.len() <= MAX_CELL_LINES) {
        return Kind::Grid;
    }
    // Item columns without row lines: the same rows run through every column.
    let words: Vec<&[Word]> = band.iter().map(|b| b.words.as_slice()).collect();
    if rows_of_lines(&words).iter().any(|c| c.len() > 1) {
        Kind::Grid
    } else {
        Kind::Boxes
    }
}

/// Words in reading lines, levelled by `slope`.
fn text_lines(words: &[Word], slope: f32) -> Vec<Vec<Word>> {
    let mid = BBox::union_all(words.iter().map(|w| &w.bbox)).map_or(0.0, |b| b.center().0);
    let shift = |w: &Word, sign: f32| {
        let dy = (w.bbox.center().0 - mid) * slope * sign;
        BBox::new(w.bbox.x0, w.bbox.y0 + dy, w.bbox.x1, w.bbox.y1 + dy)
    };
    let level: Vec<Word> = words
        .iter()
        .map(|w| Word {
            bbox: shift(w, -1.0),
            ..w.clone()
        })
        .collect();
    dx_pagemap::group_lines(level)
        .into_iter()
        .map(|l| {
            l.words
                .into_iter()
                .map(|w| Word {
                    bbox: shift(&w, 1.0),
                    ..w
                })
                .collect()
        })
        .collect()
}

fn joined(words: impl Iterator<Item = Word>) -> (String, BBox) {
    let words: Vec<Word> = words.collect();
    let text = words
        .iter()
        .map(|w| w.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    (
        text,
        BBox::union_all(words.iter().map(|w| &w.bbox)).unwrap_or_default(),
    )
}

fn plain_cell(row: u32, col: u32, text: String, bbox: BBox) -> Cell {
    Cell {
        id: String::new(),
        row,
        col,
        rowspan: 1,
        colspan: 1,
        text,
        bbox,
        header: false,
    }
}

/// One row per text line, box after box.
fn line_cells(group: &[CellBox]) -> Vec<Cell> {
    group
        .iter()
        .flat_map(|b| b.lines.iter())
        .enumerate()
        .map(|(r, l)| {
            let (text, bbox) = joined(l.iter().cloned());
            plain_cell(r as u32, 0, text, bbox)
        })
        .collect()
}

/// Columns without lines: found from the gaps between words.
fn open_cells(group: &[CellBox], region: &BBox, slope: f32) -> Vec<Cell> {
    let words: Vec<Word> = group.iter().flat_map(|b| b.words.iter().cloned()).collect();
    match crate::grid_with_slope(&words, region, 0.0, &Default::default(), slope) {
        Some(t) => t.cells,
        None => line_cells(group),
    }
}

/// Cells in rows and columns from their printed edges.
fn grid_cells(group: Vec<CellBox>, line_h: f32) -> Vec<Cell> {
    let low = group.iter().map(|b| b.y1 - b.y0).fold(f32::MAX, f32::min);
    let xs = edges(group.iter().flat_map(|b| [b.x0, b.x1]), 0.5 * line_h);
    let ys = edges(
        group.iter().flat_map(|b| [b.y0, b.y1]),
        (0.5 * line_h).min(0.45 * low),
    );
    let mut placed: Vec<Placed> = group
        .into_iter()
        .map(|b| {
            let (c0, c1) = (nearest(&xs, b.x0), nearest(&xs, b.x1));
            let (r0, r1) = (nearest(&ys, b.y0), nearest(&ys, b.y1));
            Placed {
                row: r0,
                col: c0,
                rowspan: r1.saturating_sub(r0).max(1),
                colspan: c1.saturating_sub(c0).max(1),
                words: b.words,
            }
        })
        .collect();
    placed.sort_by_key(|p| (p.row, p.col));
    to_cells(placed)
}

struct Placed {
    row: usize,
    col: usize,
    rowspan: usize,
    colspan: usize,
    words: Vec<Word>,
}

/// Numbers rows and columns without gaps, splits printed rows that hold
/// several item lines, and drops cells without text.
fn to_cells(placed: Vec<Placed>) -> Vec<Cell> {
    // Columns and rows that hold text, in order.
    let index = |v: Vec<usize>| {
        let mut v = v;
        v.sort_unstable();
        v.dedup();
        v
    };
    let with_text: Vec<&Placed> = placed.iter().filter(|p| !p.words.is_empty()).collect();
    let cols = index(with_text.iter().map(|p| p.col).collect());
    let rows = index(with_text.iter().map(|p| p.row).collect());
    let mut cells = Vec::new();
    let mut out_row = 0u32;
    // First output row of each printed row.
    let mut starts = Vec::new();
    let mut parts: Vec<Vec<Vec<Vec<Word>>>> = Vec::new();
    for r in &rows {
        let in_row: Vec<&Placed> = with_text.iter().copied().filter(|p| p.row == *r).collect();
        let single = in_row.iter().all(|p| p.rowspan == 1) || rows.len() <= 2;
        let split = if single {
            rows_of_lines(
                &in_row
                    .iter()
                    .map(|p| p.words.as_slice())
                    .collect::<Vec<_>>(),
            )
        } else {
            in_row.iter().map(|p| vec![p.words.clone()]).collect()
        };
        let n = split.iter().map(Vec::len).max().unwrap_or(1) as u32;
        starts.push(out_row);
        out_row += n;
        parts.push(split);
    }
    let end_of = |row: usize| {
        let i = rows.partition_point(|r| *r < row);
        starts.get(i).copied().unwrap_or(out_row)
    };
    for (ri, r) in rows.iter().enumerate() {
        let in_row = with_text.iter().filter(|p| p.row == *r);
        for (p, pieces) in in_row.zip(&parts[ri]) {
            let col = cols.partition_point(|c| *c < p.col) as u32;
            let col_end = cols.partition_point(|c| *c < p.col + p.colspan) as u32;
            for (k, ws) in pieces.iter().enumerate() {
                if ws.is_empty() {
                    continue;
                }
                let row = starts[ri] + k as u32;
                let text = dx_pagemap::group_lines(ws.clone())
                    .iter()
                    .flat_map(|l| l.words.iter().map(|w| w.text.as_str()))
                    .collect::<Vec<_>>()
                    .join(" ");
                cells.push(Cell {
                    id: String::new(),
                    row,
                    col,
                    rowspan: if pieces.len() > 1 {
                        1
                    } else {
                        end_of(p.row + p.rowspan).saturating_sub(row).max(1)
                    },
                    colspan: (col_end - col).max(1),
                    text,
                    bbox: BBox::union_all(ws.iter().map(|w| &w.bbox)).unwrap_or_default(),
                    header: false,
                });
            }
        }
    }
    let digits = |c: &Cell| c.text.chars().filter(char::is_ascii_digit).count();
    let first: Vec<&Cell> = cells.iter().filter(|c| c.row == 0).collect();
    let header = first.len() >= 2 && first.iter().all(|c| digits(c) * 3 <= c.text.len());
    for c in cells.iter_mut().filter(|c| c.row == 0) {
        c.header = header;
    }
    cells
}

/// Pixels clearly darker than their surroundings (uneven light in photos
/// rules out one threshold for the page).
fn dark_pixels(img: Gray, x0: usize, y0: usize, w: usize, h: usize, line_h: f32) -> Vec<bool> {
    let mut sum = vec![0u32; (w + 1) * (h + 1)];
    for y in 0..h {
        let mut row = 0u32;
        for x in 0..w {
            row += img.data[(y0 + y) * img.width + x0 + x] as u32;
            sum[(y + 1) * (w + 1) + x + 1] = sum[y * (w + 1) + x + 1] + row;
        }
    }
    let r = (line_h * 0.8).ceil() as usize;
    let mut out = vec![false; w * h];
    for y in 0..h {
        let (a, b) = (y.saturating_sub(r), (y + r + 1).min(h));
        for x in 0..w {
            let (c, d) = (x.saturating_sub(r), (x + r + 1).min(w));
            let s = sum[b * (w + 1) + d] + sum[a * (w + 1) + c]
                - sum[a * (w + 1) + d]
                - sum[b * (w + 1) + c];
            let mean = s as f32 / ((b - a) * (d - c)) as f32;
            out[y * w + x] = (img.data[(y0 + y) * img.width + x0 + x] as f32) < mean * 0.88;
        }
    }
    out
}

/// Marks long horizontal and vertical lines, with small breaks bridged.
fn grid_lines(dark: &[bool], w: usize, h: usize, line_h: f32) -> Vec<bool> {
    let mut out = vec![false; w * h];
    let thick = (line_h * 0.35).max(3.0) as usize;
    let gap = (line_h * 0.6) as usize;
    // Letters reach about 0.8 of a line height, words are not solid.
    trace(
        dark,
        w,
        h,
        1,
        w,
        (line_h * 3.0) as usize,
        thick,
        gap,
        &mut out,
    );
    trace(
        dark,
        h,
        w,
        w,
        1,
        (line_h * 1.4) as usize,
        thick,
        gap,
        &mut out,
    );
    out
}

/// Follows lines along one axis. `len`/`across` are the sizes along and
/// across it, `step`/`side` the index steps. A line may drift one pixel
/// sideways per pixel forward, so bent and tilted lines are followed.
#[allow(clippy::too_many_arguments)]
fn trace(
    dark: &[bool],
    len: usize,
    across: usize,
    step: usize,
    side: usize,
    min_len: usize,
    thick: usize,
    gap: usize,
    out: &mut [bool],
) {
    // Dark pixels that are thin across the line's direction.
    let mut thin = vec![false; dark.len()];
    for a in 0..len {
        let mut b = 0;
        while b < across {
            if !dark[a * step + b * side] {
                b += 1;
                continue;
            }
            let st = b;
            while b < across && dark[a * step + b * side] {
                b += 1;
            }
            if b - st <= thick {
                thin[a * step + (st + b) / 2 * side] = true;
            }
        }
    }
    let mut used = vec![false; dark.len()];
    let mut path: Vec<usize> = Vec::new();
    for a in 0..len {
        for b in 0..across {
            let i = a * step + b * side;
            if !thin[i] || used[i] {
                continue;
            }
            path.clear();
            path.push(b);
            let (mut pos, mut at, mut hits, mut end) = (a, b, 1usize, a);
            let mut bends = 0usize;
            while pos + 1 < len && pos - end <= gap {
                pos += 1;
                let reach = 1 + (pos - end) / 4;
                let found = (0..=reach).find_map(|d| {
                    [at.checked_sub(d), Some(at + d)]
                        .into_iter()
                        .flatten()
                        .find(|&n| n < across && thin[pos * step + n * side])
                });
                if let Some(n) = found {
                    bends += usize::from(n != at);
                    at = n;
                    end = pos;
                    hits += 1;
                }
                path.push(at);
            }
            let run = end - a + 1;
            for (k, &n) in path.iter().enumerate().take(run) {
                used[(a + k) * step + n * side] = true;
            }
            // Printed lines hardly wander; joined letters do.
            if run >= min_len && hits * 10 >= run * 8 && bends * 5 <= run {
                // Two pixels wide, and a little past both ends to close
                // corners; an end near the region's edge goes on to it, since
                // photos often cut off the outer border.
                let near = 3 * gap;
                let before = if a <= near { a } else { gap / 2 };
                let after = if len - end <= near {
                    len - end
                } else {
                    gap / 2
                };
                for k in 0..run + before + after {
                    let Some(p) = (a + k).checked_sub(before).filter(|p| *p < len) else {
                        continue;
                    };
                    let n = path[k.saturating_sub(before).min(run - 1)];
                    for n in [n, n + 1] {
                        if n < across {
                            out[p * step + n * side] = true;
                        }
                    }
                }
            }
        }
    }
}

struct Area {
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
    size: usize,
}

/// Connected areas between the lines. Labels start at 1; 0 is a line.
fn closed_areas(lines: &[bool], w: usize, h: usize) -> (Vec<u32>, Vec<Area>) {
    let mut label = vec![0u32; w * h];
    let mut areas = Vec::new();
    let mut stack = Vec::new();
    for s in 0..w * h {
        if lines[s] || label[s] != 0 {
            continue;
        }
        let id = areas.len() as u32 + 1;
        let mut a = Area {
            x0: w,
            y0: h,
            x1: 0,
            y1: 0,
            size: 0,
        };
        label[s] = id;
        stack.push(s);
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            a.x0 = a.x0.min(x);
            a.y0 = a.y0.min(y);
            a.x1 = a.x1.max(x + 1);
            a.y1 = a.y1.max(y + 1);
            a.size += 1;
            let mut visit = |j: usize| {
                if !lines[j] && label[j] == 0 {
                    label[j] = id;
                    stack.push(j);
                }
            };
            if x > 0 {
                visit(i - 1);
            }
            if x + 1 < w {
                visit(i + 1);
            }
            if y > 0 {
                visit(i - w);
            }
            if y + 1 < h {
                visit(i + w);
            }
        }
        areas.push(a);
    }
    (label, areas)
}

/// Groups nearby edge positions into grid lines.
fn edges(v: impl Iterator<Item = f32>, tol: f32) -> Vec<f32> {
    let mut v: Vec<f32> = v.collect();
    v.sort_by(f32::total_cmp);
    let mut out: Vec<(f32, usize, f32)> = Vec::new();
    for x in v {
        match out.last_mut() {
            Some((sum, n, last)) if x - *last <= tol && x - *sum / *n as f32 <= 2.0 * tol => {
                *sum += x;
                *n += 1;
                *last = x;
            }
            _ => out.push((x, 1, x)),
        }
    }
    out.into_iter().map(|(s, n, _)| s / n as f32).collect()
}

fn nearest(v: &[f32], x: f32) -> usize {
    (0..v.len())
        .min_by(|&a, &b| (v[a] - x).abs().total_cmp(&(v[b] - x).abs()))
        .unwrap_or(0)
}
