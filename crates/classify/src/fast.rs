//! A fast first-pass page classifier that needs no model download.
//!
//! Pages become sparse TF-IDF vectors of words and word pairs (hashed), and
//! a page is labelled by its nearest labelled examples: the catalog's own
//! type profiles plus pages you have labelled (for example the dataset's dev
//! split). It runs in well under a millisecond per page on one core. Each
//! example also records whether it was the first page of its document, so
//! the same scores tell where a new document starts inside a merged PDF.
//!
//! It is a first pass: when it is unsure (low similarity, or two types
//! close together) the LLM decides, as before.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

const BUCKETS: u32 = 1 << 20;

/// A labelled page for training.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Example {
    pub label: String,
    /// First page of its document.
    pub first: bool,
    pub text: String,
    /// Examples that share a group (the same document in several scans) are
    /// skipped together when scoring leave-one-out.
    #[serde(default)]
    pub group: String,
}

/// Sparse, L2-normalised vector: sorted (bucket, weight).
type Sparse = Vec<(u32, f32)>;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Stored {
    label: String,
    first: bool,
    group: String,
    vec: Sparse,
}

/// The trained classifier. Serialises to JSON.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct FastClassifier {
    idf: HashMap<u32, f32>,
    default_idf: f32,
    examples: Vec<Stored>,
}

/// Scores for one page.
#[derive(Debug, Clone, PartialEq)]
pub struct FastPrediction {
    /// Types, best first, with their nearest-example similarity (0..1).
    pub ranked: Vec<(String, f32)>,
    /// Whether the nearest example of the best type was a first page.
    pub first_page: bool,
}

impl FastPrediction {
    pub fn best(&self) -> Option<(&str, f32)> {
        self.ranked.first().map(|(l, s)| (l.as_str(), *s))
    }
    /// Best minus runner-up similarity.
    pub fn margin(&self) -> f32 {
        match self.ranked.as_slice() {
            [a, b, ..] => a.1 - b.1,
            [a] => a.1,
            [] => 0.0,
        }
    }
}

fn fnv(s: &str) -> u32 {
    let mut h: u32 = 0x811c9dc5;
    for b in s.bytes() {
        h ^= b as u32;
        h = h.wrapping_mul(0x01000193);
    }
    h % BUCKETS
}

/// Words of at least two letters, lower-cased; line ids and numbers dropped.
fn words(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw in text.split(|c: char| !c.is_alphanumeric()) {
        if raw.chars().count() < 2 || raw.chars().any(|c| c.is_ascii_digit()) {
            continue;
        }
        out.push(raw.to_lowercase());
    }
    out
}

fn counts(text: &str) -> HashMap<u32, f32> {
    let w = words(text);
    let mut c: HashMap<u32, f32> = HashMap::new();
    for t in &w {
        *c.entry(fnv(t)).or_default() += 1.0;
    }
    for p in w.windows(2) {
        *c.entry(fnv(&format!("{} {}", p[0], p[1]))).or_default() += 1.0;
    }
    c
}

fn dot(a: &Sparse, b: &Sparse) -> f32 {
    let (mut i, mut j, mut s) = (0, 0, 0.0);
    while i < a.len() && j < b.len() {
        match a[i].0.cmp(&b[j].0) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                s += a[i].1 * b[j].1;
                i += 1;
                j += 1;
            }
        }
    }
    s
}

impl FastClassifier {
    /// Trains on labelled pages (and, typically, one profile text per
    /// catalog type, given as first-page examples).
    pub fn train(examples: &[Example]) -> Self {
        let n = examples.len().max(1) as f32;
        let mut df: HashMap<u32, f32> = HashMap::new();
        let docs: Vec<HashMap<u32, f32>> = examples.iter().map(|e| counts(&e.text)).collect();
        for d in &docs {
            for k in d.keys() {
                *df.entry(*k).or_default() += 1.0;
            }
        }
        let idf: HashMap<u32, f32> = df
            .into_iter()
            .map(|(k, v)| (k, ((1.0 + n) / (1.0 + v)).ln() + 1.0))
            .collect();
        let default_idf = ((1.0 + n) / 1.0).ln() + 1.0;
        let mut me = Self {
            idf,
            default_idf,
            examples: Vec::new(),
        };
        me.examples = examples
            .iter()
            .zip(&docs)
            .map(|(e, d)| Stored {
                label: e.label.clone(),
                first: e.first,
                group: e.group.clone(),
                vec: me.weigh(d),
            })
            .collect();
        me
    }

