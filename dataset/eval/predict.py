#!/usr/bin/env python3
"""Run a DocExtract server over the dataset and save predictions for the scorers.

    # extraction with the known type's schema (isolates extraction from classification)
    python eval/predict.py extract --api http://localhost:8000 --out preds/ --split test
    # classify + extract (what a real inbox does); also covers bundles
    python eval/predict.py process --api http://localhost:8000 --out preds/ --split test --include-bundles
    # classification only
    python eval/predict.py classify --api http://localhost:8000 --out preds/ --split test --include-bundles
    # whole cases through the case API
    python eval/predict.py cases --api http://localhost:8000 --out preds/cases/ --split test --variant clean_digital

Endpoints and field names follow the DocExtract design doc (POST /v1/extract with
file + schema/type + mode; /v1/process; /v1/classify; POST /v1/cases {workflow};
POST /v1/cases/{id}/documents; GET /v1/cases/{id}). If the built API names
things differently, change FORM_* below; nothing else depends on them.
"""
from __future__ import annotations

import argparse
import glob
import json
import os
import sys
import time
from concurrent.futures import ThreadPoolExecutor

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from common import ROOT, get_json, load_gold, load_index, post_json, post_multipart, stem  # noqa: E402

FORM_TYPE = "type"      # catalog type id for /v1/extract
FORM_MODE = "mode"


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("task", choices=["extract", "process", "classify", "cases"])
    ap.add_argument("--api", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--root", default=ROOT)
    ap.add_argument("--split", default="test")
    ap.add_argument("--variant")
    ap.add_argument("--workflow")
    ap.add_argument("--mode", default="accurate")
    ap.add_argument("--include-bundles", action="store_true")
    ap.add_argument("--concurrency", type=int, default=1)
    ap.add_argument("--api-key")
    ap.add_argument("--skip-existing", action="store_true")
    ap.add_argument("--send-schema", action="store_true",
                    help="extract: send <root>/schemas/<doc_type>.json as the schema instead of the type id "
                         "(for public datasets whose types are not in the server's catalog)")
    a = ap.parse_args()
    os.makedirs(a.out, exist_ok=True)
    hdr = {"X-API-Key": a.api_key} if a.api_key else {}
    api = a.api.rstrip("/")
    if a.task == "cases":
        return run_cases(a, api, hdr)
    rows = load_index(a.root, a.split, a.variant, a.workflow, include_bundles=a.include_bundles and a.task != "extract")
    if a.task == "extract":
        rows = [r for r in rows if r["label"] not in ("unknown", "bundle")]

    def one(r):
        dest = os.path.join(a.out, stem(r["file"]) + ".json")
        if a.skip_existing and os.path.exists(dest):
            return 0
        fields = {FORM_MODE: a.mode}
        if a.task == "extract" and a.send_schema:
            fields["schema"] = open(os.path.join(a.root, "schemas", r["doc_type"] + ".json")).read()
        elif a.task == "extract":
            fields[FORM_TYPE] = r["doc_type"]
        t0 = time.perf_counter()
        code, body = post_multipart(f"{api}/v1/{a.task}", os.path.join(a.root, r["file"]), fields, hdr)
        dt_ms = (time.perf_counter() - t0) * 1000
        if code != 200:
            body = {"_error": code, "_body": body}
        if isinstance(body, dict):
            body["_client_latency_ms"] = round(dt_ms, 1)
        json.dump(body, open(dest, "w"))
        return 1 if code == 200 else -1

    with ThreadPoolExecutor(a.concurrency) as ex:
        res = list(ex.map(one, rows))
    print(f"{a.task}: {sum(1 for x in res if x == 1)} ok, {sum(1 for x in res if x == -1)} errors, "
          f"{sum(1 for x in res if x == 0)} skipped -> {a.out}")


def run_cases(a, api, hdr):
    variant = a.variant or "clean_digital"
    n = 0
    for p in sorted(glob.glob(os.path.join(a.root, "data", "cases", "*.json"))):
        c = json.load(open(p))
        if c["split"] not in a.split.split(",") or (a.workflow and c["workflow"] not in a.workflow.split(",")):
            continue
        code, body = post_json(f"{api}/v1/cases", {"workflow": c["workflow"], "case_date": c["case_date"]}, hdr)
        if code not in (200, 201):
            print(c["case_id"], "could not open case:", code, body)
            continue
        cid = body.get("case_id") or body.get("id")
        for d in c["documents"]:
            f = d["files"].get(variant) or d["files"]["clean_digital"]
            post_multipart(f"{api}/v1/cases/{cid}/documents", os.path.join(a.root, f), {FORM_MODE: a.mode}, hdr)
        code, res = get_json(f"{api}/v1/cases/{cid}", hdr)
        json.dump(res, open(os.path.join(a.out, c["case_id"] + ".json"), "w"))
        n += 1
    print(f"cases: {n} results -> {a.out}")


if __name__ == "__main__":
    main()
