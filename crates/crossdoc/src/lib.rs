//! Cross-document checks for workflows.
//!
//! A workflow (vendor onboarding, a loan file, a shipment) needs several
//! documents and names the values they must share: the PO number on the
//! invoice and the purchase order, the consignee on the bill of lading and
//! the packing list. This crate defines workflows and compares those shared
//! values with comparison rules suited to each kind of value, producing
//! `match`, `partial_match`, `mismatch`, `missing` or `not_comparable` flags.

mod compare;
mod workflow;

pub use compare::{Comparison, compare_values, normalise_for};
pub use workflow::{FieldKind, FieldRef, SharedField, Slot, Workflow};

use dx_contracts::*;
use dx_schema::{RuleSpec, get_at};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// A document's result as the cross-document check sees it.
#[derive(Debug, Clone)]
pub struct SlotDoc<'a> {
    pub slot: &'a str,
    pub document_id: &'a str,
    pub result: &'a ExtractionResult,
}

/// Values below this confidence make a flag unconfirmed.
pub const CONFIRM_MIN: f32 = 0.75;

/// Compares every shared field across the documents filling the slots.
pub fn check_shared(wf: &Workflow, docs: &[SlotDoc<'_>]) -> Vec<CrossDocFlag> {
    let mut flags = Vec::new();
    for sf in &wf.shared_fields {
        let mut values = Vec::new();
        let mut missing_slots = Vec::new();
        for src in &sf.sources {
            let in_slot: Vec<&SlotDoc> = docs.iter().filter(|d| d.slot == src.slot).collect();
            if in_slot.is_empty() {
                missing_slots.push(src.slot.clone());
                continue;
            }
            for d in in_slot {
                let raw = get_at(&d.result.data, &src.field).cloned().unwrap_or(Value::Null);
                let fr = d.result.fields.get(&src.field);
                if raw.is_null() {
                    missing_slots.push(format!("{} ({})", src.slot, d.document_id));
                }
                values.push(SourceValue {
                    document: d.document_id.to_string(),
                    field: format!("{}.{}", src.slot, src.field),
                    page: fr.and_then(|f| f.page),
                    block_id: fr.and_then(|f| f.block_id.clone()),
                    bbox: fr.and_then(|f| f.bbox),
                    normalised: normalise_for(sf.kind, &raw),
                    raw,
                    confidence: fr.map(|f| f.confidence).unwrap_or(0.0),
                });
            }
        }
        let present: Vec<&SourceValue> = values.iter().filter(|v| !v.raw.is_null()).collect();
        let (status, message) = if present.len() < 2 {
            let msg = if missing_slots.is_empty() {
                "fewer than two documents carry this value".to_string()
            } else {
                format!("no value from {}", missing_slots.join(", "))
            };
            (FlagStatus::Missing, msg)
        } else {
            // Compare every value with the first; the worst result wins.
            let mut worst = Comparison::Match;
            let mut detail = String::new();
            for v in &present[1..] {
                let c = compare_values(sf, &present[0].raw, &v.raw);
                if c.rank() > worst.rank() {
                    worst = c;
                    detail = format!("{} has {} but {} has {}", present[0].field, present[0].raw, v.field, v.raw);
                }
            }
            let status = match worst {
                Comparison::Match => FlagStatus::Match,
                Comparison::Partial => FlagStatus::PartialMatch,
                Comparison::Mismatch => FlagStatus::Mismatch,
                Comparison::NotComparable => FlagStatus::NotComparable,
            };
            let msg = match status {
                FlagStatus::Match => "values agree".to_string(),
                FlagStatus::PartialMatch => format!("values are close but not identical: {detail}"),
                _ => detail,
            };
            (status, msg)
        };
        let confirmed = present.iter().all(|v| v.confidence >= CONFIRM_MIN);
        let severity = match status {
            FlagStatus::Match => Severity::Low,
            FlagStatus::PartialMatch => sf.severity.min_with(Severity::Medium),
            FlagStatus::Missing if !sf.required => Severity::Low,
            _ => sf.severity,
        };
        flags.push(CrossDocFlag { concept: sf.concept.clone(), status, severity, confirmed, values, message });
    }
    flags
}

/// Evaluates workflow rules over `{slot: data}` (first document per slot).
pub fn check_rules(rules: &[RuleSpec], docs: &[SlotDoc<'_>]) -> Vec<RuleCheck> {
    let mut ctx = Map::new();
    for d in docs {
        ctx.entry(d.slot.to_string()).or_insert_with(|| d.result.data.clone());
    }
    let data = Value::Object(ctx);
    rules
        .iter()
        .filter_map(|r| match dx_verify::rules::evaluate(r, &data) {
            Ok((dx_verify::rules::Outcome::Skipped, _)) => None,
            Ok((o, fields)) => {
                let passed = o == dx_verify::rules::Outcome::Passed;
                Some(RuleCheck { rule: r.id.clone(), passed, fields, message: (!passed).then(|| r.message.clone().unwrap_or_else(|| r.expr.clone())) })
            }
            Err(e) => Some(RuleCheck { rule: r.id.clone(), passed: false, fields: vec![], message: Some(format!("rule error: {e}")) }),
        })
        .collect()
}

/// Which slots are filled, and whether each is satisfied.
pub fn slot_status(wf: &Workflow, assigned: &BTreeMap<String, Vec<String>>) -> Vec<SlotStatus> {
    wf.slots
        .iter()
        .map(|s| {
            let filled = assigned.get(&s.id).cloned().unwrap_or_default();
            let (ok, message) = if filled.is_empty() && s.required {
                (false, format!("a {} is required", s.type_id))
            } else if s.max.is_some_and(|m| filled.len() > m) {
                (false, format!("at most {} allowed, {} given", s.max.unwrap_or(0), filled.len()))
            } else {
                (true, String::new())
            };
            SlotStatus { slot: s.id.clone(), type_id: s.type_id.clone(), required: s.required, filled, ok, message }
        })
        .collect()
}

trait SevExt {
    fn min_with(self, other: Severity) -> Severity;
}
impl SevExt for Severity {
    fn min_with(self, other: Severity) -> Severity {
        let r = |s: Severity| match s {
            Severity::Low => 0,
            Severity::Medium => 1,
            Severity::High => 2,
        };
        if r(self) <= r(other) { self } else { other }
    }
}

#[cfg(test)]
mod tests;
