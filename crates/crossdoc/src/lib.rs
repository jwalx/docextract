//! Cross-document checks for workflows.
//!
//! A workflow (KYC onboarding, a supplier three-way match, a medical claim)
//! needs several documents and names the values they must share. This crate
//! assigns documents to the workflow's slots, compares the shared values with
//! rules suited to each kind of value, runs the workflow's rules, and decides
//! the case status:
//!
//! * `incomplete` when a required slot is empty;
//! * `needs_review` when a value disagrees, is missing or cannot be compared,
//!   a rule fails, or an unknown or unexpected document is present;
//! * `complete` otherwise (a partial match alone keeps a case complete).

mod normalize;
mod workflow;

pub use normalize::{
    compare, display, fold_identifier, norm_identifier, norm_org, norm_person, norm_text, to_date,
    to_number,
};
pub use workflow::{FieldKind, FieldSpec, Link, SlotDef, Tolerance, Workflow};

use dx_contracts::*;
use dx_schema::get_at;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// Values read with less confidence than this leave a flag unconfirmed.
pub const CONFIRM_MIN: f32 = 0.75;

/// A classified, extracted document going into a case.
#[derive(Debug, Clone)]
pub struct CaseInput {
    pub document_id: String,
    /// Catalog type id, or `unknown`.
    pub label: String,
    /// Slot chosen by the caller, if any.
    pub slot: Option<String>,
    pub data: Value,
    pub fields: BTreeMap<String, FieldResult>,
}

struct Doc<'a> {
    input: &'a CaseInput,
    slot: String,
}

/// Checks a case.
pub fn check_case(
    wf: &Workflow,
    case_id: &str,
    case_date: Option<&str>,
    docs: &[CaseInput],
) -> CaseResult {
    let mut by_slot: BTreeMap<String, Vec<Doc>> = BTreeMap::new();
    let mut completeness = Completeness::default();
    for d in docs {
        if d.label == Classification::UNKNOWN || d.label.is_empty() {
            completeness.unknown_documents.push(d.document_id.clone());
            continue;
        }
        let slot = d
            .slot
            .clone()
            .filter(|s| wf.documents.iter().any(|x| &x.slot == s))
            .or_else(|| wf.slot_for(&d.label).map(|s| s.slot.clone()));
        match slot {
            Some(s) => by_slot
                .entry(s.clone())
                .or_default()
                .push(Doc { input: d, slot: s }),
            None => completeness.extra_documents.push(d.document_id.clone()),
        }
    }
    let mut slots = BTreeMap::new();
    for sd in &wf.documents {
        let n = by_slot.get(&sd.slot).map(Vec::len).unwrap_or(0);
        let state = if n == 0 {
            if sd.required {
                completeness.missing_required.push(sd.slot.clone());
                SlotState::Missing
            } else {
                SlotState::NotProvided
            }
        } else if sd.max().is_some_and(|m| n > m) {
            SlotState::Duplicate
        } else {
            SlotState::Filled
        };
        slots.insert(sd.slot.clone(), state);
    }
    let flags: Vec<CrossDocFlag> = wf
        .links
        .iter()
        .filter_map(|l| {
            if l.kind == FieldKind::Table {
                check_table(l, &by_slot)
            } else {
                check_link(l, &by_slot)
            }
        })
        .collect();
    let rules = eval_rules(wf, &by_slot, case_date);
    let status = if !completeness.missing_required.is_empty() {
        CaseStatus::Incomplete
    } else if !completeness.unknown_documents.is_empty()
        || !completeness.extra_documents.is_empty()
        || flags.iter().any(|f| f.status.is_issue())
        || rules.iter().any(|r| r.passed == Some(false))
    {
        CaseStatus::NeedsReview
    } else {
        CaseStatus::Complete
    };
    CaseResult {
        case_id: case_id.to_string(),
        workflow: wf.id.clone(),
        case_date: case_date.map(str::to_string),
        status,
        slots,
        completeness,
        flags,
        rules,
        documents: vec![],
    }
}

struct Val {
    sv: SourceValue,
    currency: Option<String>,
}

