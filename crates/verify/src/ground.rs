//! Grounding: does the value really appear where the model said it did?

use crate::normalize::{DateOrder, collapse, parse_amount, parse_date};
use dx_contracts::{BBox, PageModel};
use serde_json::Value;

/// Where a value was found on the page and how well it matched.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Grounding {
    /// 0..1 match between the value and the text of its source lines.
    pub score: f32,
    pub line_ids: Vec<String>,
    pub block_id: Option<String>,
    pub bbox: Option<BBox>,
    /// Text of the matched lines or cells.
    pub raw_text: Option<String>,
    /// Mean OCR confidence of the matched words (1.0 for native text).
    pub ocr_conf: f32,
    pub layout_score: f32,
    /// The model's own citation matched (as opposed to a page-wide search).
    pub cited_ok: bool,
}

struct Source {
    id: String,
    block: String,
    text: String,
    bbox: BBox,
    conf: f32,
    layout: f32,
    /// Words of a line, for a box around just the value.
    words: Vec<(String, BBox)>,
}

fn sources(page: &PageModel) -> Vec<Source> {
    let mut out = Vec::new();
    for b in &page.blocks {
        for l in &b.lines {
            out.push(Source {
                id: l.id.clone(),
                block: b.id.clone(),
                text: l.text.clone(),
                bbox: l.bbox,
                conf: l.mean_confidence(),
                layout: b.layout_score,
                words: l.words.iter().map(|w| (w.text.clone(), w.bbox)).collect(),
            });
        }
        if let Some(t) = &b.table {
            let conf = if b.lines.is_empty() {
                1.0
            } else {
                b.lines.iter().map(|l| l.mean_confidence()).sum::<f32>() / b.lines.len() as f32
            };
            for c in &t.cells {
                out.push(Source {
                    id: c.id.clone(),
                    block: b.id.clone(),
                    text: c.text.clone(),
                    bbox: c.bbox,
                    conf,
                    layout: b.layout_score,
                    words: Vec::new(),
                });
            }
        }
    }
    out
}

