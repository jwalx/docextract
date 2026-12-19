//! The oracle reader: a stand-in for the extraction LLM, for measuring
//! everything except the LLM.
//!
//! For each gold field it finds, in the page text the LLM would receive, the
//! span that best matches the printed value and answers with *that span as
//! read* (so OCR errors count against the result) and the id of its line. A
//! value it cannot find with at least `MIN_SIM` similarity is answered null,
//! as a model reading that text could not do better. The result is an upper
//! bound for the language model given the real rendering, OCR, layout, page
//! model, normalisation, grounding, validation and merge.
//!
//! Like a model, it sees one page at a time: it answers only the fields that
//! the gold places on that page, and it may read a value across up to four
//! consecutive lines of one block (addresses, wrapped descriptions).

use dx_llm::{ChatModel, ChatRequest, ScriptedModel};
use dx_schema::{dotted, set_at};
use serde_json::{Value, json};
use std::sync::Arc;

pub const MIN_SIM: f64 = 0.6;

fn norm(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Best span of `line` (by words) for `target`: (similarity, span text).
fn best_span(line: &str, target: &str) -> (f64, String) {
    let t = norm(target);
    if t.is_empty() {
        return (0.0, String::new());
    }
    let words: Vec<&str> = line.split_whitespace().filter(|w| *w != "|").collect();
    let n = target.split_whitespace().count().max(1);
    let mut best = (0.0, String::new());
    for len in n.saturating_sub(1).max(1)..=n + 1 {
        for w in words.windows(len.min(words.len().max(1))) {
            let span = w.join(" ");
            let s = strsim::normalized_levenshtein(&norm(&span), &t);
            if s > best.0 {
                best = (s, span);
            }
        }
    }
    best
}

/// A scripted model that answers extraction requests from gold `fields`
/// (`{path: {"raw_text": ...}}`) as described above.
pub fn oracle_model(gold_fields: Value) -> Arc<dyn ChatModel> {
    let m = ScriptedModel::new("oracle").with_responder(move |req: &ChatRequest| {
        let text = req.messages.last().map(|m| m.text()).unwrap_or_default();
        let page: Option<u64> = text
            .lines()
            .find_map(|l| l.trim().strip_prefix("# Page ")?.trim().parse().ok());
        let lines: Vec<(String, String)> = text
            .lines()
            .filter_map(|l| {
                let rest = l.strip_prefix('[')?;
                let (id, body) = rest.split_once("] ")?;
                Some((
                    id.to_string(),
                    body.trim_start_matches('#').trim().to_string(),
                ))
            })
            .collect();
        let mut reply = json!({});
        for (ptr, f) in gold_fields.as_object().into_iter().flatten() {
            if let (Some(p), Some(gp)) = (page, f["page"].as_u64())
                && p != gp
            {
                continue;
            }
            let raw = f["raw_text"].as_str().unwrap_or("");
            let mut best = (0.0, String::new(), Vec::<String>::new());
            for (i, (id, body)) in lines.iter().enumerate() {
                let (s, span) = best_span(body, raw);
                if s > best.0 {
                    best = (s, span, vec![id.clone()]);
                }
                // The same value read down a column across following lines
                // (addresses, wrapped text), as a model reading the page would:
                // take one cell of each line while the match improves, allowing
                // one line in between to be skipped.
                if raw.split_whitespace().count() >= 3 {
                    for start in body.split(" | ") {
                        let mut joined = start.to_string();
                        let mut ids = vec![id.clone()];
                        let mut cur = best_span(&joined, raw).0;
                        let mut skipped = 0;
                        for (id2, body2) in lines.iter().skip(i + 1).take(6) {
                            let pick = body2
                                .split(" | ")
                                .map(|c| {
                                    let t = format!("{joined} {c}");
                                    (best_span(&t, raw).0, t)
                                })
                                .max_by(|a, b| a.0.total_cmp(&b.0));
                            match pick {
                                Some((sc, t)) if sc > cur + 0.02 => {
                                    joined = t;
                                    cur = sc;
                                    ids.push(id2.clone());
                                    skipped = 0;
                                }
                                _ if skipped == 0 => skipped += 1,
                                _ => break,
                            }
                        }
                        let (s, span) = best_span(&joined, raw);
                        if s > best.0 + 0.02 {
                            best = (s, span, ids);
                        }
                    }
                }
            }
            let leaf = if best.0 >= MIN_SIM {
                json!({"value": best.1, "src": best.2})
            } else {
                json!({"value": null, "src": []})
            };
            set_at(&mut reply, &dotted(ptr), leaf);
        }
        Some(reply.to_string())
    });
    Arc::new(m)
}

/// Wraps a model and adds the time spent in it to a counter, so a speed
/// report can leave out the stand-in reader's own time.
pub struct Timed {
    pub inner: Arc<dyn ChatModel>,
    pub spent_us: Arc<std::sync::atomic::AtomicU64>,
}

#[dx_contracts::async_trait]
impl ChatModel for Timed {
    fn name(&self) -> &str {
        self.inner.name()
    }
    fn vision(&self) -> bool {
        self.inner.vision()
    }
    async fn chat(
        &self,
        req: ChatRequest,
        ctx: &dx_contracts::StageCtx,
    ) -> dx_contracts::StageResult<dx_llm::ChatResponse> {
        let t = std::time::Instant::now();
        let r = self.inner.chat(req, ctx).await;
        self.spent_us.fetch_add(
            t.elapsed().as_micros() as u64,
            std::sync::atomic::Ordering::Relaxed,
        );
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans_follow_the_text_as_read() {
        assert_eq!(
            best_span("Invoice #: | INV-2O26-12282", "INV-2026-12282").1,
            "INV-2O26-12282"
        );
        assert!(best_span("Total due 120.00", "nothing like it").0 < MIN_SIM);
    }
}
