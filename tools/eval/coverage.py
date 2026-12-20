#!/usr/bin/env python3
# Usage: docextract eval page-text --dataset dataset --out pages.jsonl --split test
#        python tools/eval/coverage.py pages.jsonl dataset
"""Share of gold values that appear in the page text a pipeline produced.
Reader-independent: it says how much a reader *could* extract."""
import json, re, sys, collections, datetime
pt_file, root = sys.argv[1], sys.argv[2]
files = {}
for l in open(f"{root}/data/index/files.jsonl"):
    d = json.loads(l); files[d["file"]] = d
texts = collections.defaultdict(str)
for l in open(pt_file):
    d = json.loads(l); texts[d["file"]] += "\n" + d["text"]
def strip_ids(t): return re.sub(r"\[B[0-9.rc]+\]", " ", t)
def leaves(x, path=""):
    if isinstance(x, dict):
        for k, v in x.items(): yield from leaves(v, f"{path}.{k}" if path else k)
    elif isinstance(x, list):
        for v in x: yield from leaves(v, path + "[]")
    elif x is not None and not isinstance(x, bool): yield path, x
MON = ["jan","feb","mar","apr","may","jun","jul","aug","sep","oct","nov","dec"]
FULL = ["january","february","march","april","may","june","july","august","september","october","november","december"]
def variants(v):
    if isinstance(v, (int, float)):
        s = set()
        f = float(v)
        s.add(re.sub(r"\D", "", f"{f:.2f}"))
        if f == int(f): s.add(str(int(f)))
        else: s.add(re.sub(r"\D", "", repr(f)))
        return "num", s
    m = re.fullmatch(r"(\d{4})-(\d{2})-(\d{2})", v)
    if m:
        y, mo, d = m.groups(); mi = int(mo) - 1
        s = {y+mo+d, d+mo+y, mo+d+y, d+mo+y[2:], mo+d+y[2:]}
        for name in (MON[mi], FULL[mi]):
            for dd in (d, str(int(d))):
                s |= {dd+name+y, name+dd+y, y+name+dd}
        return "date", s
    return "text", None
found = collections.Counter(); total = collections.Counter()
by_var = collections.defaultdict(lambda: [0, 0]); by_type = collections.defaultdict(lambda: [0, 0])
for f, meta in files.items():
    if meta.get("split") != "test": continue
    gold = json.load(open(f"{root}/{meta['gold']}"))["data"]
    raw = strip_ids(texts.get(f, "")).lower()
    flat = re.sub(r"[^0-9a-z]", "", raw)
    toks = collections.Counter(re.findall(r"[0-9a-z]+", raw))
    for path, v in leaves(gold):
        kind, vs = variants(v)
        if kind == "text":
            gt = re.findall(r"[0-9a-z]+", str(v).lower())
            if not gt or len("".join(gt)) < 2: continue
            ok = all(toks[t] for t in gt)
        else:
            vs = {x for x in vs if len(x) >= 2}
            if not vs: continue
            ok = any(x in flat for x in vs)
        total[kind] += 1; found[kind] += ok
        by_var[meta["variant"]][0] += ok; by_var[meta["variant"]][1] += 1
        by_type[meta["doc_type"]][0] += ok; by_type[meta["doc_type"]][1] += 1
T = sum(total.values()); F = sum(found.values())
out = {"values": T, "found": F, "coverage": F / T,
       "by_kind": {k: found[k] / total[k] for k in total},
       "by_variant": {k: a / b for k, (a, b) in sorted(by_var.items())},
       "by_type": {k: a / b for k, (a, b) in sorted(by_type.items())}}
print(json.dumps(out, indent=1))
