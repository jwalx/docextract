#!/usr/bin/env python3
"""A stand-in for the DocExtract HTTP API, to test predict.py and bench_speed.py.

    python eval/mock_server.py --port 8077 --ms-per-page 300 --noise 0.03 --workers 2

It answers POST /v1/extract, /v1/classify, /v1/process, the /v1/cases endpoints
and GET /healthz with the noisy-oracle result for the uploaded file (looked up by
file name), after sleeping --ms-per-page per page. --workers caps how many
requests are "processed" at once, like DocExtract's page workers, so queueing
under concurrency shows up in the benchmark. Its numbers say nothing about
DocExtract itself.
"""
from __future__ import annotations

import argparse
import datetime as dt
import glob
import json
import os
import random
import sys
import threading
import time
import uuid
import zlib
from email.parser import BytesParser
from email.policy import HTTP
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from common import ROOT, load_gold, load_index, stem  # noqa: E402
from crosscheck import check_case  # noqa: E402
from oracle import noisy_label, perturb  # noqa: E402

import yaml  # noqa: E402

A = None
BY_NAME = {}
LABELS = []
SEM = None
CASES = {}
WFS = {}


def result_for(name):
    r = BY_NAME.get(stem(name))
    if r is None:
        return None, 1
    g = load_gold(r["gold"], A.root)
    seed = zlib.crc32(r["file"].encode())
    with SEM:
        time.sleep(g["pages"] * A.ms_per_page / 1000 * random.uniform(0.8, 1.25))
    if r["label"] == "bundle":
        return {"segments": [{"pages": s["pages"], "label": noisy_label(s["label"], LABELS, A.noise, seed + k)}
                             for k, s in enumerate(g["segments"])]}, g["pages"]
    lab = noisy_label(g["label"], LABELS, A.noise, seed)
    data = perturb(g["data"], A.noise, seed) if g["data"] is not None else None
    ms = int(g["pages"] * A.ms_per_page)
    return {"document_id": r["doc_id"], "classification": {"label": lab, "confidence": 0.9}, "data": data, "fields": {},
            "pages": [{"number": i + 1} for i in range(g["pages"])],
            "timings_ms": {"parse": ms // 5, "extract": ms * 3 // 5, "reread": ms // 5, "total": ms}}, g["pages"]


def parse_multipart(ctype, body):
    """-> {name: (filename, bytes)} using the stdlib e-mail parser (cgi is gone in Python 3.13)."""
    msg = BytesParser(policy=HTTP).parsebytes(b"Content-Type: " + ctype.encode() + b"\r\n\r\n" + body)
    out = {}
    if not msg.is_multipart():
        return out
    for part in msg.iter_parts():
        name = part.get_param("name", header="content-disposition")
        out[name] = (part.get_filename(), part.get_payload(decode=True))
    return out


class H(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def _send(self, code, obj):
        body = json.dumps(obj).encode()
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        if self.path in ("/healthz", "/readyz"):
            return self._send(200, {"ok": True})
        if self.path.startswith("/v1/cases/"):
            cid = self.path.split("/")[3]
            c = CASES.get(cid)
            if not c:
                return self._send(404, {"error": "no such case"})
            docs = [{"doc_id": d["document_id"], "label": d["classification"]["label"], "data": d["data"]} for d in c["docs"]]
            res = check_case(WFS[c["workflow"]], dt.date.fromisoformat(c["case_date"]), docs)
            return self._send(200, {"case_id": cid, **res})
        self._send(404, {"error": "not found"})

    def do_POST(self):
        if self.path == "/v1/cases":
            n = int(self.headers.get("Content-Length", 0))
            body = json.loads(self.rfile.read(n) or b"{}")
            cid = uuid.uuid4().hex[:12]
            CASES[cid] = {"workflow": body["workflow"], "case_date": body.get("case_date") or dt.date.today().isoformat(), "docs": []}
            return self._send(201, {"case_id": cid})
        form = parse_multipart(self.headers.get("Content-Type", ""), self.rfile.read(int(self.headers.get("Content-Length", 0))))
        if "file" not in form:
            return self._send(400, {"error": "file is required"})
        res, _ = result_for(form["file"][0])
        if res is None:
            return self._send(404, {"error": "unknown file (mock knows only dataset files)"})
        if self.path.startswith("/v1/cases/") and self.path.endswith("/documents"):
            cid = self.path.split("/")[3]
            CASES[cid]["docs"].append(res)
            return self._send(200, res)
        if self.path == "/v1/process" and "segments" not in res:
            res = {**res, "segments": [{"pages": [p["number"] for p in res["pages"]], "label": res["classification"]["label"],
                                        "data": res["data"]}]}
        if self.path == "/v1/classify" and "segments" not in res:
            res = {"segments": [{"pages": [p["number"] for p in res["pages"]], "label": res["classification"]["label"]}]}
        self._send(200, res)


def main():
    global A, LABELS, SEM
    ap = argparse.ArgumentParser()
    ap.add_argument("--port", type=int, default=8077)
    ap.add_argument("--root", default=ROOT)
    ap.add_argument("--ms-per-page", type=float, default=300)
    ap.add_argument("--noise", type=float, default=0.03)
    ap.add_argument("--workers", type=int, default=2)
    A = ap.parse_args()
    SEM = threading.Semaphore(A.workers)
    for r in load_index(A.root, include_bundles=True):
        BY_NAME[stem(r["file"])] = r
    LABELS[:] = sorted({r["label"] for r in BY_NAME.values() if r["label"] != "bundle"})
    for p in glob.glob(os.path.join(A.root, "workflows", "*.yaml")):
        WFS[os.path.basename(p)[:-5]] = yaml.safe_load(open(p))
    print(f"mock DocExtract on http://127.0.0.1:{A.port} ({len(BY_NAME)} known files)", flush=True)
    ThreadingHTTPServer(("127.0.0.1", A.port), H).serve_forever()


if __name__ == "__main__":
    main()
