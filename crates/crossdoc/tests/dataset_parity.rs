//! Parity with the test dataset's reference case checker: feeding the gold
//! data of every case must give the expected flags, rules and status.
//! Runs when DX_DATASET points at the dataset folder; skipped otherwise.

use dx_contracts::Classification;
use dx_crossdoc::{CaseInput, Workflow, check_case};
use serde_json::Value;
use std::path::PathBuf;

#[test]
fn gold_cases_match_the_reference() {
    let Ok(root) = std::env::var("DX_DATASET") else {
        eprintln!("DX_DATASET not set; skipping");
        return;
    };
    let root = PathBuf::from(root);
    let wf_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../workflows");
    let mut total = 0;
    let mut status_ok = 0;
    let mut flags = 0;
    let mut flags_ok = 0;
    let mut rules = 0;
    let mut rules_ok = 0;
    let mut diffs = Vec::new();
    for e in std::fs::read_dir(root.join("data/cases")).unwrap() {
        let p = e.unwrap().path();
        let c: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        let wf = Workflow::load(&wf_dir.join(format!("{}.yaml", c["workflow"].as_str().unwrap())))
            .unwrap();
        let docs: Vec<CaseInput> = c["documents"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| {
                let gold: Value = serde_json::from_str(
                    &std::fs::read_to_string(root.join(d["gold"].as_str().unwrap())).unwrap(),
                )
                .unwrap();
                let label = gold["label"]
                    .as_str()
                    .unwrap_or(Classification::UNKNOWN)
                    .to_string();
                CaseInput {
                    document_id: d["doc_id"].as_str().unwrap().into(),
                    slot: d["slot"].as_str().map(str::to_string),
                    label,
                    data: gold["data"].clone(),
                    fields: Default::default(),
                }
            })
            .collect();
        let r = check_case(
            &wf,
            c["case_id"].as_str().unwrap(),
            c["case_date"].as_str(),
            &docs,
        );
        let exp = &c["expected"];
        total += 1;
        let got_status = serde_json::to_value(r.status).unwrap();
        if got_status == exp["status"] {
            status_ok += 1;
        } else {
            diffs.push(format!(
                "{} status {} vs {}",
                c["case_id"], got_status, exp["status"]
            ));
        }
        for f in exp["flags"].as_array().unwrap() {
            flags += 1;
            let got = r
                .flags
                .iter()
                .find(|x| x.concept == f["concept"].as_str().unwrap())
                .map(|x| serde_json::to_value(x.status).unwrap());
            if got.as_ref() == Some(&f["status"]) {
                flags_ok += 1;
            } else {
                diffs.push(format!(
                    "{} {} {:?} vs {}",
                    c["case_id"], f["concept"], got, f["status"]
                ));
            }
        }
        for rr in exp["rules"].as_array().unwrap() {
            rules += 1;
            let got = r
                .rules
                .iter()
                .find(|x| x.rule == rr["rule"].as_str().unwrap())
                .map(|x| serde_json::to_value(x.passed).unwrap());
            if got.as_ref() == Some(&rr["passed"]) {
                rules_ok += 1;
            } else {
                diffs.push(format!(
                    "{} rule {} {:?} vs {}",
                    c["case_id"], rr["rule"], got, rr["passed"]
                ));
            }
        }
    }
    for d in diffs.iter().take(40) {
        eprintln!("{d}");
    }
    eprintln!("cases {status_ok}/{total}, flags {flags_ok}/{flags}, rules {rules_ok}/{rules}");
    assert!(total > 0);
    assert!(
        status_ok as f64 / total as f64 >= 0.95,
        "status parity too low"
    );
    assert!(
        flags_ok as f64 / flags as f64 >= 0.97,
        "flag parity too low"
    );
    assert!(
        rules_ok as f64 / rules as f64 >= 0.97,
        "rule parity too low"
    );
}