fn squash(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Similarity of a value to a piece of text, 0..1.
pub fn match_score(value: &Value, text: &str, order: DateOrder) -> f32 {
    match value {
        Value::Null => 0.0,
        Value::Number(n) => {
            let x = n.as_f64().unwrap_or(f64::NAN);
            let hit = number_tokens(text).into_iter().any(|t| {
                parse_amount(&t).is_some_and(|(v, _)| {
                    (v - x).abs() < 0.005 || (v.abs() - x.abs()).abs() < 0.005
                })
            });
            if hit {
                1.0
            } else {
                string_score(&x.to_string(), text) * 0.6
            }
        }
        Value::Bool(_) => {
            if text.trim().is_empty() {
                0.0
            } else {
                0.8
            }
        }
        Value::String(s) => {
            if s.len() == 10 && s.as_bytes().get(4) == Some(&b'-') && date_in(s, text, order) {
                return 1.0;
            }
            string_score(s, text)
        }
        Value::Array(a) => {
            if a.is_empty() {
                return 0.0;
            }
            a.iter().map(|v| match_score(v, text, order)).sum::<f32>() / a.len() as f32
        }
        Value::Object(_) => 0.0,
    }
}

fn number_tokens(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for ch in text.chars() {
        if ch.is_ascii_digit() || matches!(ch, '.' | ',' | '\'' | '(' | ')' | '-') {
            cur.push(ch);
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out.into_iter()
        .filter(|t| t.chars().any(|c| c.is_ascii_digit()))
        .collect()
}

fn date_in(iso: &str, text: &str, order: DateOrder) -> bool {
    let words: Vec<&str> = text.split_whitespace().collect();
    for n in 1..=4 {
        for w in words.windows(n) {
            let cand = w.join(" ");
            for o in [order, DateOrder::DayFirst, DateOrder::MonthFirst] {
                if parse_date(&cand, o)
                    .is_some_and(|(d, _)| d.format("%Y-%m-%d").to_string() == iso)
                {
                    return true;
                }
            }
        }
    }
    false
}

fn string_score(value: &str, text: &str) -> f32 {
    let v = squash(value);
    let t = squash(text);
    if v.is_empty() || t.is_empty() {
        return 0.0;
    }
    if t.contains(&v) {
        return 1.0;
    }
    // Best window of similar length (handles OCR slips like 0/O, 1/l).
    let tc: Vec<char> = t.chars().collect();
    let n = v.chars().count();
    if tc.len() <= n {
        return strsim::normalized_levenshtein(&v, &t) as f32;
    }
    let mut best = 0.0f64;
    for w in [n.saturating_sub(1).max(1), n, n + 1] {
        if w > tc.len() {
            continue;
        }
        for i in 0..=tc.len() - w {
            let win: String = tc[i..i + w].iter().collect();
            best = best.max(strsim::normalized_levenshtein(&v, &win));
        }
    }
    best as f32
}

/// The box of the shortest run of words in a line that matches the value as
/// well as the whole line does, so a value that shares its line with a label
/// or another column gets its own box.
fn tight_box(
    words: &[(String, BBox)],
    value: &Value,
    line_score: f32,
    order: DateOrder,
) -> Option<BBox> {
    if words.len() < 2 || line_score <= 0.0 {
        return None;
    }
    let n = words.len().min(64);
    // A value spans about as many words as it has, give or take a label.
    let vwords = match value {
        Value::String(s) => s.split_whitespace().count().max(1),
        _ => 1,
    };
    let max_len = vwords + 3;
    if n <= vwords {
        return None;
    }
    let mut best: Option<(f32, usize, usize, usize)> = None;
    for i in 0..n {
        let mut text = String::new();
        for (j, (w, _)) in words.iter().enumerate().take(n.min(i + max_len)).skip(i) {
            if j > i {
                text.push(' ');
            }
            text.push_str(w);
            let sc = match_score(value, &text, order);
            if sc + 0.02 < line_score {
                continue;
            }
            let len = j - i + 1;
            let better = match best {
                None => true,
                Some((bs, _, _, bl)) => sc > bs + 0.02 || ((sc - bs).abs() <= 0.02 && len < bl),
            };
            if better {
                best = Some((sc, i, j, len));
            }
        }
    }
    let (_, i, j, _) = best?;
    BBox::union_all(words[i..=j].iter().map(|w| &w.1))
}

/// Grounds a value: first against the lines the model cited, then, if those
/// do not hold it, against the whole page.
pub fn ground(page: &PageModel, value: &Value, cited: &[String], order: DateOrder) -> Grounding {
    if value.is_null() {
        return Grounding::default();
    }
    let all = sources(page);
    let pick = |srcs: Vec<&Source>, cited_ok: bool| -> Grounding {
        let text = srcs
            .iter()
            .map(|s| s.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let score = match_score(value, &text, order);
        let bbox = match srcs.as_slice() {
            [one] => tight_box(&one.words, value, score, order).or(Some(one.bbox)),
            _ => BBox::union_all(srcs.iter().map(|s| &s.bbox)),
        };
        Grounding {
            score,
            line_ids: srcs.iter().map(|s| s.id.clone()).collect(),
            block_id: srcs.first().map(|s| s.block.clone()),
            bbox,
            raw_text: Some(collapse(&text)),
            ocr_conf: srcs.iter().map(|s| s.conf).sum::<f32>() / srcs.len().max(1) as f32,
            layout_score: srcs.iter().map(|s| s.layout).sum::<f32>() / srcs.len().max(1) as f32,
            cited_ok,
        }
    };
    let cited_srcs: Vec<&Source> = all.iter().filter(|s| cited.contains(&s.id)).collect();
    let from_cited = if cited_srcs.is_empty() {
        None
    } else {
        Some(pick(cited_srcs, true))
    };
    if let Some(g) = &from_cited
        && g.score >= 0.9
    {
        return g.clone();
    }
    // Page-wide search: best single source.
    let best = all
        .iter()
        .map(|s| (s, match_score(value, &s.text, order)))
        .max_by(|a, b| a.1.total_cmp(&b.1));
    match (from_cited, best) {
        (Some(c), Some((s, sc))) if sc > c.score + 0.05 => pick(vec![s], false),
        (Some(c), _) => c,
        (None, Some((s, sc))) if sc > 0.0 => pick(vec![s], false),
        _ => Grounding::default(),
    }
}
