#!/usr/bin/env python3
"""CORD v2 parquet -> DocExtract test layout (receipt schema).

    pip install pyarrow
    python public/download.py cord_v2 --dest ~/docextract-public
    python public/convert_cord.py --src ~/docextract-public/cord_v2 --out ~/docextract-public/cord_eval
    python eval/score_extraction.py --root ~/docextract-public/cord_eval --pred <preds> --split test

Prices in CORD are Indonesian rupiah written with "." or "," as thousands
separators; they are converted to plain numbers (digits only).
"""
from __future__ import annotations

import argparse
import glob
import json
import os
import re
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from convert_common import Writer  # noqa: E402


def num(v):
    if v is None:
        return None
    if isinstance(v, list):
        v = v[0] if v else None
        if v is None:
            return None
    neg = str(v).strip().startswith("-")
    d = re.sub(r"\D", "", str(v))
    return (-1 if neg else 1) * float(d) if d else None


def to_gold(gt):
    p = gt.get("gt_parse", gt)
    menu = p.get("menu") or []
    if isinstance(menu, dict):
        menu = [menu]
    items = []
    for m in menu:
        nm = m.get("nm")
        items.append({"name": " ".join(nm) if isinstance(nm, list) else nm, "quantity": num(m.get("cnt")), "price": num(m.get("price"))})
    sub = p.get("sub_total") or {}
    tot = p.get("total") or {}
    if isinstance(sub, list):
        sub = sub[0] if sub else {}
    if isinstance(tot, list):
        tot = tot[0] if tot else {}
    return {"line_items": items, "subtotal": num(sub.get("subtotal_price")), "tax": num(sub.get("tax_price")),
            "service_charge": num(sub.get("service_price")), "discount": num(sub.get("discount_price")),
            "total": num(tot.get("total_price")), "cash": num(tot.get("cashprice")), "change": num(tot.get("changeprice"))}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--src", required=True)
    ap.add_argument("--out", required=True)
    a = ap.parse_args()
    import pyarrow.parquet as pq
    w = Writer(a.out, "cord_v2", ["receipt"])
    for f in sorted(glob.glob(os.path.join(a.src, "data", "*.parquet"))):
        split = "dev" if "validation" in f else "test"
        t = pq.read_table(f).to_pylist()
        for i, row in enumerate(t):
            img = row["image"]["bytes"]
            gt = json.loads(row["ground_truth"])
            w.add(f"CORD-{split}-{i:04d}", img, ".png" if img[:4] == b"\x89PNG" else ".jpg", "receipt", "receipt", to_gold(gt), split)
    w.close()


if __name__ == "__main__":
    main()
