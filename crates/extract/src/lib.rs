//! Extract: one page of text in, draft values with citations out.
//!
//! The LLM reads the page text (every line prefixed with its id) and the
//! field guide, and must answer in the cited schema: grammar-constrained
//! decoding makes the reply valid JSON of the right shape every time. Long
//! pages are split into overlapping windows whose answers are merged; where
//! windows disagree on a value the field is marked for the confidence penalty.

mod prompt;

pub use prompt::{SYSTEM_PROMPT, user_prompt};

use dx_contracts::*;
use dx_llm::{ChatModel, ChatRequest, Message, parse_json_reply, span_probability};
use dx_schema::CompiledSchema;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::sync::Arc;

/// Frequency penalty on a retry: enough to break a loop, small enough to
/// leave repeated values (the same date or code on several lines) alone.
pub const RETRY_FREQUENCY_PENALTY: f32 = 0.3;

/// Most output tokens a retry may ask for after a reply was cut short.
pub const MAX_OUTPUT_TOKENS_CEILING: u32 = 8192;

/// What the document is, for the prompt.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct TypeHint {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ExtractConfig {
    /// Page text above this many tokens is split into windows.
    pub max_window_tokens: usize,
    /// A table with more rows than this is read in groups of this many rows
    /// (0 turns it off). About 25 rows of cited JSON fit well inside the
    /// output limit.
    #[serde(default = "default_rows_per_call")]
    pub max_rows_per_call: usize,
    /// Upper bound on the reply length.
    pub max_output_tokens: u32,
    /// Retries when the model is unavailable or the reply is unusable.
    pub retries: u32,
    /// Ask again when a list stops well before the end of the table it cites.
    #[serde(default = "yes")]
    pub list_check: bool,
}

impl Default for ExtractConfig {
    fn default() -> Self {
        Self {
            max_window_tokens: 6000,
            max_rows_per_call: default_rows_per_call(),
            max_output_tokens: 6144,
            retries: 2,
            list_check: true,
        }
    }
}

/// Draft values for one page plus the fields on which windows disagreed.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct ExtractOutput {
    pub drafts: DraftFields,
    #[serde(default)]
    pub disagreements: Vec<String>,
    #[serde(default)]
    pub windows: u32,
    #[serde(default)]
    pub prompt_tokens: u32,
    #[serde(default)]
    pub completion_tokens: u32,
}

/// The extractor: a model plus settings.
#[derive(Clone)]
pub struct Extractor {
    model: Arc<dyn ChatModel>,
    cfg: ExtractConfig,
}

impl Extractor {
    pub fn new(model: Arc<dyn ChatModel>, cfg: ExtractConfig) -> Self {
        Self { model, cfg }
    }

    pub fn model_name(&self) -> &str {
        self.model.name()
    }

