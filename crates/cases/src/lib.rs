//! Cases and storage.
//!
//! A **case** is one run of a workflow: the documents uploaded for it, each
//! classified and extracted, assigned to the workflow's slots, and checked
//! against each other. [`assemble`] builds the case result; [`Store`] keeps
//! jobs, results, cases and feedback in SQLite (single node) or PostgreSQL
//! (several nodes sharing one queue).

mod store;

pub use store::{Dialect, JobRecord, JobStatus, Store};

use dx_contracts::*;
use dx_crossdoc::{SlotDoc, Workflow, check_rules, check_shared, slot_status};
use std::collections::BTreeMap;

/// Builds the case result: assigns documents to slots by their type, checks
/// slots, compares shared values and runs the workflow's rules.
pub fn assemble(case_id: &str, wf: &Workflow, mut documents: Vec<CaseDocument>) -> CaseResult {
    let mut assigned: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut unassigned = Vec::new();
    for d in documents.iter_mut() {
        let label = d
            .result
            .as_ref()
            .and_then(|r| r.classification.as_ref())
            .or(d.segment.classification.as_ref())
            .map(|c| c.label.clone());
        let slot = match (&d.slot, label) {
            (Some(s), _) if wf.slots.iter().any(|x| &x.id == s) => Some(s.clone()),
            (_, Some(l)) => wf.slot_for(&l, &assigned).map(|s| s.id.clone()),
            _ => None,
        };
        match slot {
            Some(s) => {
                assigned.entry(s.clone()).or_default().push(d.id.clone());
                d.slot = Some(s);
            }
            None => unassigned.push(d.id.clone()),
        }
    }
    let slots = slot_status(wf, &assigned);
    let slot_docs: Vec<SlotDoc<'_>> = documents
        .iter()
        .filter_map(|d| Some(SlotDoc { slot: d.slot.as_deref()?, document_id: &d.id, result: d.result.as_ref()? }))
        .collect();
    let flags = check_shared(wf, &slot_docs);
    let rule_checks = check_rules(&wf.rules, &slot_docs);
    let missing_required = slots.iter().any(|s| !s.ok);
    let review = flags.iter().any(|f| {
        matches!(f.status, FlagStatus::Mismatch | FlagStatus::PartialMatch | FlagStatus::NotComparable) && f.severity != Severity::Low
            || (f.status != FlagStatus::Missing && !f.confirmed)
    }) || rule_checks.iter().any(|r| !r.passed)
        || documents.iter().any(|d| d.result.as_ref().is_none_or(|r| !r.needs_review.is_empty()))
        || !unassigned.is_empty();
    let status = if missing_required {
        CaseStatus::Incomplete
    } else if review {
        CaseStatus::NeedsReview
    } else {
        CaseStatus::Complete
    };
    CaseResult { case_id: case_id.to_string(), workflow: wf.id.clone(), status, documents, slots, flags, rule_checks, unassigned }
}

#[cfg(test)]
mod tests;
