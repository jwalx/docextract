use dx_contracts::BBox;

/// Reading order by recursive XY-cut.
///
/// At each level the boxes are split at the widest empty band, horizontal or
/// vertical (gaps are compared relative to the group's extent, horizontal cuts
/// winning ties so full-width titles split first). Groups are read top to
/// bottom and left to right. Returns indices into `boxes`.
pub fn xy_cut_order(boxes: &[BBox]) -> Vec<usize> {
    let idx: Vec<usize> = (0..boxes.len()).collect();
    let mut out = Vec::with_capacity(boxes.len());
    cut(boxes, idx, &mut out, 0);
    out
}

fn cut(boxes: &[BBox], mut idx: Vec<usize>, out: &mut Vec<usize>, depth: usize) {
    if idx.len() <= 1 || depth > 64 {
        idx.sort_by(|&a, &b| {
            boxes[a]
                .y0
                .total_cmp(&boxes[b].y0)
                .then(boxes[a].x0.total_cmp(&boxes[b].x0))
        });
        out.extend(idx);
        return;
    }
    let ext = BBox::union_all(idx.iter().map(|&i| &boxes[i])).unwrap_or_default();
    let h = best_gap(boxes, &idx, |b| (b.y0, b.y1));
    let v = best_gap(boxes, &idx, |b| (b.x0, b.x1));
    let hn = h.map(|(_, g)| g / ext.height().max(1.0));
    let vn = v.map(|(_, g)| g / ext.width().max(1.0));
    let horizontal = match (hn, vn) {
        (Some(a), Some(b)) => a * 1.5 >= b,
        (Some(_), None) => true,
        (None, Some(_)) => false,
        (None, None) => {
            idx.sort_by(|&a, &b| {
                boxes[a]
                    .y0
                    .total_cmp(&boxes[b].y0)
                    .then(boxes[a].x0.total_cmp(&boxes[b].x0))
            });
            out.extend(idx);
            return;
        }
    };
    let (at, _) = if horizontal {
        h.expect("checked")
    } else {
        v.expect("checked")
    };
    let (first, second): (Vec<usize>, Vec<usize>) = idx.into_iter().partition(|&i| {
        let (lo, hi) = if horizontal {
            (boxes[i].y0, boxes[i].y1)
        } else {
            (boxes[i].x0, boxes[i].x1)
        };
        (lo + hi) / 2.0 < at
    });
    cut(boxes, first, out, depth + 1);
    cut(boxes, second, out, depth + 1);
}

/// Widest empty band along one axis: (position of the cut, gap size).
fn best_gap(
    boxes: &[BBox],
    idx: &[usize],
    span: impl Fn(&BBox) -> (f32, f32),
) -> Option<(f32, f32)> {
    let mut spans: Vec<(f32, f32)> = idx.iter().map(|&i| span(&boxes[i])).collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut best: Option<(f32, f32)> = None;
    let mut reach = spans[0].1;
    for s in &spans[1..] {
        if s.0 > reach {
            let gap = s.0 - reach;
            if best.is_none_or(|(_, g)| gap > g) {
                best = Some(((s.0 + reach) / 2.0, gap));
            }
        }
        reach = reach.max(s.1);
    }
    best
}
