#!/usr/bin/env python3
"""FUNSD (or XFUND with --xfund) -> DocExtract test layout (form_kv schema).

    python public/download.py funsd --dest ~/docextract-public --accept-licence funsd
    unzip ~/docextract-public/funsd/funsd_dataset.zip -d ~/docextract-public/funsd/
    python public/convert_funsd.py --src ~/docextract-public/funsd/dataset --out ~/docextract-public/funsd_eval

Gold: every question entity linked to an answer entity becomes {"key", "value"};
header entities become "headers". Non-commercial research and educational use only.
"""
from __future__ import annotations

import argparse
import glob
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from convert_common import Writer  # noqa: E402


def to_gold(form):
    ents = {e["id"]: e for e in form}
    pairs, headers = [], []
    for e in form:
        if e["label"] == "header" and e["text"].strip():
            headers.append(e["text"].strip())
        if e["label"] != "question":
            continue
        answers = [ents[b] for a, b in e.get("linking", []) if a == e["id"] and b in ents and ents[b]["label"] == "answer"]
        for ans in answers:
            if ans["text"].strip():
                pairs.append({"key": e["text"].strip(), "value": ans["text"].strip()})
    return {"headers": headers, "pairs": pairs}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--src", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--xfund", action="store_true", help="src holds XFUND <lang>.val.json files and image folders")
    a = ap.parse_args()
    w = Writer(a.out, "xfund" if a.xfund else "funsd", ["form_kv"])
    if a.xfund:
        for jf in sorted(glob.glob(os.path.join(a.src, "*.json"))):
            doc = json.load(open(jf))
            for d in doc["documents"]:
                img = os.path.join(a.src, d["img"]["fname"])
                if os.path.exists(img):
                    w.add(f"XFUND-{d['id']}", img, os.path.splitext(img)[1], "form_kv", "form_kv", to_gold(d["document"]),
                          "test" if ".val." in jf else "dev")
    else:
        for split_dir, split in (("testing_data", "test"), ("training_data", "dev")):
            for jf in sorted(glob.glob(os.path.join(a.src, split_dir, "annotations", "*.json"))):
                name = os.path.splitext(os.path.basename(jf))[0]
                img = os.path.join(a.src, split_dir, "images", name + ".png")
                w.add(f"FUNSD-{split}-{name}", img, ".png", "form_kv", "form_kv", to_gold(json.load(open(jf))["form"]), split)
    w.close()


if __name__ == "__main__":
    main()
