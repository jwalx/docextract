//! Verify: turn the model's draft values into checked, typed, scored fields.
//!
//! For each draft value: normalise it (dates, amounts, currencies, IBANs...),
//! ground it against the page (does the text really say this, where the model
//! said?), then validate the whole object against the full JSON Schema and
//! the business rules, and score every field. Values that cannot be made to
//! fit their type are set to null with the reason kept, so the output always
//! matches the schema (the strict JSON guarantee).

pub mod confidence;
pub mod ground;
pub mod gstin;
pub mod mrz;
pub mod normalize;
pub mod rules;

pub use confidence::{Calibrator, Signals, Weights};
pub use ground::{Grounding, ground};
pub use normalize::{DateOrder, normalize};

use dx_contracts::*;
use dx_schema::{CompiledSchema, generic_path, set_at};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};

/// Options for verification.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct VerifyOptions {
    #[serde(default)]
    pub date_order: DateOrder,
    /// Fields below this confidence go to the second look or to review.
    #[serde(default = "default_threshold")]
    pub review_threshold: f32,
    #[serde(skip)]
    pub weights: Weights,
    #[serde(skip)]
    pub calibrator: Calibrator,
}

fn default_threshold() -> f32 {
    0.75
}

impl Default for VerifyOptions {
    fn default() -> Self {
        Self {
            date_order: DateOrder::default(),
            review_threshold: 0.75,
            weights: Weights::default(),
            calibrator: Calibrator::default(),
        }
    }
}

/// Checks one page's drafts. Returns the page result and the paths of weak
/// fields (below the threshold), weakest first.
pub fn verify_page(
    page: &PageModel,
    schema: &CompiledSchema,
    drafts: &DraftFields,
    opts: &VerifyOptions,
) -> (PageResult, Vec<String>) {
    let mut data = schema.null_skeleton();
    let mut fields: BTreeMap<String, FieldResult> = BTreeMap::new();
    let mut signals: HashMap<String, Signals> = HashMap::new();
    let mut groundings: HashMap<String, Grounding> = HashMap::new();
    // Numbers like 1,003 or 1.200 are read in the page's own decimal style
    // when the page shows it elsewhere (1.234,56 or 12,50).
    let page_text: String = page
        .blocks
        .iter()
        .flat_map(|b| b.lines.iter().map(|l| l.text.as_str()))
        .collect::<Vec<_>>()
        .join(" ");
    let comma_decimal = normalize::decimal_comma(&page_text);
    // Dates like 07/01/1976 are read in the page's own order when other dates
    // on the page settle it (25/03/2026), else in the configured order.
    let page_order = normalize::page_date_order(&page_text);
    let date_order = page_order.unwrap_or(opts.date_order);

    for d in &drafts.fields {
        let leaf = schema.leaf_for(&d.path);
        let (kind, format) = leaf
            .map(|l| (l.kind.as_str(), l.format.as_deref()))
            .unwrap_or(("string", None));
        let numeric =
            matches!(kind, "number" | "integer") || matches!(format, Some("amount" | "percent"));
        let styled = match (&d.value, comma_decimal) {
            (Value::String(t), Some(style)) if numeric => {
                normalize::apply_decimal_style(t, style).map(Value::String)
            }
            _ => None,
        };
        let mut n = normalize(
            styled.as_ref().unwrap_or(&d.value),
            kind,
            format,
            date_order,
        );
        if let (Some(order), Some("date"), Value::String(iso)) = (page_order, format, &n.value)
            && n.issue.is_none()
            && let Some(fixed) = normalize::fix_date_order(iso, &page_text, order)
        {
            n.value = Value::String(fixed);
            n.ambiguous = false;
        }
        if styled.is_some() && n.issue.is_none() {
            // Settled by the page's own numbers.
            n.ambiguous = false;
        }
        // Passport and visa lines: undo OCR letter/digit swaps by position
        // and check digit.
        if let Value::String(t) = &n.value
            && mrz::looks_like_mrz(t)
        {
            n.value = Value::String(mrz::repair(t));
        }
        let mut issues = Vec::new();
        let value = if let Some(why) = &n.issue {
            issues.push(why.clone());
            Value::Null
        } else {
            n.value.clone()
        };
        // Ground the normalised value, and the raw text when it differs.
        let g1 = ground(page, &value, &d.src, date_order);
        let g = if g1.score < 0.9 && d.value != value && !d.value.is_null() {
            let g2 = ground(page, &d.value, &d.src, date_order);
            if g2.score > g1.score { g2 } else { g1 }
        } else {
            g1
        };
        if n.ambiguous {
            issues
                .push("ambiguous as printed (date order, decimal mark, currency symbol or a check digit that does not match)".into());
        }
        if !value.is_null() && g.score < 0.5 {
            issues.push("value not found in the page text".into());
        }
        set_at(&mut data, &d.path, value.clone());
        signals.insert(
            d.path.clone(),
            Signals {
                grounding: g.score,
                ocr: g.ocr_conf,
                token_prob: d.token_prob,
                layout: g.layout_score,
                cited_ok: g.cited_ok,
                ambiguous: n.ambiguous,
                normalisation_failed: n.issue.is_some(),
                ..Default::default()
            },
        );
        fields.insert(
            d.path.clone(),
            FieldResult {
                path: d.path.clone(),
                value,
                raw_text: g.raw_text.clone(),
                page: Some(page.number),
                block_id: g.block_id.clone(),
                line_ids: g.line_ids.clone(),
                bbox: g.bbox,
                confidence: 0.0,
                method: Method::Text,
                signals: BTreeMap::new(),
                issues,
            },
        );
        groundings.insert(d.path.clone(), g);
    }

    let validation = check(schema, &mut data, &mut fields, &mut signals);
    finish(schema, page.number, data, fields, signals, validation, opts)
}

