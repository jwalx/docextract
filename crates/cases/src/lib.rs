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
use dx_crossdoc::{CaseInput, Workflow, check_case};

/// Builds the case result from its documents: assigns them to the
/// workflow's slots by type, compares shared values, runs the rules and sets
/// the status (see [`dx_crossdoc`]).
pub fn assemble(
    case_id: &str,
    wf: &Workflow,
    case_date: Option<&str>,
    mut documents: Vec<CaseDocument>,
) -> CaseResult {
    let inputs: Vec<CaseInput> = documents
        .iter()
        .map(|d| {
            let label = d
                .result
                .as_ref()
                .and_then(|r| r.classification.as_ref())
                .or(d.segment.classification.as_ref())
                .map(|c| c.label.clone())
                .unwrap_or_else(|| Classification::UNKNOWN.to_string());
            CaseInput {
                document_id: d.id.clone(),
                label,
                slot: d.slot.clone(),
                data: d
                    .result
                    .as_ref()
                    .map(|r| r.data.clone())
                    .unwrap_or(serde_json::Value::Null),
                fields: d
                    .result
                    .as_ref()
                    .map(|r| r.fields.clone())
                    .unwrap_or_default(),
            }
        })
        .collect();
    let mut result = check_case(wf, case_id, case_date, &inputs);
    for d in documents.iter_mut() {
        if d.slot.is_none() {
            let label = inputs
                .iter()
                .find(|i| i.document_id == d.id)
                .map(|i| i.label.as_str())
                .unwrap_or("");
            d.slot = wf.slot_for(label).map(|s| s.slot.clone());
        }
    }
    result.documents = documents;
    result
}

#[cfg(test)]
mod tests;
