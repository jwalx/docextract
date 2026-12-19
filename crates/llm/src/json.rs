use crate::TokenLogprob;
use dx_contracts::{StageError, StageResult};
use serde_json::Value;

/// Parses a model reply as JSON. Grammar-constrained replies are plain JSON;
/// this also tolerates a code fence or text around one object, for servers
/// that ignore `response_format`.
pub fn parse_json_reply(content: &str) -> StageResult<Value> {
    let t = content.trim();
    if let Ok(v) = serde_json::from_str(t) {
        return Ok(v);
    }
    let start = t.find(['{', '[']);
    let end = t.rfind(['}', ']']);
    if let (Some(s), Some(e)) = (start, end) {
        if e > s {
            if let Ok(v) = serde_json::from_str(&t[s..=e]) {
                return Ok(v);
            }
        }
    }
    Err(StageError::InvalidOutput(format!(
        "model reply is not JSON: {}",
        t.chars().take(200).collect::<String>()
    )))
}

/// Mean probability of the tokens that produced `needle` in `content`.
///
/// Token texts are laid end to end to recover character offsets; the tokens
/// overlapping the first occurrence of `needle` are averaged in probability
/// space. Returns `None` when there are no log-probabilities or no match.
pub fn span_probability(content: &str, logprobs: &[TokenLogprob], needle: &str) -> Option<f32> {
    if logprobs.is_empty() || needle.is_empty() {
        return None;
    }
    let at = content.find(needle)?;
    let end = at + needle.len();
    let mut pos = 0usize;
    let mut probs = Vec::new();
    for t in logprobs {
        let (s, e) = (pos, pos + t.token.len());
        pos = e;
        if e > at && s < end {
            probs.push(t.logprob.exp());
        }
        if s >= end {
            break;
        }
    }
    (!probs.is_empty()).then(|| probs.iter().sum::<f32>() / probs.len() as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_fenced_json() {
        let v = parse_json_reply("```json\n{\"a\": 1}\n```").unwrap();
        assert_eq!(v["a"], 1);
        assert!(parse_json_reply("nope").is_err());
    }

    #[test]
    fn span_probability_averages_overlapping_tokens() {
        let content = r#"{"total":"120.00"}"#;
        let toks = ["{\"", "total", "\":\"", "120", ".00", "\"}"]
            .iter()
            .zip([-0.1f32, -0.1, -0.1, -0.5, -0.1, -0.1])
            .map(|(t, l)| TokenLogprob {
                token: t.to_string(),
                logprob: l,
            })
            .collect::<Vec<_>>();
        let p = span_probability(content, &toks, "120.00").unwrap();
        let expect = ((-0.5f32).exp() + (-0.1f32).exp()) / 2.0;
        assert!((p - expect).abs() < 1e-5);
    }
}