    /// Extracts one page.
    pub async fn extract(
        &self,
        text: &PageText,
        schema: &CompiledSchema,
        hint: &TypeHint,
        ctx: &StageCtx,
    ) -> StageResult<ExtractOutput> {
        // A table with many rows is read in groups of rows, so each reply
        // stays well inside the output limit; otherwise long pages are cut
        // into windows by size.
        let split = split_table_rows(&text.text, self.cfg.max_rows_per_call);
        let split_table = split.as_ref().map(|(id, _)| id.clone());
        let (windows, row_notes) = match split {
            Some((_, parts)) => parts.into_iter().map(|(w, n)| (w, Some(n))).unzip(),
            None => {
                let w = split_windows(&text.text, self.cfg.max_window_tokens);
                let n = vec![None; w.len()];
                (w, n)
            }
        };
        let row_notes: Vec<Option<String>> = row_notes;
        let mut replies = Vec::with_capacity(windows.len());
        let mut replies_extra: Vec<(String, Vec<dx_llm::TokenLogprob>)> = Vec::new();
        let mut out = ExtractOutput {
            windows: windows.len() as u32,
            ..Default::default()
        };
        ctx.check()?;
        // The parts are independent, so they are asked at once; the model
        // client's slots decide how many run together.
        let notes: Vec<Option<String>> = (0..windows.len())
            .map(|i| {
                row_notes[i].clone().or_else(|| {
                    (windows.len() > 1).then(|| {
                        format!("This is part {} of {} of the page.", i + 1, windows.len())
                    })
                })
            })
            .collect();
        let answers = futures::future::try_join_all(
            windows
                .iter()
                .zip(&notes)
                .map(|(w, note)| self.call(w, schema, hint, note.as_deref(), ctx)),
        )
        .await?;
        for (reply, content, logprobs, pt, ct) in answers {
            out.prompt_tokens += pt;
            out.completion_tokens += ct;
            replies.push((reply, content, logprobs));
        }
        // A small model sometimes closes a long list early (one transaction of
        // a statement's twenty-seven). When the cited table goes on well past
        // the last row it used, ask once more for the whole list and keep the
        // longer one.
        if self.cfg.list_check && windows.len() == 1 {
            let gaps = list_gaps(&replies[0].0, &table_rows(&windows[0]));
            if !gaps.is_empty() {
                ctx.check()?;
                let note = gaps
                    .iter()
                    .map(|g| {
                        format!(
                            "Your previous answer listed {} entries in `{}`, but table {} continues to row r{}. Give one entry for every row of that table (skip header, subtotal and total rows).",
                            g.count,
                            g.field,
                            g.table,
                            g.rows - 1
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                let (again, content, logprobs, pt, ct) = self
                    .call(&windows[0], schema, hint, Some(&note), ctx)
                    .await?;
                out.prompt_tokens += pt;
                out.completion_tokens += ct;
                for g in &gaps {
                    let longer = again
                        .get(&g.field)
                        .and_then(Value::as_array)
                        .is_some_and(|a| a.len() > g.count);
                    if longer && let Some(obj) = replies[0].0.as_object_mut() {
                        obj.insert(g.field.clone(), again[&g.field].clone());
                        out.disagreements
                            .push(format!("{}: list completed on a second ask", g.field));
                    }
                }
                // Kept for token probabilities of the new entries; not merged.
                replies_extra.push((content, logprobs));
            }
        }
        if let Some(table) = &split_table {
            let last = replies.len().saturating_sub(1);
            for (r, _, _) in replies.iter_mut().take(last) {
                drop_values_cited_from_partial_table(r, table);
            }
        }
        let mut merged = Value::Null;
        for (r, _, _) in &replies {
            merged = merge_cited(merged, r.clone(), "", &mut out.disagreements);
        }
        let (_, mut fields) = schema.uncite(&merged);
        // Token probability of each value, from the window that produced it.
        for f in fields.iter_mut().filter(|f| !f.value.is_null()) {
            let needle = match &f.value {
                Value::String(s) => serde_json::to_string(s)
                    .unwrap_or_default()
                    .trim_matches('"')
                    .to_string(),
                other => other.to_string(),
            };
            f.token_prob = replies
                .iter()
                .map(|(_, c, lp)| (c, lp))
                .chain(replies_extra.iter().map(|(c, lp)| (c, lp)))
                .find_map(|(c, lp)| span_probability(c, lp, &needle));
        }
        out.drafts = DraftFields {
            page: text.page,
            fields,
            raw: merged,
        };
        Ok(out)
    }

    async fn call(
        &self,
        page_text: &str,
        schema: &CompiledSchema,
        hint: &TypeHint,
        note: Option<&str>,
        ctx: &StageCtx,
    ) -> StageResult<(Value, String, Vec<dx_llm::TokenLogprob>, u32, u32)> {
        let req = ChatRequest::new(
            "extract",
            vec![
                Message::system(SYSTEM_PROMPT),
                Message::user(user_prompt(hint, &schema.field_guide(), page_text, note)),
            ],
        )
        .with_schema(schema.cited.clone())
        .with_logprobs()
        .with_max_tokens(self.cfg.max_output_tokens);
        let mut last = None;
        let mut req = req;
        let mut truncated = false;
        for attempt in 0..=self.cfg.retries {
            // Decoding is greedy, so the same request would fail the same way.
            // A reply cut at the token limit gets more room (long statements
            // and item lists need it); once at the ceiling, or after any other
            // failure, the retry discourages repeating itself.
            if attempt > 0 {
                if truncated && req.max_tokens < MAX_OUTPUT_TOKENS_CEILING {
                    req = req
                        .clone()
                        .with_max_tokens((req.max_tokens * 2).min(MAX_OUTPUT_TOKENS_CEILING));
                } else {
                    req = req.clone().with_frequency_penalty(RETRY_FREQUENCY_PENALTY);
                }
            }
            match self.model.chat(req.clone(), ctx).await {
                Ok(r) => {
                    truncated = r.completion_tokens >= req.max_tokens;
                    match parse_json_reply(&r.content) {
                        Ok(v) if v.is_object() => {
                            return Ok((
                                v,
                                r.content,
                                r.logprobs,
                                r.prompt_tokens,
                                r.completion_tokens,
                            ));
                        }
                        Ok(_) => {
                            last = Some(StageError::InvalidOutput("reply is not an object".into()))
                        }
                        Err(e) => last = Some(e),
                    }
                }
                Err(e) if e.is_retryable() => {
                    truncated = false;
                    last = Some(e)
                }
                Err(e) => return Err(e),
            }
            tracing::warn!(attempt, truncated, "extraction call failed; retrying");
        }
        Err(last.unwrap_or_else(|| StageError::Internal("no attempt made".into())))
    }
}

/// Splits page text into windows at block boundaries (blank lines). The
/// header and any carried-over context are repeated in every window, and
/// each window overlaps the previous one by one block.
pub fn split_windows(text: &str, max_tokens: usize) -> Vec<String> {
    if text.chars().count().div_ceil(4) <= max_tokens {
        return vec![text.to_string()];
    }
    let mut parts: Vec<&str> = text.split("\n\n").collect();
    let mut preamble = Vec::new();
    while let Some(p) = parts.first() {
        if p.starts_with("<context") || p.starts_with("# Page") {
            preamble.push(*p);
            parts.remove(0);
        } else {
            break;
        }
    }
    let pre = preamble.join("\n\n");
    let budget = max_tokens.saturating_sub(pre.len() / 4).max(256) * 4;
    let mut windows = Vec::new();
    let mut cur: Vec<&str> = Vec::new();
    let mut size = 0;
    for p in parts {
        if size + p.len() > budget && !cur.is_empty() {
            windows.push(format!("{pre}\n\n{}", cur.join("\n\n")));
            let last = *cur.last().expect("non-empty");
            cur = vec![last];
            size = last.len();
        }
        cur.push(p);
        size += p.len() + 2;
    }
    if !cur.is_empty() {
        windows.push(format!("{pre}\n\n{}", cur.join("\n\n")));
    }
    windows
}

/// Merges two cited replies: arrays are concatenated (dropping items the
/// overlap repeated), the first non-null leaf wins, and differing non-null
/// leaves are recorded as disagreements.
fn merge_cited(a: Value, b: Value, path: &str, dis: &mut Vec<String>) -> Value {
    match (a, b) {
        (Value::Null, b) => b,
        (a, Value::Null) => a,
        (Value::Object(ma), Value::Object(mb))
            if ma.contains_key("value") && mb.contains_key("value") =>
        {
            let (va, vb) = (&ma["value"], &mb["value"]);
            if va.is_null() {
                Value::Object(mb)
            } else {
                if !vb.is_null() && va != vb {
                    dis.push(path.to_string());
                }
                Value::Object(ma)
            }
        }
        (Value::Object(mut ma), Value::Object(mb)) => {
            for (k, vb) in mb {
                let p = if path.is_empty() {
                    k.clone()
                } else {
                    format!("{path}.{k}")
                };
                let va = ma.remove(&k).unwrap_or(Value::Null);
                ma.insert(k, merge_cited(va, vb, &p, dis));
            }
            Value::Object(ma)
        }
        (Value::Array(mut xa), Value::Array(xb)) => {
            for item in xb {
                let key = item_key(&item);
                if !xa.iter().any(|x| item_key(x) == key) {
                    xa.push(item);
                }
            }
            Value::Array(xa)
        }
        (a, _) => a,
    }
}

/// Identity of an array item for de-duplication: its values without citations.
fn item_key(v: &Value) -> Value {
    match v {
        Value::Object(m) if m.contains_key("value") && m.contains_key("src") => m["value"].clone(),
        Value::Object(m) => Value::Object(
            m.iter()
                .map(|(k, v)| (k.clone(), item_key(v)))
                .collect::<Map<_, _>>(),
        ),
        other => other.clone(),
    }
}

/// Input of the `extract` stage when run on its own.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ExtractInput {
    pub text: PageText,
    pub schema: Value,
    #[serde(default)]
    pub hint: TypeHint,
}

/// The `extract` stage.
pub struct ExtractStage(pub Extractor);

#[async_trait::async_trait]
impl Stage for ExtractStage {
    type Input = ExtractInput;
    type Output = ExtractOutput;
    const NAME: &'static str = "extract";
    const VERSION: u32 = 1;
    async fn run(&self, input: ExtractInput, ctx: &StageCtx) -> StageResult<ExtractOutput> {
        let schema = CompiledSchema::compile(&input.schema)?;
        self.0.extract(&input.text, &schema, &input.hint, ctx).await
    }
}

#[cfg(test)]
mod tests;

fn yes() -> bool {
    true
}

/// Rows of each table in a page text (`[B6] table 27x5`).
pub fn table_rows(page_text: &str) -> std::collections::HashMap<String, u32> {
    let mut out = std::collections::HashMap::new();
    for line in page_text.lines() {
        let Some(rest) = line.strip_prefix('[') else {
            continue;
        };
        let Some((id, tail)) = rest.split_once("] table ") else {
            continue;
        };
        if let Some((r, _)) = tail.split_once('x')
            && let Ok(r) = r.trim().parse::<u32>()
        {
            out.insert(id.to_string(), r);
        }
    }
    out
}

/// A list that ends well before the table it was read from.
#[derive(Debug, Clone, PartialEq)]
pub struct ListGap {
    pub field: String,
    pub count: usize,
    pub table: String,
    pub last_row: u32,
    pub rows: u32,
}

/// Rows a list may leave out at the bottom of its table (subtotals, tax,
/// totals) before it counts as cut short.
pub const LIST_GAP_ROWS: u32 = 4;

/// Top-level lists in a cited reply whose cells stop at least
/// `LIST_GAP_ROWS` rows before the end of the table they cite.
pub fn list_gaps(reply: &Value, rows: &std::collections::HashMap<String, u32>) -> Vec<ListGap> {
    fn srcs<'a>(v: &'a Value, out: &mut Vec<&'a str>) {
        match v {
            Value::Object(m) => {
                if let Some(Value::Array(s)) = m.get("src") {
                    out.extend(s.iter().filter_map(Value::as_str));
                }
                m.values().for_each(|x| srcs(x, out));
            }
            Value::Array(a) => a.iter().for_each(|x| srcs(x, out)),
            _ => {}
        }
    }
    let mut gaps = Vec::new();
    let Some(obj) = reply.as_object() else {
        return gaps;
    };
    for (field, v) in obj {
        let Some(items) = v.as_array() else {
            continue;
        };
        if items.is_empty() {
            continue;
        }
        let mut ids = Vec::new();
        srcs(v, &mut ids);
        // Per table: the last row cited.
        let mut last: std::collections::HashMap<&str, u32> = std::collections::HashMap::new();
        for id in ids {
            let Some((table, cell)) = id.split_once(".r") else {
                continue;
            };
            let Some((r, _)) = cell.split_once('c') else {
                continue;
            };
            if let Ok(r) = r.parse::<u32>() {
                let e = last.entry(table).or_insert(r);
                *e = (*e).max(r);
            }
        }
        if let Some((table, &last_row)) = last.iter().max_by_key(|(_, r)| **r)
            && let Some(&n) = rows.get(*table)
            && n > last_row + LIST_GAP_ROWS
        {
            gaps.push(ListGap {
                field: field.clone(),
                count: items.len(),
                table: table.to_string(),
                last_row,
                rows: n,
            });
        }
    }
    gaps
}

#[cfg(test)]
mod list_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_list_cut_short_is_found() {
        let text = "[B5] table 2x4\n[B6] table 27x5\n| [B6.r2c0] 2026-01-06 |";
        let rows = table_rows(text);
        assert_eq!(rows.get("B6"), Some(&27));
        let reply = json!({
            "account": {"value": "GB16", "src": ["B4.r0c1"]},
            "transactions": [{"date": {"value": "2026-01-06", "src": ["B6.r2c0"]},
                              "debit": {"value": 312.25, "src": ["B6.r2c2"]}}]
        });
        let gaps = list_gaps(&reply, &rows);
        assert_eq!(gaps.len(), 1);
        assert_eq!(gaps[0].field, "transactions");
        assert_eq!((gaps[0].count, gaps[0].last_row, gaps[0].rows), (1, 2, 27));
        // A list that reaches the totals at the bottom is complete.
        let done = json!({"transactions": [{"date": {"value": "x", "src": ["B6.r24c0"]}}]});
        assert!(list_gaps(&done, &rows).is_empty());
    }
}

