//! Classification with LLM knowledge, in three steps:
//!
//! 1. **Candidates.** Cheap, independent signals rank the catalog: text
//!    embedding similarity to each type's profile and examples, BM25 over
//!    keywords, a title line that names the type, and (optionally) page-look
//!    similarity. Ranks are fused with
//!    reciprocal rank fusion; the top 5 plus their known look-alikes go on.
//! 2. **Decision.** The LLM reads the page and the candidates' descriptions
//!    and must answer, under a grammar, with one candidate id or `unknown`,
//!    the line ids that prove it, the runner-up and why it is not that.
//! 3. **Fit check.** After extraction, if few of the chosen type's key fields
//!    are found but the runner-up's are, the label is swapped
//!    (see [`apply_fit`]).
//!
//! New types need only a catalog entry, not training; corrections become
//! examples that steer retrieval next time.

mod bm25;
mod catalog;
pub mod fast;

pub use bm25::Bm25;
pub use catalog::{Catalog, DocType};

use dx_contracts::*;
use dx_embed::{ImageEmbedder, TextEmbedder, cosine};
use dx_llm::{ChatModel, ChatRequest, Message, parse_json_reply};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ClassifyConfig {
    pub top_k: usize,
    /// Reciprocal rank fusion constant.
    pub rrf_k: f32,
    /// Skip the LLM when retrieval alone is this sure (quick mode only).
    pub signals_only_margin: f32,
    /// Below this, the label goes to review.
    pub review_below: f32,
    /// Fit below this confirms nothing and may swap to the runner-up.
    pub min_fit: f32,
    /// Characters of page text the LLM sees.
    pub max_chars: usize,
    /// Fast first pass (when a trained model is set): decide without the
    /// LLM when the nearest example is at least this similar...
    pub fast_accept: f32,
    /// ...and at least this far ahead of the next type.
    pub fast_margin: f32,
}

impl Default for ClassifyConfig {
    fn default() -> Self {
        Self {
            top_k: 5,
            rrf_k: 60.0,
            signals_only_margin: 0.5,
            review_below: 0.7,
            min_fit: 0.6,
            max_chars: 6000,
            fast_accept: 0.35,
            fast_margin: 0.08,
        }
    }
}

/// A prepared classifier: catalog plus pre-computed type embeddings.
pub struct Classifier {
    catalog: Catalog,
    text: Arc<dyn TextEmbedder>,
    look: Option<Arc<dyn ImageEmbedder>>,
    llm: Arc<dyn ChatModel>,
    cfg: ClassifyConfig,
    /// Per type: profile vector and example vectors.
    type_vecs: Vec<Vec<Vec<f32>>>,
    /// Per type: thumbnails of examples, if any were registered.
    look_vecs: Vec<Vec<Vec<f32>>>,
    bm25: Bm25,
    fast: Option<fast::FastClassifier>,
}

/// What the classifier sees of a document.
#[derive(Debug, Clone, Default)]
pub struct ClassifyInput {
    /// Page text of the first page or two (with line ids).
    pub text: String,
    /// First page image, for the look signal.
    pub thumbnail: Option<Vec<u8>>,
    pub mode: Mode,
}

impl Classifier {
    pub async fn new(
        catalog: Catalog,
        text: Arc<dyn TextEmbedder>,
        look: Option<Arc<dyn ImageEmbedder>>,
        llm: Arc<dyn ChatModel>,
        cfg: ClassifyConfig,
    ) -> StageResult<Self> {
        let ctx = StageCtx::new("classifier-init");
        let mut type_vecs = Vec::new();
        for t in &catalog.types {
            let mut texts = vec![t.profile()];
            texts.extend(t.examples.iter().cloned());
            type_vecs.push(text.embed(&texts, &ctx).await?);
        }
        let docs: Vec<String> = catalog
            .types
            .iter()
            .map(|t| {
                format!(
                    "{} {} {}",
                    t.name,
                    t.keywords.join(" "),
                    t.key_fields.join(" ").replace('_', " ")
                )
            })
            .collect();
        let bm25 = Bm25::new(&docs);
        let look_vecs = vec![Vec::new(); catalog.types.len()];
        Ok(Self {
            catalog,
            text,
            look,
            llm,
            cfg,
            type_vecs,
            look_vecs,
            bm25,
            fast: None,
        })
    }

