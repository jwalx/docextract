#!/usr/bin/env python3
"""Write noisy-oracle predictions so the scorers can be tried before DocExtract runs.

    python eval/make_fake_predictions.py --out /tmp/fake_preds --noise 0.05
    python eval/score_extraction.py --pred /tmp/fake_preds
    python eval/score_classification.py --pred /tmp/fake_preds --include-bundles
    python eval/score_cases.py --pred /tmp/fake_preds/cases

With --noise 0 every score should be 1.0 (a self-test of the scorers).
"""
from __future__ import annotations

import argparse
import zlib
import datetime as dt
import glob
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from common import ROOT, load_gold, load_index, stem  # noqa: E402
from crosscheck import check_case  # noqa: E402
from oracle import noisy_label, perturb  # noqa: E402

import yaml  # noqa: E402


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", required=True)
    ap.add_argument("--root", default=ROOT)
    ap.add_argument("--noise", type=float, default=0.05)
    ap.add_argument("--label-noise", type=float, default=None)
    a = ap.parse_args()
    ln = a.noise if a.label_noise is None else a.label_noise
    os.makedirs(os.path.join(a.out, "cases"), exist_ok=True)
    rows = load_index(a.root, include_bundles=True)
    labels = sorted({r["label"] for r in rows if r["label"] != "bundle"})
    extracted = {}
    for i, r in enumerate(rows):
        g = load_gold(r["gold"], a.root)
        seed = zlib.crc32(r["file"].encode()) if a.noise else 0
        if r["label"] == "bundle":
            pred = {"segments": [{"pages": s["pages"], "label": noisy_label(s["label"], labels, ln, seed + k)}
                                 for k, s in enumerate(g["segments"])]}
        else:
            lab = noisy_label(g["label"], labels, ln, seed)
            data = perturb(g["data"], a.noise, seed) if g["data"] is not None and a.noise else g["data"]
            fields = {k: {"page": b["page"], "bbox": b["bbox"]} for k, b in g["fields"].items()} if r["variant"] == "clean_digital" else {}
            pred = {"document_id": r["doc_id"], "classification": {"label": lab}, "data": data, "fields": fields}
            if r["variant"] == "clean_digital":
                extracted[r["doc_id"]] = (lab, data)
        with open(os.path.join(a.out, stem(r["file"]) + ".json"), "w") as f:
            json.dump(pred, f)
    wfs = {os.path.basename(p)[:-5]: yaml.safe_load(open(p)) for p in glob.glob(os.path.join(a.root, "workflows", "*.yaml"))}
    for p in glob.glob(os.path.join(a.root, "data", "cases", "*.json")):
        c = json.load(open(p))
        docs = []
        for d in c["documents"]:
            lab, data = extracted[d["doc_id"]]
            docs.append({"doc_id": d["doc_id"], "label": lab, "data": data})
        res = check_case(wfs[c["workflow"]], dt.date.fromisoformat(c["case_date"]), docs)
        json.dump(res, open(os.path.join(a.out, "cases", c["case_id"] + ".json"), "w"))
    print(f"wrote {len(rows)} predictions and {len(glob.glob(os.path.join(a.out, 'cases', '*.json')))} case results to {a.out}")


if __name__ == "__main__":
    main()
