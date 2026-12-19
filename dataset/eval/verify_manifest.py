#!/usr/bin/env python3
"""Check every file against manifest.json (SHA-256).

    python eval/verify_manifest.py            # from the dataset root

JPEG and TIFF variants ship inside data/image_variants.tar, because some file
stores rewrite image files (strip metadata, drop TIFF pages). Extract them with
    tar -xf data/image_variants.tar
on a local disk; until then they are reported as "not extracted", not as errors.
"""
import hashlib
import json
import os
import sys

root = os.path.abspath(os.path.join(os.path.dirname(__file__), ".."))
m = json.load(open(os.path.join(root, "manifest.json")))["files"]
bad, missing, pending = [], [], 0
for rel, meta in m.items():
    p = os.path.join(root, rel)
    if not os.path.exists(p):
        if meta.get("in_archive"):
            pending += 1
        else:
            missing.append(rel)
        continue
    if hashlib.sha256(open(p, "rb").read()).hexdigest() != meta["sha256"]:
        bad.append(rel)
print(f"{len(m)} files: {len(bad)} changed, {len(missing)} missing, {pending} not extracted from data/image_variants.tar")
for r in (bad + missing)[:20]:
    print("  ", r)
sys.exit(1 if bad or missing else 0)