    /// Adds the fast first pass (see [`fast`]): confident pages are labelled
    /// without the LLM; unsure ones go to the LLM as before.
    pub fn with_fast(mut self, model: fast::FastClassifier) -> Self {
        self.fast = Some(model);
        self
    }

    /// The fast first pass alone: `Some` when it is sure.
    pub fn fast_decision(&self, text: &str) -> Option<Classification> {
        let model = self.fast.as_ref()?;
        let plain = strip_ids(text);
        let pr = model.predict(&plain, None);
        let (label, sim) = pr.best()?;
        // A title saying it is something else ("pro forma", "quotation").
        let vetoed = self.names_another_kind(label, &plain);
        if sim < self.cfg.fast_accept || pr.margin() < self.cfg.fast_margin || vetoed {
            return None;
        }
        self.catalog.get(label)?;
        Some(Classification {
            label: label.to_string(),
            confidence: (0.8 + pr.margin()).min(0.95),
            method: ClassMethod::Signals,
            evidence: vec![],
            reason: format!(
                "nearest labelled pages are this type (similarity {sim:.2}, {:.2} ahead of the next)",
                pr.margin()
            ),
            runner_up: pr.ranked.get(1).map(|r| r.0.clone()),
            candidates: vec![],
            fit: None,
            needs_review: false,
        })
    }

    /// The page's title area says it is something this type is not ("pro
    /// forma", "quotation"): one of the type's negative keywords in the first
    /// lines, with table bars and headings marks removed so a title split
    /// across cells ("PRO | FORMA") still reads as one.
    fn names_another_kind(&self, label: &str, text: &str) -> bool {
        let head: String = plain_words(text).chars().take(HEAD_CHARS).collect();
        self.catalog.get(label).is_some_and(|t| {
            t.negative_keywords
                .iter()
                .any(|k| head.contains(&k.to_lowercase()))
        })
    }

    /// The page holds at least one of the type's catalog keywords.
    fn has_keyword(&self, label: &str, text: &str) -> bool {
        let words = plain_words(text);
        self.catalog.get(label).is_none_or(|t| {
            t.keywords.is_empty() || t.keywords.iter().any(|k| words.contains(&k.to_lowercase()))
        })
    }

    /// What the fast first pass is sure of for one page: its type, and
    /// whether it reads as a document's first page. `None` when no fast model
    /// is loaded or it is unsure.
    pub fn fast_page(&self, text: &str) -> Option<(String, bool)> {
        let model = self.fast.as_ref()?;
        let plain = strip_ids(text);
        let pr = model.predict(&plain, None);
        let (label, sim) = pr.best()?;
        if sim < self.cfg.fast_accept
            || pr.margin() < self.cfg.fast_margin
            || self.names_another_kind(label, &plain)
        {
            return None;
        }
        self.catalog.get(label)?;
        Some((label.to_string(), pr.first_page))
    }

    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    /// Registers an example thumbnail for the look signal.
    pub fn add_look_example(&mut self, type_id: &str, image: &[u8]) -> StageResult<()> {
        let look = self
            .look
            .as_ref()
            .ok_or_else(|| StageError::Unsupported("no image embedder configured".into()))?;
        let i = self
            .catalog
            .types
            .iter()
            .position(|t| t.id == type_id)
            .ok_or_else(|| StageError::InvalidInput(format!("unknown type {type_id}")))?;
        self.look_vecs[i].push(look.embed_image(image)?);
        Ok(())
    }