/// Schema validation with null-out of offending optional values, then rules.
/// Shared by page verification and document merge.
pub fn check(
    schema: &CompiledSchema,
    data: &mut Value,
    fields: &mut BTreeMap<String, FieldResult>,
    signals: &mut HashMap<String, Signals>,
) -> ValidationReport {
    // Values breaking constraints the grammar could not enforce (minimum,
    // pattern, maxLength...) are nulled when optional and flagged.
    let mut schema_errors = schema.validate(data);
    for _ in 0..3 {
        if schema_errors.is_empty() {
            break;
        }
        let mut changed = false;
        for e in &schema_errors {
            let path = pointer_to_path(e.split(':').next().unwrap_or(""));
            if let Some(f) = fields.get_mut(&path) {
                if !f.issues.iter().any(|i| i == e) {
                    f.issues.push(e.clone());
                }
                if let Some(s) = signals.get_mut(&path) {
                    s.schema_error = true;
                }
                let required = schema
                    .leaf_for(&path)
                    .is_some_and(|l| l.required && !l.repeated);
                if !required && !f.value.is_null() {
                    f.value = Value::Null;
                    set_at(data, &path, Value::Null);
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
        schema_errors = schema.validate(data);
    }

    let mut checks = Vec::new();
    for r in &schema.rules {
        match rules::evaluate(r, data) {
            Ok((rules::Outcome::Skipped, _)) => {}
            Ok((outcome, touched)) => {
                let passed = outcome == rules::Outcome::Passed;
                let concrete: Vec<String> = fields
                    .keys()
                    .filter(|p| {
                        touched
                            .iter()
                            .any(|t| generic_path(p) == generic_path(t) || p.as_str() == t)
                    })
                    .cloned()
                    .collect();
                if !passed {
                    for p in &concrete {
                        if let Some(s) = signals.get_mut(p) {
                            s.failed_rules += 1;
                        }
                        if let Some(f) = fields.get_mut(p) {
                            f.issues.push(format!("rule {} failed", r.id));
                        }
                    }
                }
                checks.push(RuleCheck {
                    rule: r.id.clone(),
                    passed,
                    fields: touched,
                    message: (!passed).then(|| r.message.clone().unwrap_or_else(|| r.expr.clone())),
                });
            }
            Err(e) => checks.push(RuleCheck {
                rule: r.id.clone(),
                passed: false,
                fields: vec![],
                message: Some(format!("rule error: {e}")),
            }),
        }
    }
    ValidationReport {
        schema_valid: schema_errors.is_empty(),
        schema_errors,
        checks,
    }
}

fn finish(
    schema: &CompiledSchema,
    page: u32,
    data: Value,
    mut fields: BTreeMap<String, FieldResult>,
    signals: HashMap<String, Signals>,
    validation: ValidationReport,
    opts: &VerifyOptions,
) -> (PageResult, Vec<String>) {
    let mut weak: Vec<(f32, String)> = Vec::new();
    for (path, f) in fields.iter_mut() {
        let s = signals.get(path).cloned().unwrap_or_default();
        let (raw, sig) = confidence::score(&s, &opts.weights);
        let mut c = opts.calibrator.apply(raw);
        if f.value.is_null() {
            c = c.min(confidence::NOT_FOUND_CAP);
            f.method = Method::Null;
        }
        f.confidence = c;
        f.signals = sig;
        let required = schema.leaf_for(path).is_some_and(|l| l.required);
        if c < opts.review_threshold && (!f.value.is_null() || required) {
            weak.push((c, path.clone()));
        }
    }
    weak.sort_by(|a, b| a.0.total_cmp(&b.0));
    let result = PageResult {
        page,
        data,
        fields,
        validation,
        ..Default::default()
    };
    (result, weak.into_iter().map(|(_, p)| p).collect())
}

/// `/line_items/0/amount` → `line_items[0].amount`.
pub fn pointer_to_path(ptr: &str) -> String {
    let mut out = String::new();
    for seg in ptr
        .trim()
        .trim_start_matches('/')
        .split('/')
        .filter(|s| !s.is_empty())
    {
        if seg.chars().all(|c| c.is_ascii_digit()) {
            out.push_str(&format!("[{seg}]"));
        } else {
            if !out.is_empty() {
                out.push('.');
            }
            out.push_str(&seg.replace("~1", "/").replace("~0", "~"));
        }
    }
    out
}

/// Input of the `verify` stage when run on its own.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct VerifyInput {
    pub page: PageModel,
    /// The document type's JSON Schema.
    pub schema: Value,
    pub drafts: DraftFields,
    #[serde(default)]
    pub options: Option<VerifyOptions>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct VerifyOutput {
    pub result: PageResult,
    pub weak_fields: Vec<String>,
}

/// The `verify` stage.
pub struct VerifyStage;

#[async_trait::async_trait]
impl Stage for VerifyStage {
    type Input = VerifyInput;
    type Output = VerifyOutput;
    const NAME: &'static str = "verify";
    const VERSION: u32 = 1;
    async fn run(&self, input: VerifyInput, ctx: &StageCtx) -> StageResult<VerifyOutput> {
        ctx.check()?;
        let schema = CompiledSchema::compile(&input.schema)?;
        let opts = input.options.unwrap_or_default();
        let (result, weak_fields) = verify_page(&input.page, &schema, &input.drafts, &opts);
        Ok(VerifyOutput {
            result,
            weak_fields,
        })
    }
}

#[cfg(test)]
mod tests;

/// Re-runs schema validation and rules after fields changed (for example
/// after the second look), keeping each field's confidence but adding the
/// failed-rule penalty to fields a rule now fails on.
pub fn revalidate(schema: &CompiledSchema, result: &mut PageResult) {
    let mut signals = HashMap::new();
    let before: HashMap<String, usize> = result
        .fields
        .iter()
        .map(|(k, f)| (k.clone(), f.issues.len()))
        .collect();
    let report = check(schema, &mut result.data, &mut result.fields, &mut signals);
    for (k, f) in result.fields.iter_mut() {
        let new_rule_failures = f
            .issues
            .iter()
            .skip(before.get(k).copied().unwrap_or(0))
            .filter(|i| i.starts_with("rule "))
            .count();
        f.confidence *= 0.7f32.powi(new_rule_failures as i32);
    }
    result.validation = report;
}
