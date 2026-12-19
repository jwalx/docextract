"""Shared helpers for the scoring, prediction and benchmark scripts (standard library only)."""
from __future__ import annotations

import json
import math
import os
import uuid
import urllib.request

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), ".."))


def load_index(root=ROOT, split=None, variant=None, workflow=None, label=None, include_bundles=False):
    rows = []
    with open(os.path.join(root, "data", "index", "files.jsonl")) as f:
        for line in f:
            r = json.loads(line)
            if not include_bundles and r["label"] == "bundle":
                continue
            if split and r["split"] not in split.split(","):
                continue
            if variant and r["variant"] not in variant.split(","):
                continue
            if workflow and r["workflow"] not in workflow.split(","):
                continue
            if label and r["label"] not in label.split(","):
                continue
            rows.append(r)
    return rows


def stem(file_path):
    return os.path.splitext(os.path.basename(file_path))[0]


_gold_cache = {}


def load_gold(rel, root=ROOT):
    if rel not in _gold_cache:
        with open(os.path.join(root, rel)) as f:
            _gold_cache[rel] = json.load(f)
    return _gold_cache[rel]


_schema_cache = {}


def load_schema(doc_type, root=ROOT):
    if doc_type not in _schema_cache:
        p = os.path.join(root, "schemas", f"{doc_type}.json")
        _schema_cache[doc_type] = json.load(open(p)) if os.path.exists(p) else None
    return _schema_cache[doc_type]


def load_prediction(pred_dir, file_path):
    p = os.path.join(pred_dir, stem(file_path) + ".json")
    if not os.path.exists(p):
        return None
    with open(p) as f:
        try:
            return json.load(f)
        except json.JSONDecodeError:
            return {"_unparseable": True}


def pred_data(pred):
    """Accept a DocExtract envelope ({"data": ...}) or a bare data object."""
    if pred is None or pred.get("_unparseable"):
        return None
    if "data" in pred and isinstance(pred["data"], (dict, type(None))):
        return pred["data"]
    if "segments" in pred and pred["segments"]:
        return pred["segments"][0].get("data")
    return pred


def percentile(values, p):
    if not values:
        return None
    v = sorted(values)
    k = (len(v) - 1) * p / 100
    f, c = math.floor(k), math.ceil(k)
    return v[int(k)] if f == c else v[f] + (v[c] - v[f]) * (k - f)


def prf(tp, fp, fn):
    p = tp / (tp + fp) if tp + fp else 0.0
    r = tp / (tp + fn) if tp + fn else 0.0
    f = 2 * p * r / (p + r) if p + r else 0.0
    return {"precision": round(p, 4), "recall": round(r, 4), "f1": round(f, 4), "tp": tp, "fp": fp, "fn": fn}


def post_multipart(url, file_path, fields=None, headers=None, timeout=600):
    """POST a file with form fields; returns (status, parsed JSON or text)."""
    boundary = uuid.uuid4().hex
    body = bytearray()
    for k, v in (fields or {}).items():
        if v is None:
            continue
        body += f"--{boundary}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n".encode()
    with open(file_path, "rb") as f:
        data = f.read()
    ctype = {".pdf": "application/pdf", ".jpg": "image/jpeg", ".png": "image/png", ".tif": "image/tiff"}.get(
        os.path.splitext(file_path)[1].lower(), "application/octet-stream")
    body += (f"--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{os.path.basename(file_path)}\"\r\n"
             f"Content-Type: {ctype}\r\n\r\n").encode() + data + b"\r\n"
    body += f"--{boundary}--\r\n".encode()
    req = urllib.request.Request(url, data=bytes(body), method="POST",
                                 headers={"Content-Type": f"multipart/form-data; boundary={boundary}", **(headers or {})})
    return _send(req, timeout)


def post_json(url, obj, headers=None, timeout=600):
    req = urllib.request.Request(url, data=json.dumps(obj).encode(), method="POST",
                                 headers={"Content-Type": "application/json", **(headers or {})})
    return _send(req, timeout)


def get_json(url, headers=None, timeout=600):
    return _send(urllib.request.Request(url, headers=headers or {}), timeout)


def _send(req, timeout):
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            raw = resp.read()
            status = resp.status
    except urllib.error.HTTPError as e:
        raw, status = e.read(), e.code
    try:
        return status, json.loads(raw)
    except Exception:
        return status, raw.decode(errors="replace")
