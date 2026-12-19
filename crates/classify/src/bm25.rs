use std::collections::HashMap;

/// Okapi BM25 over short per-type keyword documents.
#[derive(Debug, Clone, Default)]
pub struct Bm25 {
    docs: Vec<HashMap<String, f32>>,
    lens: Vec<f32>,
    df: HashMap<String, f32>,
    avg: f32,
}

pub fn tokens(s: &str) -> Vec<String> {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() > 1)
        .map(str::to_string)
        .collect()
}

impl Bm25 {
    pub fn new(docs: &[String]) -> Self {
        let mut b = Bm25::default();
        for d in docs {
            let mut tf = HashMap::new();
            let toks = tokens(d);
            for t in &toks {
                *tf.entry(t.clone()).or_insert(0.0) += 1.0;
            }
            for t in tf.keys() {
                *b.df.entry(t.clone()).or_insert(0.0) += 1.0;
            }
            b.lens.push(toks.len() as f32);
            b.docs.push(tf);
        }
        b.avg = b.lens.iter().sum::<f32>() / b.lens.len().max(1) as f32;
        b
    }

    /// Scores every document against a query (page text).
    pub fn scores(&self, query: &str) -> Vec<f32> {
        let (k1, b) = (1.2f32, 0.75f32);
        let n = self.docs.len() as f32;
        let q: std::collections::HashSet<String> = tokens(query).into_iter().collect();
        self.docs
            .iter()
            .zip(&self.lens)
            .map(|(tf, len)| {
                q.iter()
                    .filter_map(|t| {
                        let f = *tf.get(t)?;
                        let df = self.df.get(t).copied().unwrap_or(0.0);
                        let idf = ((n - df + 0.5) / (df + 0.5) + 1.0).ln();
                        Some(
                            idf * f * (k1 + 1.0)
                                / (f + k1 * (1.0 - b + b * len / self.avg.max(1.0))),
                        )
                    })
                    .sum()
            })
            .collect()
    }
}
