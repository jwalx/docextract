#!/usr/bin/env python3
"""Case-level scoring: cross-document flags, completeness, rules and overall status.

    python eval/score_cases.py --pred predictions/cases/ --split test [--out report.json]

Prediction: one file per case, <case_id>.json, holding DocExtract's case result
(GET /v1/cases/{id}): {"status": ..., "flags": [{"concept", "status"}, ...],
"completeness": {"missing_required": [...], "unknown_documents": [...]},
"rules": [{"rule", "passed"}]}. Document ids in completeness may be the dataset's
doc ids or file names; both are accepted.

Flag accuracy compares the status per concept (match, partial_match, mismatch,
missing, not_comparable). "Issue detection" treats mismatch, missing and
not_comparable as positives and reports precision/recall/F1, which is the
number that matters for review workload and missed problems.
"""
from __future__ import annotations

import argparse
import glob
import json
import os
import sys
from collections import Counter, defaultdict

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from common import ROOT, prf  # noqa: E402

ISSUE = {"mismatch", "missing", "not_comparable"}


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--pred", required=True)
    ap.add_argument("--root", default=ROOT)
    ap.add_argument("--split", default="test")
    ap.add_argument("--workflow")
    ap.add_argument("--out")
    a = ap.parse_args()
    cases = []
    for p in sorted(glob.glob(os.path.join(a.root, "data", "cases", "*.json"))):
        c = json.load(open(p))
        if a.split and c["split"] not in a.split.split(","):
            continue
        if a.workflow and c["workflow"] not in a.workflow.split(","):
            continue
        cases.append(c)
    status_pairs, flag_pairs = [], []
    det = Counter()
    det_by_kind = defaultdict(Counter)
    rules_ok = rules_n = comp_ok = unk_tp = unk_fn = unk_fp = 0
    by_wf = defaultdict(lambda: [0, 0])
    by_scen = defaultdict(lambda: [0, 0])
    missing = 0
    for c in cases:
        exp = c["expected"]
        pp = os.path.join(a.pred, c["case_id"] + ".json")
        pred = json.load(open(pp)) if os.path.exists(pp) else None
        if pred is None:
            missing += 1
            pred = {}
        status_pairs.append((exp["status"], pred.get("status", "none")))
        ok_case = exp["status"] == pred.get("status")
        by_wf[c["workflow"]][0] += 1
        by_wf[c["workflow"]][1] += ok_case
        by_scen[c["scenario"]][0] += 1
        by_scen[c["scenario"]][1] += ok_case
        pflags = {f.get("concept"): f.get("status") for f in pred.get("flags", [])}
        for f in exp["flags"]:
            ps = pflags.get(f["concept"], "none")
            flag_pairs.append((f["status"], ps))
            g_issue, p_issue = f["status"] in ISSUE, ps in ISSUE
            key = "tp" if g_issue and p_issue else "fn" if g_issue else "fp" if p_issue else "tn"
            det[key] += 1
            det_by_kind[f["kind"]][key] += 1
        prules = {r.get("rule"): r.get("passed") for r in pred.get("rules", [])}
        for r in exp["rules"]:
            if r["passed"] is None:
                continue
            rules_n += 1
            rules_ok += int(prules.get(r["rule"]) == r["passed"])
        pc = pred.get("completeness", {})
        comp_ok += int(sorted(pc.get("missing_required", [])) == sorted(exp["completeness"]["missing_required"]))
        gu = set(exp["completeness"]["unknown_documents"])
        pu = {os.path.splitext(os.path.basename(str(x)))[0].split("__")[0] for x in pc.get("unknown_documents", [])}
        unk_tp += len(gu & pu)
        unk_fn += len(gu - pu)
        unk_fp += len(pu - gu)
    acc = lambda pairs: round(sum(g == p for g, p in pairs) / len(pairs), 4) if pairs else None
    rep = {"cases": len(cases), "predictions_missing": missing,
           "status_accuracy": acc(status_pairs),
           "status_confusion": {f"{g}->{p}": v for (g, p), v in Counter(status_pairs).items()},
           "flag_status_accuracy": acc(flag_pairs), "flags": len(flag_pairs),
           "flag_confusion": {f"{g}->{p}": v for (g, p), v in sorted(Counter(flag_pairs).items())},
           "issue_detection": prf(det["tp"], det["fp"], det["fn"]),
           "issue_detection_by_kind": {k: prf(v["tp"], v["fp"], v["fn"]) for k, v in det_by_kind.items()},
           "rule_accuracy": round(rules_ok / rules_n, 4) if rules_n else None,
           "completeness_accuracy": round(comp_ok / len(cases), 4) if cases else None,
           "unknown_document_detection": prf(unk_tp, unk_fp, unk_fn),
           "status_accuracy_by_workflow": {k: round(v[1] / v[0], 4) for k, v in by_wf.items()},
           "status_accuracy_by_scenario": {k: round(v[1] / v[0], 4) for k, v in sorted(by_scen.items())}}
    if a.out:
        json.dump(rep, open(a.out, "w"), indent=1)
    print(f"cases {len(cases)} (missing predictions {missing})  status accuracy {rep['status_accuracy']}")
    print(f"flag status accuracy {rep['flag_status_accuracy']} over {len(flag_pairs)} flags")
    d = rep["issue_detection"]
    print(f"issue detection P {d['precision']} R {d['recall']} F1 {d['f1']}   rules {rep['rule_accuracy']}   "
          f"completeness {rep['completeness_accuracy']}")


if __name__ == "__main__":
    main()
