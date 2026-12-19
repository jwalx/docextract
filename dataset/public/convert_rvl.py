#!/usr/bin/env python3
"""Stream a balanced sample of RVL-CDIP's test split as a classification set.

    pip install datasets pillow
    python public/convert_rvl.py --out ~/docextract-public/rvl_eval --per-class 25 --accept-licence
    python eval/score_classification.py --root ~/docextract-public/rvl_eval --pred <preds> --split test

Labels follow public/rvl_label_map.yaml: "invoice" maps to the catalog's invoice,
every other class to "unknown", so this measures how often real, old, noisy scans
of other document kinds are wrongly forced into a catalog type. Licence unclear
(Legacy Tobacco Document Library): research use; do not redistribute.
"""
from __future__ import annotations

import argparse
import io
import os
import sys
from collections import Counter

import yaml

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from convert_common import HERE, Writer  # noqa: E402

CLASSES = ["letter", "form", "email", "handwritten", "advertisement", "scientific report", "scientific publication",
           "specification", "file folder", "news article", "budget", "invoice", "presentation", "questionnaire", "resume", "memo"]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", required=True)
    ap.add_argument("--per-class", type=int, default=25)
    ap.add_argument("--repo", default="aharley/rvl_cdip")
    ap.add_argument("--accept-licence", action="store_true")
    a = ap.parse_args()
    if not a.accept_licence:
        sys.exit("RVL-CDIP's licence is unclear (see public/sources.yaml). Read it, then rerun with --accept-licence.")
    from datasets import load_dataset
    mapping = yaml.safe_load(open(os.path.join(HERE, "rvl_label_map.yaml")))
    ds = load_dataset(a.repo, split="test", streaming=True, trust_remote_code=True)
    w = Writer(a.out, "rvl_cdip")
    seen = Counter()
    for i, ex in enumerate(ds):
        cls = CLASSES[ex["label"]]
        if seen[cls] >= a.per_class:
            if all(seen[c] >= a.per_class for c in CLASSES):
                break
            continue
        seen[cls] += 1
        buf = io.BytesIO()
        ex["image"].convert("L").save(buf, "PNG")
        w.add(f"RVL-{cls.replace(' ', '_')}-{seen[cls]:03d}", buf.getvalue(), ".png", mapping[cls], mapping[cls], None, "test",
              {"true_type": cls})
    w.close()


if __name__ == "__main__":
    main()