    fn weigh(&self, c: &HashMap<u32, f32>) -> Sparse {
        let mut v: Sparse = c
            .iter()
            .map(|(k, tf)| {
                (
                    *k,
                    (1.0 + tf.ln()) * self.idf.get(k).copied().unwrap_or(self.default_idf),
                )
            })
            .collect();
        let norm = v.iter().map(|(_, w)| w * w).sum::<f32>().sqrt().max(1e-9);
        for x in &mut v {
            x.1 /= norm;
        }
        v.sort_unstable_by_key(|x| x.0);
        v
    }

    pub fn len(&self) -> usize {
        self.examples.len()
    }

    pub fn is_empty(&self) -> bool {
        self.examples.is_empty()
    }

    /// Scores a page. `skip_group` leaves out examples of one group (for
    /// honest scoring on the training data).
    pub fn predict(&self, text: &str, skip_group: Option<&str>) -> FastPrediction {
        let q = self.weigh(&counts(text));
        let mut best: HashMap<&str, (f32, bool)> = HashMap::new();
        for e in &self.examples {
            if skip_group.is_some_and(|g| !g.is_empty() && g == e.group) {
                continue;
            }
            let s = dot(&q, &e.vec);
            let slot = best.entry(e.label.as_str()).or_insert((f32::MIN, false));
            if s > slot.0 {
                *slot = (s, e.first);
            }
        }
        let mut ranked: Vec<(String, f32, bool)> = best
            .into_iter()
            .map(|(l, (s, f))| (l.to_string(), s, f))
            .collect();
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
        let first_page = ranked.first().is_some_and(|r| r.2);
        FastPrediction {
            ranked: ranked.into_iter().map(|(l, s, _)| (l, s)).collect(),
            first_page,
        }
    }

    pub fn to_json(&self) -> serde_json::Result<String> {
        serde_json::to_string(self)
    }

    pub fn from_json(s: &str) -> serde_json::Result<Self> {
        serde_json::from_str(s)
    }
}

/// Splits a run of page predictions into documents: a new document starts
/// where the type changes or where a page reads as a first page.
pub fn segments(pages: &[(String, bool)]) -> Vec<(Vec<u32>, String)> {
    let mut out: Vec<(Vec<u32>, String)> = Vec::new();
    for (i, (label, first)) in pages.iter().enumerate() {
        let n = i as u32 + 1;
        match out.last_mut() {
            Some((ps, l)) if l == label && !first => ps.push(n),
            _ => out.push((vec![n], label.clone())),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ex(label: &str, first: bool, text: &str) -> Example {
        Example {
            label: label.into(),
            first,
            text: text.into(),
            group: String::new(),
        }
    }

    #[test]
    fn nearest_type_wins_and_splits() {
        let m = FastClassifier::train(&[
            ex(
                "invoice",
                true,
                "Invoice number total due bill to payment terms",
            ),
            ex(
                "payslip",
                true,
                "Payslip employee gross pay net pay deductions tax",
            ),
            ex(
                "bank_statement",
                true,
                "Bank statement account opening balance closing balance",
            ),
            ex(
                "bank_statement",
                false,
                "Date description debit credit balance transactions continued",
            ),
        ]);
        let p = m.predict("PAYSLIP for March: gross pay 4,000 net pay 3,100", None);
        assert_eq!(p.best().unwrap().0, "payslip");
        assert!(p.margin() > 0.0);
        let cont = m.predict("date description debit credit balance", None);
        assert_eq!(cont.best().unwrap().0, "bank_statement");
        assert!(!cont.first_page);
        let segs = segments(&[
            ("invoice".into(), true),
            ("bank_statement".into(), true),
            ("bank_statement".into(), false),
            ("bank_statement".into(), true),
        ]);
        assert_eq!(segs.len(), 3);
        assert_eq!(segs[1].0, vec![2, 3]);
        let back = FastClassifier::from_json(&m.to_json().unwrap()).unwrap();
        assert_eq!(
            back.predict("net pay gross pay", None).best().unwrap().0,
            "payslip"
        );
    }
}