fn default_rows_per_call() -> usize {
    25
}

/// Splits a page whose largest table has more than `max_rows` rows into one
/// part per group of rows. Every part keeps the rest of the page and the
/// table's header row; the table shows only its group. Returns each part with
/// a note naming the rows it covers, or `None` when no table is that long.
pub fn split_table_rows(text: &str, max_rows: usize) -> Option<(String, Vec<(String, String)>)> {
    if max_rows == 0 {
        return None;
    }
    let blocks: Vec<&str> = text.split("\n\n").collect();
    // The longest table: (block index, id, header lines, row lines).
    let mut best: Option<(usize, String, Vec<&str>, Vec<&str>)> = None;
    for (i, b) in blocks.iter().enumerate() {
        let mut lines = b.lines();
        let Some(first) = lines.next() else { continue };
        let Some(id) = first
            .strip_prefix('[')
            .and_then(|r| r.split_once("] table "))
            .map(|(id, _)| id.to_string())
        else {
            continue;
        };
        let rows: Vec<&str> = lines.filter(|l| l.starts_with('|')).collect();
        // A header row is followed by the |---| separator.
        let (head, body): (Vec<&str>, Vec<&str>) =
            if rows.len() > 1 && rows[1].trim_start_matches('|').starts_with("---") {
                (vec![first, rows[0], rows[1]], rows[2..].to_vec())
            } else {
                (vec![first], rows)
            };
        if body.len() > max_rows && best.as_ref().is_none_or(|b| body.len() > b.3.len()) {
            best = Some((i, id, head, body));
        }
    }
    let (idx, id, head, body) = best?;
    let groups: Vec<&[&str]> = body.chunks(max_rows).collect();
    let n = groups.len();
    let row_id = |line: &str| -> String {
        line.split("[")
            .nth(1)
            .and_then(|s| s.split(']').next())
            .and_then(|c| c.split_once(".r"))
            .and_then(|(_, rc)| rc.split('c').next())
            .map(|r| format!("r{r}"))
            .unwrap_or_default()
    };
    let parts = groups
        .iter()
        .enumerate()
        .map(|(k, rows)| {
            let table = head
                .iter()
                .chain(rows.iter())
                .copied()
                .collect::<Vec<_>>()
                .join("\n");
            let page = blocks
                .iter()
                .enumerate()
                .map(|(i, b)| if i == idx { table.as_str() } else { b })
                .collect::<Vec<_>>()
                .join("\n\n");
            let (a, b) = (row_id(rows[0]), row_id(rows[rows.len() - 1]));
            let note = format!(
                "Table {id} is long, so this is part {} of {n}: it shows only rows {a} to {b}. List one entry for each of those rows; the other rows are read in the other parts.",
                k + 1
            );
            (page, note)
        })
        .collect();
    Some((id, parts))
}

