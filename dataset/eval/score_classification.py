#!/usr/bin/env python3
"""Page-level classification accuracy, confusion matrix and document splitting.

    python eval/score_classification.py --pred predictions/ --split test [--include-bundles] [--out report.json]

A prediction file may hold:
  - {"segments": [{"pages": [1, 2], "label": "invoice"}, ...]}   (POST /v1/classify or /v1/process), or
  - {"classification": {"label": "invoice"}}                     (POST /v1/extract with classification), or
  - {"label": "invoice"}
Every page of the file gets the label of the segment that covers it. Out-of-catalogue
documents are expected as "unknown". For bundles (several documents in one PDF)
the script also scores the split: boundary precision/recall/F1 and the share of
documents whose page range and label are both exactly right.
"""
from __future__ import annotations

import argparse
import csv
import json
import os
import sys
from collections import Counter, defaultdict

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from common import ROOT, load_gold, load_index, load_prediction, prf  # noqa: E402


def page_labels_from_pred(pred, n_pages):
    if pred is None:
        return [None] * n_pages, None
    segs = pred.get("segments")
    if segs:
        out = [None] * n_pages
        for s in segs:
            for p in s.get("pages", []):
                if 1 <= p <= n_pages:
                    out[p - 1] = s.get("label")
        return out, [sorted(s.get("pages", [])) for s in segs]
    lab = (pred.get("classification") or {}).get("label") or pred.get("label")
    return [lab] * n_pages, None


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--pred", required=True)
    ap.add_argument("--root", default=ROOT)
    ap.add_argument("--split", default="test")
    ap.add_argument("--variant")
    ap.add_argument("--include-bundles", action="store_true")
    ap.add_argument("--out")
    ap.add_argument("--confusion-csv")
    a = ap.parse_args()
    rows = load_index(a.root, a.split, a.variant, include_bundles=a.include_bundles)
    pairs, by_variant, missing = [], defaultdict(lambda: [0, 0]), 0
    seg = {"tp": 0, "fp": 0, "fn": 0, "docs": 0, "docs_exact": 0}
    for r in rows:
        gold = load_gold(r["gold"], a.root)
        n = gold["pages"]
        pred = load_prediction(a.pred, r["file"])
        if pred is None:
            missing += 1
        labels, pred_segs = page_labels_from_pred(pred, n)
        for pl, lab in zip(gold["page_labels"], labels):
            pairs.append((pl["label"], lab or "none"))
            by_variant[r["variant"]][0] += 1
            by_variant[r["variant"]][1] += int(pl["label"] == lab)
        if r["label"] == "bundle":
            gstarts = {s["pages"][0] for s in gold["segments"]} - {1}
            psegs = pred_segs or [list(range(1, n + 1))]
            pstarts = {s[0] for s in psegs if s} - {1}
            seg["tp"] += len(gstarts & pstarts)
            seg["fp"] += len(pstarts - gstarts)
            seg["fn"] += len(gstarts - pstarts)
            plab = {tuple(s.get("pages", [])): s.get("label") for s in (pred or {}).get("segments", [])}
            for s in gold["segments"]:
                seg["docs"] += 1
                seg["docs_exact"] += int(plab.get(tuple(s["pages"])) == s["label"])
    labels = sorted({g for g, _ in pairs} | {p for _, p in pairs})
    conf = Counter(pairs)
    per = {}
    f1s = []
    for lab in sorted({g for g, _ in pairs}):
        tp = conf[(lab, lab)]
        fp = sum(v for (g, p), v in conf.items() if p == lab and g != lab)
        fn = sum(v for (g, p), v in conf.items() if g == lab and p != lab)
        per[lab] = prf(tp, fp, fn)
        f1s.append(per[lab]["f1"])
    acc = sum(1 for g, p in pairs if g == p) / len(pairs) if pairs else 0
    top_conf = [{"gold": g, "pred": p, "pages": v} for (g, p), v in conf.most_common() if g != p][:25]
    rep = {"pages": len(pairs), "files": len(rows), "predictions_missing": missing, "accuracy": round(acc, 4),
           "macro_f1": round(sum(f1s) / len(f1s), 4) if f1s else None, "per_label": per,
           "unknown": per.get("unknown"),
           "accuracy_by_variant": {k: round(v[1] / v[0], 4) for k, v in sorted(by_variant.items())},
           "top_confusions": top_conf,
           "confusion_matrix": {"labels": labels, "rows": [[conf[(g, p)] for p in labels] for g in labels]}}
    if a.include_bundles:
        b = prf(seg["tp"], seg["fp"], seg["fn"])
        rep["splitting"] = {"boundary": b, "documents": seg["docs"],
                            "document_exact_rate": round(seg["docs_exact"] / seg["docs"], 4) if seg["docs"] else None}
    if a.out:
        json.dump(rep, open(a.out, "w"), indent=1)
    if a.confusion_csv:
        with open(a.confusion_csv, "w", newline="") as f:
            w = csv.writer(f)
            w.writerow(["gold \\ pred"] + labels)
            for g in labels:
                w.writerow([g] + [conf[(g, p)] for p in labels])
    print(f"pages {len(pairs)}  accuracy {rep['accuracy']}  macro-F1 {rep['macro_f1']}  missing predictions {missing}")
    if rep["unknown"]:
        print(f"unknown: P {rep['unknown']['precision']} R {rep['unknown']['recall']}")
    print("by variant: " + ", ".join(f"{k}={v}" for k, v in rep["accuracy_by_variant"].items()))
    if "splitting" in rep:
        s = rep["splitting"]
        print(f"splitting: boundary F1 {s['boundary']['f1']}  documents exact {s['document_exact_rate']}")
    for c in top_conf[:8]:
        print(f"  {c['gold']} -> {c['pred']}: {c['pages']}")


if __name__ == "__main__":
    main()