/// Every (document, label, present-in-schema, value) for a field reference.
fn resolve(f: &FieldSpec, by_slot: &BTreeMap<String, Vec<Doc>>) -> Vec<Val> {
    let slot = f.slot().to_string();
    let mut out = Vec::new();
    for d in by_slot.get(&slot).into_iter().flatten() {
        let (field, value, fr) = match f {
            FieldSpec::Path(p) => {
                let path = dx_schema::dotted(p.split_once('.').map(|(_, r)| r).unwrap_or(""));
                let path = path.as_str();
                // A field the document's schema does not have is not compared.
                let Some(v) = get_at(&d.input.data, path) else {
                    continue;
                };
                (
                    p.split_once('.').map(|(_, r)| r).unwrap_or("").to_string(),
                    v.clone(),
                    field_of(d.input, path),
                )
            }
            FieldSpec::Join { join } => {
                let paths: Vec<&str> = join
                    .iter()
                    .map(|p| p.split_once('.').map(|(_, r)| r).unwrap_or(""))
                    .collect();
                if paths.iter().all(|p| get_at(&d.input.data, p).is_none()) {
                    continue;
                }
                let parts: Vec<String> = paths
                    .iter()
                    .filter_map(|p| get_at(&d.input.data, p))
                    .filter(|v| !v.is_null() && v.as_str() != Some(""))
                    .map(|v| {
                        v.as_str()
                            .map(str::to_string)
                            .unwrap_or_else(|| v.to_string())
                    })
                    .collect();
                let value = if parts.is_empty() {
                    Value::Null
                } else {
                    Value::String(parts.join(" "))
                };
                (
                    paths.join("+"),
                    value,
                    paths.first().and_then(|p| field_of(d.input, p)),
                )
            }
        };
        out.push(Val {
            sv: SourceValue {
                document: d.input.document_id.clone(),
                slot: d.slot.clone(),
                field,
                value,
                page: fr.and_then(|f| f.page),
                bbox: fr.and_then(|f| f.bbox),
                confidence: fr.map(|f| f.confidence),
            },
            currency: d
                .input
                .data
                .get("currency")
                .and_then(Value::as_str)
                .map(str::to_string),
        });
    }
    out
}

/// A document's field result, keyed in either path style.
fn field_of<'a>(d: &'a CaseInput, path: &str) -> Option<&'a FieldResult> {
    d.fields
        .get(path)
        .or_else(|| d.fields.get(&dx_schema::pointer(path)))
        .or_else(|| d.fields.get(&dx_schema::dotted(path)))
}

fn is_empty(v: &Value) -> bool {
    v.is_null() || v.as_str() == Some("") || v.as_array().is_some_and(|a| a.is_empty())
}

