#!/usr/bin/env python3
"""SROIE (zzzDavid/ICDAR-2019-SROIE mirror) -> DocExtract test layout (sroie_receipt schema).

    python public/download.py sroie --dest ~/docextract-public --accept-licence sroie
    python public/convert_sroie.py --src ~/docextract-public/sroie/repo/data --out ~/docextract-public/sroie_eval

Expects <src>/img/<name>.jpg and <src>/key/<name>.json ({"company", "date", "address", "total"});
the mirror's test folder layout is used when present. Licence of the images is unclear: research use only.
"""
from __future__ import annotations

import argparse
import glob
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "eval"))
from convert_common import Writer  # noqa: E402
from normalize import to_date, to_number  # noqa: E402


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--src", required=True)
    ap.add_argument("--out", required=True)
    a = ap.parse_args()
    w = Writer(a.out, "sroie", ["sroie_receipt"])
    keys = sorted(glob.glob(os.path.join(a.src, "**", "key", "*.json"), recursive=True))
    for k in keys:
        name = os.path.splitext(os.path.basename(k))[0]
        imgs = glob.glob(os.path.join(os.path.dirname(os.path.dirname(k)), "img", name + ".*"))
        if not imgs:
            continue
        g = json.load(open(k, encoding="utf-8", errors="replace"))
        d = to_date(g.get("date", "").replace("-", "/")) or to_date(g.get("date"))
        data = {"company": g.get("company"), "address": g.get("address"), "date": d.isoformat() if d else None,
                "total": to_number(g.get("total"))}
        split = "test" if "test" in k.lower() else "dev"
        w.add(f"SROIE-{name}", imgs[0], os.path.splitext(imgs[0])[1].lower(), "sroie_receipt", "sroie_receipt", data, split,
              {"raw_date": g.get("date")})
    w.close()


if __name__ == "__main__":
    main()
