//! Split: find where one document ends and the next begins in a multi-page
//! file (a scanned stack of invoices, a loan pack).
//!
//! Between each pair of pages a boundary score is computed from independent
//! cues: page numbering restarting (`Page 1 of 3`), the document identifier
//! changing, the text drifting apart (embedding similarity), and the new page
//! looking like a first page (a title block at the top). Clear cases are
//! decided by the score; unclear ones are asked of the LLM.

use dx_contracts::*;
use dx_embed::{TextEmbedder, cosine};
use dx_llm::{ChatModel, ChatRequest, Message, parse_json_reply};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::{Arc, LazyLock};

static PAGE_OF: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bpage\s*(\d{1,3})\s*(?:of|/)\s*(\d{1,3})\b|\b(\d{1,3})\s*/\s*(\d{1,3})\b")
        .expect("regex")
});
static IDENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:invoice|inv|bill|order|po|statement|policy|claim|ref|reference|no|number|#)[\s.:#-]*([A-Z0-9][A-Z0-9/-]{3,})").expect("regex")
});
static TITLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^\s*(?:tax\s+)?(?:invoice|receipt|statement|bill of lading|purchase order|credit note|certificate|agreement|contract|application|form)\b").expect("regex")
});

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct SplitConfig {
    /// At or above: boundary. At or below `1 - this`: same document. Between: ask the LLM.
    pub sure: f32,
}

impl Default for SplitConfig {
    fn default() -> Self {
        Self { sure: 0.65 }
    }
}

/// Evidence for one page break.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct BreakScore {
    /// Break between page `after` and `after + 1`.
    pub after: u32,
    pub score: f32,
    pub cues: Vec<String>,
    pub boundary: bool,
    pub asked_llm: bool,
}

/// One page as the splitter sees it.
#[derive(Debug, Clone)]
pub struct SplitPage {
    pub number: u32,
    /// Plain text (line ids removed).
    pub text: String,
}

pub struct Splitter {
    embed: Arc<dyn TextEmbedder>,
    llm: Option<Arc<dyn ChatModel>>,
    cfg: SplitConfig,
}

/// Page numbering printed on a page, e.g. (1, 3) for "Page 1 of 3".
pub fn page_numbering(text: &str) -> Option<(u32, u32)> {
    let c = PAGE_OF.captures(text)?;
    let a = c.get(1).or(c.get(3))?.as_str().parse().ok()?;
    let b = c.get(2).or(c.get(4))?.as_str().parse().ok()?;
    (a >= 1 && a <= b && b <= 500).then_some((a, b))
}

/// Document identifiers printed near labels such as "Invoice No".
pub fn identifiers(text: &str) -> Vec<String> {
    let mut v: Vec<String> = IDENT
        .captures_iter(text)
        .filter_map(|c| c.get(1).map(|m| m.as_str().to_uppercase()))
        .filter(|s| s.chars().any(|c| c.is_ascii_digit()))
        .collect();
    v.sort();
    v.dedup();
    v
}

fn looks_like_first_page(text: &str) -> bool {
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .take(6)
        .any(|l| TITLE.is_match(l))
}

impl Splitter {
    pub fn new(
        embed: Arc<dyn TextEmbedder>,
        llm: Option<Arc<dyn ChatModel>>,
        cfg: SplitConfig,
    ) -> Self {
        Self { embed, llm, cfg }
    }