/// In a part that is not the last group of a long table's rows, a single
/// value cited only from that table is the model reading the last row it was
/// shown as the end of the table (a running balance taken for the closing
/// balance). Those values are dropped, so the totals come from the summary
/// lines or from the last group, which does see the end of the table.
fn drop_values_cited_from_partial_table(reply: &mut Value, table: &str) {
    let prefix = format!("{table}.");
    let Some(obj) = reply.as_object_mut() else {
        return;
    };
    for v in obj.values_mut() {
        let Some(o) = v.as_object_mut() else { continue };
        if !o.contains_key("value") {
            continue;
        }
        let only_table = o.get("src").and_then(Value::as_array).is_some_and(|src| {
            !src.is_empty()
                && src
                    .iter()
                    .all(|s| s.as_str().is_some_and(|s| s.starts_with(&prefix)))
        });
        if only_table {
            o.insert("value".into(), Value::Null);
            o.insert("src".into(), Value::Array(vec![]));
        }
    }
}

#[cfg(test)]
mod row_split_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_long_table_is_read_in_groups_of_rows() {
        let mut t = String::from(
            "# Page 1\n\n[B1.1] Harbourline Bank\n\n[B2] table 61x3\n| [B2.r0c0] Date | [B2.r0c1] Description | [B2.r0c2] Amount |\n|---|---|---|\n",
        );
        for r in 1..=60 {
            t.push_str(&format!(
                "| [B2.r{r}c0] 2026-01-{:02} | [B2.r{r}c1] CARD | [B2.r{r}c2] {r}.00 |\n",
                r % 28 + 1
            ));
        }
        t.push_str("\n[B3.1] Closing balance | 100.00");
        let (id, parts) = split_table_rows(&t, 25).expect("split");
        assert_eq!(id, "B2");
        assert_eq!(parts.len(), 3);
        for (p, _) in &parts {
            assert!(p.contains("Harbourline Bank"));
            assert!(p.contains("Closing balance"));
            assert!(p.contains("[B2.r0c0] Date"), "header kept");
        }
        assert!(parts[0].0.contains("[B2.r25c2]") && !parts[0].0.contains("[B2.r26c2]"));
        assert!(parts[2].0.contains("[B2.r60c2]") && !parts[2].0.contains("[B2.r50c2]"));
        assert!(parts[1].1.contains("rows r26 to r50"), "{}", parts[1].1);
        assert!(split_table_rows(&t, 0).is_none());
        assert!(split_table_rows(&t, 100).is_none());
    }

    #[test]
    fn an_early_group_does_not_set_totals_from_its_last_row() {
        let mut reply = json!({
            "closing_balance": {"value": -5383.89, "src": ["B5.r25c4"]},
            "total_debits": {"value": 93345.0, "src": ["B4.r1c2"]},
            "bank_name": {"value": "Harbourline", "src": ["B1.1", "B5.r3c1"]},
            "transactions": [{"date": {"value": "2026-01-02", "src": ["B5.r1c0"]}}]
        });
        drop_values_cited_from_partial_table(&mut reply, "B5");
        assert!(reply["closing_balance"]["value"].is_null());
        assert_eq!(reply["total_debits"]["value"], json!(93345.0));
        assert_eq!(reply["bank_name"]["value"], json!("Harbourline"));
        assert_eq!(
            reply["transactions"][0]["date"]["value"],
            json!("2026-01-02")
        );
        // Another table whose id starts the same way is left alone.
        let mut other = json!({"closing_balance": {"value": 1.0, "src": ["B50.r1c1"]}});
        drop_values_cited_from_partial_table(&mut other, "B5");
        assert_eq!(other["closing_balance"]["value"], json!(1.0));
    }
}
