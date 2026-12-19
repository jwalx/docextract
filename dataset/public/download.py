#!/usr/bin/env python3
"""Fetch the public datasets listed in public/sources.yaml and checksum them.

    python public/download.py --list
    python public/download.py cord_v2 fatura --dest ~/docextract-public
    python public/download.py funsd --dest ~/docextract-public --accept-licence funsd
    python public/download.py midv2020 --path /data/MIDV2020      # checksum a manual download
    python public/download.py --verify --dest ~/docextract-public

Every downloaded file gets a SHA-256 in public/manifest.lock.json. The first run
records it; later runs (and --verify) fail if a file changed. Where the publisher
gives a checksum (FATURA's MD5, Hugging Face LFS SHA-256) it is checked first.
Sources whose licence forbids commercial use or is unclear need
--accept-licence <id>: that flag records that you have read their terms; this
script does not accept anything for you.
"""
from __future__ import annotations

import argparse
import fnmatch
import hashlib
import json
import os
import shutil
import subprocess
import sys
import urllib.request

import yaml

HERE = os.path.dirname(os.path.abspath(__file__))
LOCK = os.path.join(HERE, "manifest.lock.json")


def sha256(path, algo="sha256"):
    h = hashlib.new(algo)
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def fetch(url, dest):
    os.makedirs(os.path.dirname(dest), exist_ok=True)
    tmp = dest + ".part"
    req = urllib.request.Request(url, headers={"User-Agent": "docextract-dataset-downloader"})
    with urllib.request.urlopen(req, timeout=120) as r, open(tmp, "wb") as f:
        shutil.copyfileobj(r, f, 1 << 20)
    os.replace(tmp, dest)


def hf_files(repo, include, rev="main"):
    url = f"https://huggingface.co/api/datasets/{repo}/tree/{rev}?recursive=true"
    with urllib.request.urlopen(urllib.request.Request(url, headers={"User-Agent": "docextract-dataset-downloader"}), timeout=60) as r:
        items = json.load(r)
    for it in items:
        if it.get("type") != "file":
            continue
        if any(fnmatch.fnmatch(it["path"], pat) for pat in include):
            yield it["path"], (it.get("lfs") or {}).get("oid"), it.get("size")


def load_lock():
    return json.load(open(LOCK)) if os.path.exists(LOCK) else {}


def save_lock(lock):
    json.dump(lock, open(LOCK, "w"), indent=1, sort_keys=True)


def record(lock, sid, root, rel):
    p = os.path.join(root, rel)
    digest = sha256(p)
    prev = lock.setdefault(sid, {}).get(rel)
    if prev and prev["sha256"] != digest:
        raise SystemExit(f"CHECKSUM CHANGED for {sid}/{rel}: locked {prev['sha256']} now {digest}")
    lock[sid][rel] = {"sha256": digest, "bytes": os.path.getsize(p)}


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("ids", nargs="*")
    ap.add_argument("--dest", default=os.path.expanduser("~/docextract-public"))
    ap.add_argument("--path", help="for manual sources: folder you downloaded yourself")
    ap.add_argument("--accept-licence", action="append", default=[])
    ap.add_argument("--list", action="store_true")
    ap.add_argument("--verify", action="store_true")
    a = ap.parse_args()
    sources = {s["id"]: s for s in yaml.safe_load(open(os.path.join(HERE, "sources.yaml")))["sources"]}
    if a.list or not (a.ids or a.verify):
        for s in sources.values():
            print(f"{s['id']:12s} {s['licence'][:48]:48s} commercial={s['commercial']:<10} {s['use'][:60]}")
        return
    lock = load_lock()
    if a.verify:
        bad = 0
        for sid, files in lock.items():
            for rel, meta in files.items():
                p = os.path.join(a.dest, sid, rel)
                if not os.path.exists(p) or sha256(p) != meta["sha256"]:
                    print("MISMATCH", sid, rel)
                    bad += 1
        print("all files verified" if not bad else f"{bad} files missing or changed")
        sys.exit(1 if bad else 0)
    for sid in a.ids:
        s = sources[sid]
        if s.get("needs_accept") and sid not in a.accept_licence:
            print(f"{sid}: licence is '{s['licence']}' ({s['licence_url']}). Read it, then rerun with --accept-licence {sid}.")
            continue
        root = os.path.join(a.dest, sid)
        os.makedirs(root, exist_ok=True)
        m = s["method"]
        if m == "hf":
            for rel, oid, size in hf_files(s["repo"], s["include"]):
                p = os.path.join(root, rel)
                if not os.path.exists(p):
                    print(f"  {sid}: {rel} ({(size or 0) / 1e6:.1f} MB)")
                    fetch(f"https://huggingface.co/datasets/{s['repo']}/resolve/main/{rel}", p)
                if oid and sha256(p) != oid:
                    raise SystemExit(f"{sid}/{rel}: SHA-256 differs from Hugging Face LFS id {oid}")
                record(lock, sid, root, rel)
        elif m == "url":
            rel = s["filename"]
            p = os.path.join(root, rel)
            if not os.path.exists(p):
                print(f"  {sid}: {s['url']}")
                fetch(s["url"], p)
            if s.get("md5") and sha256(p, "md5") != s["md5"]:
                raise SystemExit(f"{sid}: MD5 differs from the publisher's {s['md5']}")
            record(lock, sid, root, rel)
        elif m == "git":
            repo = os.path.join(root, "repo")
            if not os.path.isdir(repo):
                subprocess.run(["git", "clone", "--depth", "1", s["url"], repo], check=True)
            commit = subprocess.run(["git", "-C", repo, "rev-parse", "HEAD"], capture_output=True, text=True).stdout.strip()
            lock.setdefault(sid, {})["_commit"] = {"sha256": commit, "bytes": 0}
            for dp, _, fns in os.walk(repo):
                if "/.git" in dp:
                    continue
                for fn in fns:
                    record(lock, sid, root, os.path.relpath(os.path.join(dp, fn), root))
        elif m in ("manual", "script"):
            if m == "script":
                print(f"{sid}: run {s['converter'].split()[0]} (it downloads what it needs). {s.get('note', '')}")
                continue
            if not a.path:
                print(f"{sid}: manual download. {s['steps']}")
                continue
            for dp, _, fns in os.walk(a.path):
                for fn in fns:
                    full = os.path.join(dp, fn)
                    rel = os.path.relpath(full, a.path)
                    lock.setdefault(sid, {})[rel] = {"sha256": sha256(full), "bytes": os.path.getsize(full)}
        save_lock(lock)
        print(f"{sid}: {len([k for k in lock.get(sid, {}) if not k.startswith('_')])} files checksummed")


if __name__ == "__main__":
    main()