    /// Step 1: ranked candidates.
    pub async fn candidates(
        &self,
        input: &ClassifyInput,
        ctx: &StageCtx,
    ) -> StageResult<Vec<Candidate>> {
        let n = self.catalog.types.len();
        if n == 0 {
            return Ok(vec![]);
        }
        let plain = strip_ids(&input.text);
        let q = self
            .text
            .embed(&[plain.chars().take(4000).collect()], ctx)
            .await?
            .remove(0);
        let text_scores: Vec<f32> = self
            .type_vecs
            .iter()
            .map(|vs| vs.iter().map(|v| cosine(&q, v)).fold(f32::MIN, f32::max))
            .collect();
        let lower = plain.to_lowercase();
        let kw_scores: Vec<f32> = self
            .bm25
            .scores(&plain)
            .into_iter()
            .zip(&self.catalog.types)
            .map(|(s, t)| {
                let neg = t
                    .negative_keywords
                    .iter()
                    .filter(|k| lower.contains(&k.to_lowercase()))
                    .count();
                s - 2.0 * neg as f32
            })
            .collect();
        let look_scores: Option<Vec<f32>> = match (&self.look, &input.thumbnail) {
            (Some(l), Some(img)) if self.look_vecs.iter().any(|v| !v.is_empty()) => {
                let q = l.embed_image(img)?;
                Some(
                    self.look_vecs
                        .iter()
                        .map(|vs| vs.iter().map(|v| cosine(&q, v)).fold(f32::MIN, f32::max))
                        .collect(),
                )
            }
            _ => None,
        };
        let titles = title_scores(&self.catalog.types, &plain);
        let hr = ranks(&titles);
        let tr = ranks(&text_scores);
        let kr = ranks(&kw_scores);
        let lr = look_scores.as_ref().map(|s| ranks(s));
        let k = self.cfg.rrf_k;
        let mut c: Vec<Candidate> = (0..n)
            .map(|i| {
                let mut score = 1.0 / (k + tr[i] as f32) + 1.0 / (k + kr[i] as f32);
                // By strength, not only rank: a full title is worth as much as
                // two signals, a passing mention next to nothing.
                score += 2.0 * titles[i] / (k + hr[i] as f32);
                if let Some(lr) = &lr {
                    score += 1.0 / (k + lr[i] as f32);
                }
                Candidate {
                    type_id: self.catalog.types[i].id.clone(),
                    score,
                    text_rank: Some(tr[i]),
                    keyword_rank: Some(kr[i]),
                    look_rank: lr.as_ref().map(|r| r[i]),
                }
            })
            .collect();
        c.sort_by(|a, b| b.score.total_cmp(&a.score));
        Ok(c)
    }

    /// Steps 1 and 2.
    pub async fn classify(
        &self,
        input: &ClassifyInput,
        ctx: &StageCtx,
    ) -> StageResult<Classification> {
        if let Some(c) = self.fast_decision(&input.text) {
            return Ok(c);
        }
        let all = self.candidates(input, ctx).await?;
        if all.is_empty() {
            return Ok(unknown("the catalog is empty", vec![]));
        }
        let mut shortlist: Vec<Candidate> = all.iter().take(self.cfg.top_k).cloned().collect();
        // Always offer the top type's look-alikes.
        if let Some(t) = self.catalog.get(&shortlist[0].type_id) {
            for c in &t.confusable_with {
                if !shortlist.iter().any(|s| &s.type_id == c)
                    && let Some(x) = all.iter().find(|a| &a.type_id == c)
                {
                    shortlist.push(x.clone());
                }
            }
        }

        // Quick mode: skip the LLM when every signal agrees by a wide margin.
        if input.mode == Mode::Quick && shortlist.len() > 1 {
            let top = &shortlist[0];
            let all_first = top.text_rank == Some(1)
                && top.keyword_rank == Some(1)
                && top.look_rank.is_none_or(|r| r == 1);
            let margin = (top.score - shortlist[1].score) / top.score.max(1e-6);
            let has_lookalike_near = self
                .catalog
                .get(&top.type_id)
                .is_some_and(|t| !t.confusable_with.is_empty());
            if all_first && margin >= self.cfg.signals_only_margin * 0.1 && !has_lookalike_near {
                return Ok(Classification {
                    label: top.type_id.clone(),
                    confidence: 0.8,
                    method: ClassMethod::Signals,
                    evidence: vec![],
                    reason: "every retrieval signal ranked this type first".into(),
                    runner_up: Some(shortlist[1].type_id.clone()),
                    candidates: shortlist,
                    fit: None,
                    needs_review: false,
                });
            }
        }
        self.decide(input, shortlist, ctx).await
    }

