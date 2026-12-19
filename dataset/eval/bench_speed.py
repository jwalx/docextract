#!/usr/bin/env python3
"""Speed benchmark: per-page latency percentiles and throughput under concurrent requests.

Against the HTTP API:
    python eval/bench_speed.py --api http://localhost:8000 --endpoint extract --concurrency 1,2,4,8 \
        --split test --variant clean_digital,clean_scan --limit 60 --out bench.json

Against the CLI (one process per file):
    python eval/bench_speed.py --cmd "docextract extract {file} --schema {schema} -o {out}" --concurrency 1,2 --limit 20

For each concurrency level it sends the same sample of files (round-robin, so the
mix of page counts is identical across levels) after --warmup unmeasured requests,
and reports:
  - request latency p50/p90/p95/p99 and mean (ms)
  - per-page latency = request latency / pages, with the same percentiles
  - throughput in pages/s and documents/s over the wall-clock of the level
  - error count, and server-side stage timings (timings_ms) if the response has them
  - the same numbers split by input variant (digital vs scanned vs photo ...)
Run it on the reference machine (8 cores, 16 GB, no GPU) for numbers comparable to the design doc's targets.
"""
from __future__ import annotations

import argparse
import json
import os
import platform
import shlex
import subprocess
import sys
import tempfile
import time
from collections import defaultdict
from concurrent.futures import ThreadPoolExecutor

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from common import ROOT, get_json, load_index, percentile, post_multipart  # noqa: E402


def summarise(samples, wall):
    lat = [s["ms"] for s in samples if s["ok"]]
    ppl = [s["ms"] / s["pages"] for s in samples if s["ok"]]
    pages = sum(s["pages"] for s in samples if s["ok"])
    pct = lambda v: {f"p{p}": round(percentile(v, p), 1) if v else None for p in (50, 90, 95, 99)}
    out = {"requests": len(samples), "errors": sum(1 for s in samples if not s["ok"]), "pages": pages,
           "wall_s": round(wall, 2), "latency_ms": {**pct(lat), "mean": round(sum(lat) / len(lat), 1) if lat else None},
           "per_page_ms": {**pct(ppl), "mean": round(sum(ppl) / len(ppl), 1) if ppl else None},
           "throughput_pages_per_s": round(pages / wall, 3) if wall else None,
           "throughput_docs_per_s": round(len(lat) / wall, 3) if wall else None}
    stages = defaultdict(list)
    for s in samples:
        for k, v in (s.get("timings") or {}).items():
            if isinstance(v, (int, float)):
                stages[k].append(v / s["pages"])
    if stages:
        out["server_stage_ms_per_page"] = {k: {"p50": round(percentile(v, 50), 1), "p95": round(percentile(v, 95), 1)}
                                           for k, v in stages.items()}
    return out


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--api")
    ap.add_argument("--endpoint", default="extract", choices=["extract", "process", "classify", "parse"])
    ap.add_argument("--cmd", help="CLI template with {file} {schema} {type} {out}")
    ap.add_argument("--root", default=ROOT)
    ap.add_argument("--split", default="test")
    ap.add_argument("--variant", default="clean_digital,clean_scan,noisy,photo")
    ap.add_argument("--workflow")
    ap.add_argument("--concurrency", default="1,2,4")
    ap.add_argument("--limit", type=int, default=40, help="requests per concurrency level")
    ap.add_argument("--warmup", type=int, default=2)
    ap.add_argument("--mode", default="accurate")
    ap.add_argument("--timeout", type=int, default=1800)
    ap.add_argument("--api-key")
    ap.add_argument("--out")
    a = ap.parse_args()
    if not a.api and not a.cmd:
        ap.error("give --api or --cmd")
    rows = [r for r in load_index(a.root, a.split, a.variant, a.workflow) if r["label"] != "unknown"]
    rows.sort(key=lambda r: (r["variant"], r["file"]))
    # interleave variants so every level sees the same mix
    by_v = defaultdict(list)
    for r in rows:
        by_v[r["variant"]].append(r)
    mix, i = [], 0
    while len(mix) < a.limit + a.warmup and any(by_v.values()):
        for v in sorted(by_v):
            if by_v[v] and i < len(by_v[v]):
                mix.append(by_v[v][i])
        i += 1
        if all(i >= len(x) for x in by_v.values()):
            break
    mix = mix[: a.limit + a.warmup]
    hdr = {"X-API-Key": a.api_key} if a.api_key else {}

    def call(r):
        path = os.path.join(a.root, r["file"])
        t0 = time.perf_counter()
        timings = None
        if a.api:
            fields = {"mode": a.mode}
            if a.endpoint == "extract":
                fields["type"] = r["doc_type"]
            code, body = post_multipart(f"{a.api.rstrip('/')}/v1/{a.endpoint}", path, fields, hdr, a.timeout)
            ok = code == 200
            if ok and isinstance(body, dict):
                timings = body.get("timings_ms")
        else:
            with tempfile.TemporaryDirectory() as td:
                cmd = a.cmd.format(file=shlex.quote(path), schema=shlex.quote(os.path.join(a.root, "schemas", r["doc_type"] + ".json")),
                                   type=r["doc_type"], out=shlex.quote(os.path.join(td, "out.json")))
                ok = subprocess.run(cmd, shell=True, capture_output=True, timeout=a.timeout).returncode == 0
        return {"ms": (time.perf_counter() - t0) * 1000, "ok": ok, "pages": r["pages"], "variant": r["variant"], "timings": timings}

    if a.api:
        code, _ = get_json(a.api.rstrip("/") + "/healthz", hdr, 10)
        print(f"healthz -> {code}")
    report = {"target": a.api or a.cmd, "endpoint": a.endpoint if a.api else "cli", "mode": a.mode,
              "client_machine": {"platform": platform.platform(), "cpus": os.cpu_count()},
              "sample": {"requests": len(mix) - a.warmup, "variants": sorted({r["variant"] for r in mix})}, "levels": {}}
    for conc in [int(x) for x in a.concurrency.split(",")]:
        for r in mix[: a.warmup]:
            call(r)
        t0 = time.perf_counter()
        with ThreadPoolExecutor(conc) as ex:
            samples = list(ex.map(call, mix[a.warmup:]))
        wall = time.perf_counter() - t0
        lvl = summarise(samples, wall)
        byv = defaultdict(list)
        for s in samples:
            byv[s["variant"]].append(s)
        lvl["by_variant_per_page_ms"] = {v: summarise(ss, wall)["per_page_ms"] for v, ss in byv.items()}
        report["levels"][str(conc)] = lvl
        print(f"concurrency {conc}: {lvl['pages']} pages in {lvl['wall_s']} s  ->  {lvl['throughput_pages_per_s']} pages/s, "
              f"per-page p50 {lvl['per_page_ms']['p50']} ms p95 {lvl['per_page_ms']['p95']} ms, "
              f"request p95 {lvl['latency_ms']['p95']} ms, errors {lvl['errors']}")
    if a.out:
        json.dump(report, open(a.out, "w"), indent=1)


if __name__ == "__main__":
    main()