fn check_link(l: &Link, by_slot: &BTreeMap<String, Vec<Doc>>) -> Option<CrossDocFlag> {
    let values: Vec<Val> = l.fields.iter().flat_map(|f| resolve(f, by_slot)).collect();
    if values.len() < 2 {
        return None;
    }
    let present: Vec<&Val> = values.iter().filter(|v| !is_empty(&v.sv.value)).collect();
    let missing: Vec<&Val> = values.iter().filter(|v| is_empty(&v.sv.value)).collect();
    let mut worst = FlagStatus::Match;
    let mut warnings = BTreeSet::new();
    let mut odd = BTreeSet::new();
    let cmp = |a: &Val, b: &Val| {
        compare(
            l.kind,
            &a.sv.value,
            &b.sv.value,
            l.tolerance.as_ref(),
            a.currency.as_deref(),
            b.currency.as_deref(),
        )
    };
    for i in 0..present.len() {
        for j in i + 1..present.len() {
            let (st, w) = cmp(present[i], present[j]);
            if let Some(w) = w {
                warnings.insert(w.to_string());
            }
            if st == FlagStatus::Mismatch {
                odd.insert(present[i].sv.document.clone());
                odd.insert(present[j].sv.document.clone());
            }
            if st.rank() > worst.rank() {
                worst = st;
            }
        }
    }
    if !missing.is_empty() && FlagStatus::Missing.rank() > worst.rank() {
        worst = FlagStatus::Missing;
    }
    // The odd one out: documents that disagree with the majority value.
    if worst == FlagStatus::Mismatch && present.len() >= 3 {
        let mut groups: Vec<Vec<&Val>> = Vec::new();
        for x in &present {
            match groups
                .iter_mut()
                .find(|g| matches!(cmp(g[0], x).0, FlagStatus::Match | FlagStatus::PartialMatch))
            {
                Some(g) => g.push(x),
                None => groups.push(vec![x]),
            }
        }
        groups.sort_by_key(|g| std::cmp::Reverse(g.len()));
        if groups.len() > 1 && groups[0].len() > groups[1].len() {
            odd = groups[1..]
                .iter()
                .flatten()
                .map(|x| x.sv.document.clone())
                .collect();
        }
    }
    let confirmed = present
        .iter()
        .all(|v| v.sv.confidence.is_none_or(|c| c >= CONFIRM_MIN));
    Some(CrossDocFlag {
        concept: l.concept.clone(),
        kind: l.kind.as_str().into(),
        status: worst,
        severity: matches!(worst, FlagStatus::Mismatch | FlagStatus::Missing)
            .then(|| l.severity.unwrap_or(l.kind.default_severity())),
        confirmed,
        warnings: warnings.into_iter().collect(),
        disagreeing_documents: if worst == FlagStatus::Mismatch {
            odd.into_iter().collect()
        } else {
            vec![]
        },
        missing_in: missing
            .iter()
            .map(|v| v.sv.document.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect(),
        values: values.into_iter().map(|v| v.sv).collect(),
        rows: None,
    })
}

/// Rows of one table key, per document: (slot, row).
type RowsByDoc = BTreeMap<String, (String, Value)>;

fn check_table(l: &Link, by_slot: &BTreeMap<String, Vec<Doc>>) -> Option<CrossDocFlag> {
    let mut tables: Vec<(String, String, Vec<Value>)> = Vec::new();
    for f in &l.fields {
        for v in resolve(f, by_slot) {
            tables.push((
                v.sv.document.clone(),
                v.sv.slot.clone(),
                v.sv.value.as_array().cloned().unwrap_or_default(),
            ));
        }
    }
    if tables.len() < 2 {
        return None;
    }
    // key -> document -> (slot, row)
    let mut rows: Vec<(String, RowsByDoc)> = Vec::new();
    for (doc, slot, tab) in &tables {
        let Some(key_col) = l.key.get(slot) else {
            continue;
        };
        for row in tab {
            let k = row.get(key_col).map(norm_text).unwrap_or_default();
            match rows.iter_mut().find(|(rk, _)| *rk == k) {
                Some((_, m)) => {
                    m.insert(doc.clone(), (slot.clone(), row.clone()));
                }
                None => rows.push((
                    k,
                    BTreeMap::from([(doc.clone(), (slot.clone(), row.clone()))]),
                )),
            }
        }
    }
    let mut worst = FlagStatus::Match;
    let mut row_results = Vec::new();
    let mut missing_in = BTreeSet::new();
    let mut disagreeing = BTreeSet::new();
    for (k, per_doc) in &rows {
        let mut status = FlagStatus::Match;
        let missing: Vec<String> = tables
            .iter()
            .filter(|(d, _, _)| !per_doc.contains_key(d))
            .map(|(d, _, _)| d.clone())
            .collect();
        if !missing.is_empty() {
            status = FlagStatus::Missing;
            missing_in.extend(missing.iter().cloned());
        }
        let mut columns = Map::new();
        for (col, per_slot) in &l.compare {
            let vals: Vec<(String, Value)> = per_doc
                .iter()
                .filter_map(|(d, (s, row))| {
                    per_slot
                        .get(s)
                        .and_then(|c| row.get(c))
                        .filter(|v| !v.is_null())
                        .map(|v| (d.clone(), v.clone()))
                })
                .collect();
            let kind = if col.ends_with("code") {
                FieldKind::Identifier
            } else {
                FieldKind::Quantity
            };
            let mut cst = FlagStatus::Match;
            for i in 0..vals.len() {
                for j in i + 1..vals.len() {
                    if compare(kind, &vals[i].1, &vals[j].1, None, None, None).0
                        == FlagStatus::Mismatch
                    {
                        cst = FlagStatus::Mismatch;
                    }
                }
            }
            if cst == FlagStatus::Mismatch {
                status = FlagStatus::Mismatch;
                disagreeing.extend(vals.iter().map(|(d, _)| d.clone()));
            }
            columns.insert(col.clone(), json!({"status": cst, "values": vals.iter().map(|(d, v)| (d.clone(), v.clone())).collect::<Map<_, _>>()}));
        }
        if status.rank() > worst.rank() {
            worst = status;
        }
        row_results
            .push(json!({"key": k, "status": status, "missing_in": missing, "columns": columns}));
    }
    Some(CrossDocFlag {
        concept: l.concept.clone(),
        kind: "table".into(),
        status: worst,
        severity: matches!(worst, FlagStatus::Mismatch | FlagStatus::Missing)
            .then(|| l.severity.unwrap_or(Severity::High)),
        confirmed: true,
        warnings: vec![],
        disagreeing_documents: disagreeing.into_iter().collect(),
        missing_in: missing_in.into_iter().collect(),
        values: vec![],
        rows: Some(row_results),
    })
}

fn eval_rules(
    wf: &Workflow,
    by_slot: &BTreeMap<String, Vec<Doc>>,
    case_date: Option<&str>,
) -> Vec<RuleOutcome> {
    let mut env = Map::new();
    for sd in &wf.documents {
        let docs = by_slot.get(&sd.slot);
        env.insert(
            sd.slot.clone(),
            docs.and_then(|d| d.first())
                .map(|d| d.input.data.clone())
                .unwrap_or(Value::Null),
        );
        env.insert(
            format!("{}_all", sd.slot),
            Value::Array(
                docs.into_iter()
                    .flatten()
                    .map(|d| d.input.data.clone())
                    .collect(),
            ),
        );
    }
    env.insert(
        "case_date".into(),
        case_date.map(|d| json!(d)).unwrap_or(Value::Null),
    );
    let data = Value::Object(env);
    wf.rules
        .iter()
        .map(|r| match dx_verify::rules::evaluate(r, &data) {
            Ok((dx_verify::rules::Outcome::Passed, _)) => RuleOutcome {
                rule: r.id.clone(),
                passed: Some(true),
                error: None,
                message: None,
            },
            Ok((dx_verify::rules::Outcome::Failed, _)) => RuleOutcome {
                rule: r.id.clone(),
                passed: Some(false),
                error: None,
                message: r.message.clone(),
            },
            Ok((dx_verify::rules::Outcome::Skipped, _)) => RuleOutcome {
                rule: r.id.clone(),
                passed: None,
                error: Some("missing value".into()),
                message: None,
            },
            Err(e) => RuleOutcome {
                rule: r.id.clone(),
                passed: None,
                error: Some(e),
                message: None,
            },
        })
        .collect()
}

#[cfg(test)]
mod tests;
