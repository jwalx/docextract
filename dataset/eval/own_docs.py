#!/usr/bin/env python3
"""Run your own documents through a DocExtract server and time them.

    python eval/own_docs.py --api http://localhost:8000 --api-key KEY --src ~/samples --out own/ --concurrency 4

Every PDF, TIFF, PNG or JPEG under --src goes to POST /v1/process (split,
classify, extract). Each result is saved as <name>.json in --out for you to
check by eye, and summary.json gives pages, seconds and pages per minute, plus
how many documents came back unknown or with fields marked for review. No
labels are needed. If you have checked answers in the dataset's layout
(data/index/files.jsonl and data/gold/), score them with score_extraction.py
instead.
"""
from __future__ import annotations

import argparse
import json
import os
import sys
import time
from concurrent.futures import ThreadPoolExecutor

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from common import post_multipart  # noqa: E402

EXTS = (".pdf", ".tif", ".tiff", ".png", ".jpg", ".jpeg")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--api", required=True)
    ap.add_argument("--api-key")
    ap.add_argument("--src", required=True, help="folder of your documents")
    ap.add_argument("--out", required=True)
    ap.add_argument("--mode", default="accurate")
    ap.add_argument("--concurrency", type=int, default=4)
    ap.add_argument("--timeout", type=int, default=3600, help="seconds to wait for one file")
    a = ap.parse_args()
    files = sorted(
        os.path.join(d, f)
        for d, _, fs in os.walk(a.src)
        for f in fs
        if f.lower().endswith(EXTS)
    )
    if not files:
        sys.exit(f"no PDF, TIFF, PNG or JPEG files under {a.src}")
    os.makedirs(a.out, exist_ok=True)
    hdr = {"X-API-Key": a.api_key} if a.api_key else {}
    api = a.api.rstrip("/")

    def one(path):
        t0 = time.perf_counter()
        try:
            code, body = post_multipart(f"{api}/v1/process", path, {"mode": a.mode}, hdr, timeout=a.timeout)
        except Exception as e:  # a timeout or a dropped connection fails this file, not the run
            code, body = None, {"_error": str(e)}
        secs = time.perf_counter() - t0
        name = os.path.splitext(os.path.relpath(path, a.src))[0].replace(os.sep, "__")
        json.dump(body, open(os.path.join(a.out, name + ".json"), "w"), indent=1)
        docs = body.get("segments", []) if isinstance(body, dict) else []
        pages = sum(len(d.get("pages") or []) for d in docs) or None
        labels = [d.get("label") for d in docs]
        review = sum(len((d.get("result") or {}).get("needs_review") or []) for d in docs)
        return {"file": os.path.relpath(path, a.src), "ok": code == 200, "status": code, "seconds": round(secs, 1),
                "pages": pages, "documents": len(docs), "labels": labels, "fields_for_review": review}

    t0 = time.perf_counter()
    with ThreadPoolExecutor(a.concurrency) as ex:
        rows = list(ex.map(one, files))
    wall = time.perf_counter() - t0
    ok = [r for r in rows if r["ok"]]
    pages = sum(r["pages"] or 0 for r in ok)
    summary = {
        "files": len(rows), "ok": len(ok), "errors": len(rows) - len(ok),
        "pages": pages, "wall_seconds": round(wall, 1),
        "pages_per_minute": round(pages / wall * 60, 2) if wall and pages else None,
        "documents_unknown": sum(r["labels"].count("unknown") for r in ok),
        "fields_for_review": sum(r["fields_for_review"] for r in ok),
        "concurrency": a.concurrency, "files_detail": rows,
    }
    json.dump(summary, open(os.path.join(a.out, "summary.json"), "w"), indent=1)
    print(f"own documents: {len(ok)}/{len(rows)} ok, {pages} pages in {wall:.0f} s"
          f" ({summary['pages_per_minute']} pages/min), {summary['documents_unknown']} unknown,"
          f" {summary['fields_for_review']} fields for review -> {a.out}")


if __name__ == "__main__":
    main()