    /// Splits pages into segments.
    pub async fn split(
        &self,
        pages: &[SplitPage],
        ctx: &StageCtx,
    ) -> StageResult<(Vec<Segment>, Vec<BreakScore>)> {
        if pages.len() <= 1 {
            return Ok((
                vec![Segment {
                    pages: pages.iter().map(|p| p.number).collect(),
                    classification: None,
                }],
                vec![],
            ));
        }
        let texts: Vec<String> = pages
            .iter()
            .map(|p| p.text.chars().take(3000).collect())
            .collect();
        let vecs = self.embed.embed(&texts, ctx).await?;
        let mut breaks = Vec::new();
        for i in 0..pages.len() - 1 {
            let (a, b) = (&pages[i], &pages[i + 1]);
            let mut score = 0.0f32;
            let mut cues = Vec::new();
            match (page_numbering(&a.text), page_numbering(&b.text)) {
                (Some((x, n)), Some((y, _))) if y == x + 1 && x < n => {
                    score -= 0.6;
                    cues.push(format!("numbering continues ({x} to {y})"));
                }
                (_, Some((1, _))) => {
                    score += 0.5;
                    cues.push("numbering restarts at 1".into());
                }
                (Some((x, n)), _) if x == n => {
                    score += 0.3;
                    cues.push(format!("previous page was the last of {n}"));
                }
                _ => {}
            }
            let (ia, ib) = (identifiers(&a.text), identifiers(&b.text));
            if !ia.is_empty() && !ib.is_empty() {
                if ia.iter().any(|x| ib.contains(x)) {
                    score -= 0.4;
                    cues.push("same document number".into());
                } else {
                    score += 0.4;
                    cues.push("different document number".into());
                }
            }
            let sim = cosine(&vecs[i], &vecs[i + 1]);
            if sim < 0.25 {
                score += 0.25;
                cues.push(format!("text differs (similarity {sim:.2})"));
            } else if sim > 0.6 {
                score -= 0.15;
            }
            if looks_like_first_page(&b.text) {
                score += 0.3;
                cues.push("title block at the top".into());
            }
            let p = 1.0 / (1.0 + (-4.0 * score).exp());
            let mut br = BreakScore {
                after: a.number,
                score: p,
                cues,
                boundary: p >= self.cfg.sure,
                asked_llm: false,
            };
            if p > 1.0 - self.cfg.sure && p < self.cfg.sure {
                if let Some(llm) = &self.llm {
                    br.boundary = self
                        .ask(llm.as_ref(), &a.text, &b.text, ctx)
                        .await
                        .unwrap_or(p >= 0.5);
                    br.asked_llm = true;
                } else {
                    br.boundary = p >= 0.5;
                }
            }
            breaks.push(br);
        }
        let mut segments = vec![Segment {
            pages: vec![pages[0].number],
            classification: None,
        }];
        for (i, br) in breaks.iter().enumerate() {
            if br.boundary {
                segments.push(Segment {
                    pages: vec![],
                    classification: None,
                });
            }
            segments
                .last_mut()
                .expect("non-empty")
                .pages
                .push(pages[i + 1].number);
        }
        Ok((segments, breaks))
    }

    async fn ask(
        &self,
        llm: &dyn ChatModel,
        a: &str,
        b: &str,
        ctx: &StageCtx,
    ) -> StageResult<bool> {
        let tail: String = a
            .chars()
            .rev()
            .take(1500)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        let head: String = b.chars().take(1500).collect();
        let req = ChatRequest::new(
            "split",
            vec![
                Message::system("Two consecutive scanned pages are shown. Decide whether the second page starts a new, separate document."),
                Message::user(format!("End of page A:\n{tail}\n\nStart of page B:\n{head}")),
            ],
        )
        .with_schema(json!({"type": "object", "properties": {"new_document": {"type": "boolean"}}, "required": ["new_document"], "additionalProperties": false}))
        .with_max_tokens(20);
        let r = llm.chat(req, ctx).await?;
        Ok(parse_json_reply(&r.content)?["new_document"]
            .as_bool()
            .unwrap_or(false))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dx_embed::HashingEmbedder;

    fn p(n: u32, t: &str) -> SplitPage {
        SplitPage {
            number: n,
            text: t.into(),
        }
    }

    #[test]
    fn cues() {
        assert_eq!(page_numbering("Page 2 of 3"), Some((2, 3)));
        assert_eq!(page_numbering("footer 1/4"), Some((1, 4)));
        assert_eq!(page_numbering("ratio 5/3"), None);
        assert_eq!(
            identifiers("Invoice No: INV-2024-001 and PO# 77812"),
            vec!["77812".to_string(), "INV-2024-001".to_string()]
        );
    }

    #[tokio::test]
    async fn splits_a_stack_of_invoices() {
        let s = Splitter::new(
            Arc::new(HashingEmbedder::default()),
            None,
            SplitConfig::default(),
        );
        let pages = vec![
            p(
                1,
                "TAX INVOICE\nInvoice No: INV-001\nBolts and nuts\nPage 1 of 2",
            ),
            p(
                2,
                "Invoice No: INV-001 continued\nWashers\nTotal 120\nPage 2 of 2",
            ),
            p(3, "TAX INVOICE\nInvoice No: INV-002\nPaint\nPage 1 of 1"),
            p(
                4,
                "BILL OF LADING\nShipper Acme\nConsignee Beta\nVessel MSC Anna",
            ),
        ];
        let (segs, breaks) = s.split(&pages, &StageCtx::new("t")).await.unwrap();
        let groups: Vec<Vec<u32>> = segs.into_iter().map(|s| s.pages).collect();
        assert_eq!(groups, vec![vec![1, 2], vec![3], vec![4]], "{breaks:#?}");
    }
}
