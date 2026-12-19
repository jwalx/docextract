//! Field confidence: a weighted blend of independent signals, then penalties,
//! then calibration so that 0.9 means right about nine times in ten.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Signal weights. They sum to 1.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Weights {
    pub grounding: f32,
    pub ocr: f32,
    pub token_prob: f32,
    pub layout: f32,
    pub citation: f32,
}

impl Default for Weights {
    fn default() -> Self {
        Self {
            grounding: 0.40,
            ocr: 0.20,
            token_prob: 0.20,
            layout: 0.10,
            citation: 0.10,
        }
    }
}

/// Inputs for one field.
#[derive(Debug, Clone, Default)]
pub struct Signals {
    pub grounding: f32,
    pub ocr: f32,
    pub token_prob: Option<f32>,
    pub layout: f32,
    pub cited_ok: bool,
    pub failed_rules: u32,
    pub ambiguous: bool,
    pub normalisation_failed: bool,
    pub schema_error: bool,
    /// Two windows or passes disagreed on the value.
    pub disagreement: bool,
}

/// When the backend returns no log-probabilities, this neutral value is used.
pub const NEUTRAL_TOKEN_PROB: f32 = 0.75;
/// Not-found values are capped here so they always go to review when required.
pub const NOT_FOUND_CAP: f32 = 0.3;

/// Raw (uncalibrated) confidence and the signal map for debugging.
pub fn score(s: &Signals, w: &Weights) -> (f32, BTreeMap<String, f32>) {
    let k = if s.cited_ok { 1.0 } else { 0.4 };
    let p = s.token_prob.unwrap_or(NEUTRAL_TOKEN_PROB);
    let mut c = w.grounding * s.grounding
        + w.ocr * s.ocr
        + w.token_prob * p
        + w.layout * s.layout
        + w.citation * k;
    c *= 0.7f32.powi(s.failed_rules as i32);
    if s.ambiguous {
        c *= 0.85;
    }
    if s.disagreement {
        c *= 0.9;
    }
    if s.normalisation_failed {
        c *= 0.5;
    }
    if s.schema_error {
        c *= 0.6;
    }
    let mut m = BTreeMap::new();
    m.insert("grounding".into(), s.grounding);
    m.insert("ocr".into(), s.ocr);
    m.insert("token_prob".into(), p);
    m.insert("layout".into(), s.layout);
    m.insert("citation".into(), k);
    if s.failed_rules > 0 {
        m.insert("failed_rules".into(), s.failed_rules as f32);
    }
    (c.clamp(0.0, 1.0), m)
}

/// Agreement of two independent reads (noisy-OR): both would have to be wrong.
pub fn agree(a: f32, b: f32) -> f32 {
    1.0 - (1.0 - a) * (1.0 - b)
}

/// Monotone piecewise-linear map from raw to calibrated confidence, fitted
/// by isotonic regression on a labelled set (`docextract eval --calibrate`).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Calibrator {
    /// (raw, calibrated) points with increasing raw values. Empty = identity.
    pub points: Vec<(f32, f32)>,
}

impl Calibrator {
    pub fn apply(&self, x: f32) -> f32 {
        let p = &self.points;
        if p.is_empty() {
            return x;
        }
        if x <= p[0].0 {
            return p[0].1;
        }
        for w in p.windows(2) {
            let ((x0, y0), (x1, y1)) = (w[0], w[1]);
            if x <= x1 {
                let t = if x1 > x0 { (x - x0) / (x1 - x0) } else { 1.0 };
                return y0 + t * (y1 - y0);
            }
        }
        p[p.len() - 1].1
    }

    /// Pool-adjacent-violators fit of (score, correct) pairs.
    pub fn fit(mut samples: Vec<(f32, bool)>) -> Self {
        if samples.is_empty() {
            return Self::default();
        }
        samples.sort_by(|a, b| a.0.total_cmp(&b.0));
        // blocks: (sum_y, count, min_x, max_x)
        let mut blocks: Vec<(f32, f32, f32, f32)> = Vec::new();
        for (x, y) in samples {
            blocks.push((if y { 1.0 } else { 0.0 }, 1.0, x, x));
            while blocks.len() > 1 {
                let n = blocks.len();
                let (a, b) = (blocks[n - 2], blocks[n - 1]);
                if a.0 / a.1 > b.0 / b.1 {
                    blocks.pop();
                    blocks[n - 2] = (a.0 + b.0, a.1 + b.1, a.2, b.3);
                } else {
                    break;
                }
            }
        }
        let points = blocks
            .iter()
            .map(|b| (((b.2 + b.3) / 2.0), b.0 / b.1))
            .collect();
        Self { points }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn perfect_signals_score_high_and_penalties_bite() {
        let s = Signals {
            grounding: 1.0,
            ocr: 1.0,
            token_prob: Some(1.0),
            layout: 1.0,
            cited_ok: true,
            ..Default::default()
        };
        let (c, _) = score(&s, &Weights::default());
        assert!((c - 1.0).abs() < 1e-6);
        let (c2, _) = score(
            &Signals {
                failed_rules: 1,
                ..s.clone()
            },
            &Weights::default(),
        );
        assert!((c2 - 0.7).abs() < 1e-6);
        assert!((agree(0.8, 0.8) - 0.96).abs() < 1e-6);
    }

    #[test]
    fn calibrator_is_monotone() {
        let cal = Calibrator::fit(vec![
            (0.2, false),
            (0.3, true),
            (0.4, false),
            (0.8, true),
            (0.9, true),
        ]);
        let mut last = -1.0;
        for i in 0..=10 {
            let y = cal.apply(i as f32 / 10.0);
            assert!(y >= last);
            last = y;
        }
        assert_eq!(Calibrator::default().apply(0.42), 0.42);
    }
}