    async fn decide(
        &self,
        input: &ClassifyInput,
        shortlist: Vec<Candidate>,
        ctx: &StageCtx,
    ) -> StageResult<Classification> {
        let ids: Vec<String> = shortlist.iter().map(|c| c.type_id.clone()).collect();
        let mut options = String::new();
        for id in &ids {
            if let Some(t) = self.catalog.get(id) {
                options.push_str(&format!("- {}: {}. {}", t.id, t.name, t.description));
                if !t.key_fields.is_empty() {
                    options.push_str(&format!(" Usually shows: {}.", t.key_fields.join(", ")));
                }
                if !t.confusable_with.is_empty() {
                    options.push_str(&format!(
                        " Not to be confused with: {}.",
                        t.confusable_with.join(", ")
                    ));
                }
                options.push('\n');
            }
        }
        let mut labels: Vec<Value> = ids.iter().map(|s| json!(s)).collect();
        labels.push(json!(Classification::UNKNOWN));
        let mut runner: Vec<Value> = labels.clone();
        runner.push(Value::Null);
        let schema = json!({
            "type": "object",
            "properties": {
                "label": {"enum": labels},
                // Short strings: without a limit a small model can loop
                // inside one until the token limit cuts the reply.
                "evidence": {"type": "array", "items": {"type": "string", "maxLength": 16}, "maxItems": 4},
                "runner_up": {"enum": runner},
                "why_not_runner_up": {"type": "string", "maxLength": 200},
                "certainty": {"enum": ["high", "medium", "low"]}
            },
            "required": ["label", "evidence", "runner_up", "why_not_runner_up", "certainty"],
            "additionalProperties": false
        });
        let text: String = input.text.chars().take(self.cfg.max_chars).collect();
        let req = ChatRequest::new(
            "classify",
            vec![
                Message::system(
                    "You decide what kind of document a page belongs to. Choose one of the listed types, or `unknown` if none fits. \
Decide from what the document is for and what it contains, not from single words. Give as evidence the ids in square brackets of the lines that prove your choice.",
                ),
                Message::user(format!("Types:\n{options}\nPage:\n{text}")),
            ],
        )
        .with_schema(schema)
        .with_max_tokens(400);
        let r = self.llm.chat(req, ctx).await?;
        let v = parse_json_reply(&r.content)?;
        let label = v["label"]
            .as_str()
            .unwrap_or(Classification::UNKNOWN)
            .to_string();
        if label != Classification::UNKNOWN && !ids.contains(&label) {
            return Err(StageError::InvalidOutput(format!(
                "label {label} is not a candidate"
            )));
        }
        let certainty = v["certainty"].as_str().unwrap_or("low");
        let evidence: Vec<String> = v["evidence"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .filter(|e| input.text.contains(&format!("[{e}]")))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        // A small model picks the nearest listed type for a page that is
        // none of them (a quotation for goods called a freight quotation, a
        // pro forma called a commercial invoice). Two checks from the catalog
        // turn such an answer into unknown: the title names a kind the type
        // is not, or the page holds none of the type's keywords and the model
        // was not sure or could not point to a line that proves it.
        if label != Classification::UNKNOWN {
            let why = if self.names_another_kind(&label, &input.text) {
                Some(format!(
                    "the title names a kind of document that {label} is not"
                ))
            } else if (certainty != "high" || evidence.is_empty())
                && !self.has_keyword(&label, &input.text)
            {
                Some(format!("the page has none of the words that mark {label}"))
            } else {
                None
            };
            if let Some(why) = why {
                let mut u = unknown(&why, shortlist);
                u.runner_up = Some(label);
                return Ok(u);
            }
        }
        let mut confidence: f32 = match certainty {
            "high" => 0.92,
            "medium" => 0.75,
            _ => 0.5,
        };
        // The LLM picking retrieval's first choice is extra support.
        if shortlist.first().is_some_and(|c| c.type_id == label) {
            confidence = (confidence + 0.05).min(0.98);
        }

        if evidence.is_empty() && label != Classification::UNKNOWN {
            confidence *= 0.85;
        }
        Ok(Classification {
            needs_review: confidence < self.cfg.review_below || label == Classification::UNKNOWN,
            label,
            confidence,
            method: ClassMethod::Llm,
            evidence,
            reason: v["why_not_runner_up"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
            runner_up: v["runner_up"]
                .as_str()
                .filter(|s| *s != Classification::UNKNOWN)
                .map(str::to_string),
            candidates: shortlist,
            fit: None,
        })
    }
}

/// Step 3: the extraction-fit check. `fit` is the share of the chosen type's
/// key fields that were found and grounded; `runner_up_fit` the same for the
/// runner-up when it was tried. Returns true when the label changed.
pub fn apply_fit(
    c: &mut Classification,
    fit: f32,
    runner_up_fit: Option<f32>,
    min_fit: f32,
) -> bool {
    c.fit = Some(fit);
    if fit >= min_fit {
        c.confidence = (c.confidence + 0.1).min(0.99);
        c.needs_review = c.confidence < 0.7;
        return false;
    }
    if let (Some(r), Some(rf)) = (c.runner_up.clone(), runner_up_fit)
        && rf >= min_fit
        && rf > fit + 0.2
    {
        c.reason = format!(
            "{} key fields matched {:.0}% against {:.0}% for {}",
            r,
            rf * 100.0,
            fit * 100.0,
            c.label
        );
        c.runner_up = Some(std::mem::replace(&mut c.label, r));
        c.method = ClassMethod::FitSwap;
        c.fit = Some(rf);
        c.confidence = 0.7;
        c.needs_review = true;
        return true;
    }
    c.confidence *= 0.8;
    c.needs_review = true;
    false
}

/// Share of key fields that have a value in `fields` with confidence ≥ 0.5.
pub fn key_field_fit(
    key_fields: &[String],
    found: &std::collections::BTreeMap<String, FieldResult>,
) -> f32 {
    if key_fields.is_empty() {
        return 1.0;
    }
    let hit = key_fields
        .iter()
        .filter(|k| {
            found.iter().any(|(p, f)| {
                (p == *k
                    || p.starts_with(&format!("{k}["))
                    || p.starts_with(&format!("{k}."))
                    || p.starts_with(&format!("{k}/")))
                    && !f.is_null()
                    && f.confidence >= 0.5
            })
        })
        .count();
    hit as f32 / key_fields.len() as f32
}

/// Adds to a split the document starts the fast first pass is sure of. A
/// page starts a new document when it and the page before are both sure and
/// either their types differ or the page reads as a first page (two payslips
/// in a row). `hints` holds one entry per page, in the order of the pages in
/// `segments`. Splitting by text similarity alone joins neighbours that look
/// alike, such as an invoice and the goods received note after it.
pub fn add_sure_breaks(segments: Vec<Vec<u32>>, hints: &[Option<(String, bool)>]) -> Vec<Vec<u32>> {
    let pages: Vec<u32> = segments.iter().flatten().copied().collect();
    if pages.len() != hints.len() {
        return segments;
    }
    let mut starts: std::collections::HashSet<u32> =
        segments.iter().filter_map(|s| s.first().copied()).collect();
    for i in 1..pages.len() {
        if let (Some((a, _)), Some((b, first))) = (&hints[i - 1], &hints[i])
            && (a != b || *first)
        {
            starts.insert(pages[i]);
        }
    }
    let mut out: Vec<Vec<u32>> = Vec::new();
    for p in pages {
        match out.last_mut() {
            Some(seg) if !starts.contains(&p) => seg.push(p),
            _ => out.push(vec![p]),
        }
    }
    out
}

/// Characters of a page's start that count as its title area.
const HEAD_CHARS: usize = 300;

/// Lower-case words of page text: line ids, table bars and heading marks
/// removed, spaces collapsed.
fn plain_words(text: &str) -> String {
    // The note carried over from the previous page ("section: claim form")
    // is not this page's title.
    let mut own = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(a) = rest.find("<context") {
        own.push_str(&rest[..a]);
        match rest[a..].find("</context>") {
            Some(b) => rest = &rest[a + b + "</context>".len()..],
            None => {
                rest = "";
            }
        }
    }
    own.push_str(rest);
    strip_ids(&own)
        .replace(['|', '#'], " ")
        .split_whitespace()
        .filter(|w| !(w.starts_with('[') && w.ends_with(']')))
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

pub fn unknown(reason: &str, candidates: Vec<Candidate>) -> Classification {
    Classification {
        label: Classification::UNKNOWN.into(),
        confidence: 0.0,
        method: ClassMethod::Llm,
        evidence: vec![],
        reason: reason.into(),
        runner_up: None,
        candidates,
        fit: None,
        needs_review: true,
    }
}

/// Lines at the top of the page searched for a title.
const TITLE_LINES: usize = 40;

/// How clearly a line near the top names each type: 1 for a line that is only
/// the type's name, less when it holds other words too or sits lower. A line
/// that merely mentions the name ("Bill of lading no. 123 dated ...") scores
/// little, and nothing when most of it is something else.
fn title_scores(types: &[DocType], plain: &str) -> Vec<f32> {
    let words = |s: &str| -> Vec<String> {
        s.to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(str::to_string)
            .collect()
    };
    let lines: Vec<Vec<String>> = plain
        .lines()
        .take(TITLE_LINES)
        // Titles also stand in a table cell or beside a logo.
        .flat_map(|l| l.split(" | "))
        .map(|c| match c.trim_start_matches("| ").strip_prefix('[') {
            Some(rest) => rest.split_once("] ").map_or("", |(_, t)| t),
            None => c,
        })
        .map(words)
        .filter(|l| !l.is_empty())
        .collect();
    types
        .iter()
        .map(|t| {
            let name = t.name.split('(').next().unwrap_or_default();
            // Keywords are often other names of the type, often just labels.
            let phrases: Vec<(Vec<String>, f32)> = std::iter::once((name, 1.0))
                .chain(t.keywords.iter().map(|k| (k.as_str(), 0.7)))
                .map(|(p, weight)| (words(p), weight))
                // One common word ("vessel") is not a title.
                .filter(|p| p.0.len() > 1)
                .collect();
            let mut best = 0.0f32;
            for (i, l) in lines.iter().enumerate() {
                for (p, weight) in &phrases {
                    if l.windows(p.len()).any(|w| w == p.as_slice()) {
                        let share = p.len() as f32 / l.len() as f32;
                        if share >= 0.4 {
                            best = best
                                .max(weight * share * (1.0 - 0.5 * i as f32 / lines.len() as f32));
                        }
                    }
                }
            }
            best
        })
        .collect()
}

/// 1-based ranks, highest score first; ties share the better rank.
fn ranks(scores: &[f32]) -> Vec<u32> {
    let mut idx: Vec<usize> = (0..scores.len()).collect();
    idx.sort_by(|&a, &b| scores[b].total_cmp(&scores[a]));
    let mut r = vec![0u32; scores.len()];
    for (pos, &i) in idx.iter().enumerate() {
        r[i] = if pos > 0 && scores[idx[pos - 1]] == scores[i] {
            r[idx[pos - 1]]
        } else {
            pos as u32 + 1
        };
    }
    r
}

/// Removes `[B7.2]` prefixes so retrieval sees only the document's words.
pub fn strip_ids(text: &str) -> String {
    text.lines()
        .map(|l| {
            if l.starts_with('[') {
                l.split_once("] ").map(|(_, r)| r).unwrap_or(l)
            } else {
                l
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests;
