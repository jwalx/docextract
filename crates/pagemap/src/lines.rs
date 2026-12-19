use dx_contracts::{BBox, Line, Word};

/// Words grouped into one visual line, before ids are assigned.
#[derive(Debug, Clone)]
pub struct LineGroup {
    pub words: Vec<Word>,
    pub bbox: BBox,
}

impl LineGroup {
    fn new(w: Word) -> Self {
        LineGroup {
            bbox: w.bbox,
            words: vec![w],
        }
    }

    fn push(&mut self, w: Word) {
        self.bbox = self.bbox.union(&w.bbox);
        self.words.push(w);
    }

    /// Text with ` | ` between parts separated by a wide gap, so a label stays
    /// next to its value and two side-by-side pairs remain distinguishable.
    pub fn text(&self) -> String {
        let h = self.bbox.height().max(1.0);
        let mut out = String::new();
        let mut prev: Option<&Word> = None;
        for w in &self.words {
            if let Some(p) = prev {
                let gap = w.bbox.x0 - p.bbox.x1;
                if gap > h * 2.5 {
                    out.push_str(" | ");
                } else {
                    out.push(' ');
                }
            }
            out.push_str(w.text.trim());
            prev = Some(w);
        }
        out
    }

    /// `Label: value`, or a label and value separated by a wide gap.
    pub fn is_key_value(&self) -> bool {
        let t = self.text();
        if t.contains(" | ") {
            return true;
        }
        match t.find(':') {
            Some(i) => i > 0 && i < 40 && t[i + 1..].trim().chars().any(|c| c.is_alphanumeric()),
            None => false,
        }
    }

    pub fn into_line(self, id: String) -> Line {
        let key_value = self.is_key_value();
        let text = self.text();
        Line {
            id,
            text,
            bbox: self.bbox,
            words: self.words,
            key_value,
        }
    }
}

/// Groups words into visual lines: words whose vertical extents overlap by at
/// least half of the smaller height join the same line; words in a line are
/// ordered left to right. Lines are returned top to bottom.
pub fn group_lines(mut words: Vec<Word>) -> Vec<LineGroup> {
    words.sort_by(|a, b| {
        let (_, ay) = a.bbox.center();
        let (_, by) = b.bbox.center();
        ay.total_cmp(&by).then(a.bbox.x0.total_cmp(&b.bbox.x0))
    });
    let mut lines: Vec<LineGroup> = Vec::new();
    for w in words {
        // Candidate lines: same vertical band, and the word does not overlap an
        // existing word horizontally (which would mean a different column).
        let best = lines
            .iter_mut()
            .rev()
            .take(8)
            .filter(|l| l.bbox.v_overlap(&w.bbox) >= 0.5)
            .filter(|l| {
                !l.words.iter().any(|x| {
                    x.bbox
                        .intersection(&w.bbox)
                        .is_some_and(|i| i.width() > w.bbox.width() * 0.5)
                })
            })
            .max_by(|a, b| {
                a.bbox
                    .v_overlap(&w.bbox)
                    .total_cmp(&b.bbox.v_overlap(&w.bbox))
            });
        match best {
            Some(l) => l.push(w),
            None => lines.push(LineGroup::new(w)),
        }
    }
    for l in lines.iter_mut() {
        l.words.sort_by(|a, b| a.bbox.x0.total_cmp(&b.bbox.x0));
    }
    lines.sort_by(|a, b| {
        a.bbox
            .y0
            .total_cmp(&b.bbox.y0)
            .then(a.bbox.x0.total_cmp(&b.bbox.x0))
    });
    lines
}
