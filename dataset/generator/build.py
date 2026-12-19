#!/usr/bin/env python3
"""Build the DocExtract synthetic test set.

    python generator/build.py --out . --cases-per-workflow 20 --seed 20261219 --jobs 8

Writes schemas/, catalog/, workflows/, data/ (documents, gold, cases, bundles),
data/index/*.jsonl and data/stats.json. Deterministic for a given seed and
case count.
"""
from __future__ import annotations

import argparse
import datetime as dt
import hashlib
import json
import os
import random
import shutil
import sys
from collections import Counter
from multiprocessing import Pool

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.path.insert(0, os.path.join(HERE, "..", "eval"))

import yaml  # noqa: E402

import cases as C  # noqa: E402
from crosscheck import check_case  # noqa: E402
from degrade import VARIANTS, make_variant  # noqa: E402
from doctypes import TYPES, UNKNOWN_TYPES, WORKFLOW_TYPES  # noqa: E402
from fakedata import Fake  # noqa: E402
from templates import render  # noqa: E402
from workflows import WORKFLOWS  # noqa: E402

ABBR = {"kyc_onboarding": "KYC", "supplier_payment": "LOG", "medical_claim": "MED", "export_shipment": "FRT", "loan_application": "FIN"}
SCENARIOS = {"kyc_onboarding": C.KYC_SCENARIOS, "supplier_payment": C.LOG_SCENARIOS, "medical_claim": C.MED_SCENARIOS,
             "export_shipment": C.FF_SCENARIOS, "loan_application": C.FIN_SCENARIOS}
CARD_TYPES = {"id_card", "passport", "insurance_card"}
IMG_VARIANTS = ["clean_scan", "skew", "noisy", "low_res", "fax", "photo"]


def seed_of(*parts):
    return int(hashlib.sha256("|".join(map(str, parts)).encode()).hexdigest()[:12], 16)


def write_config(out):
    os.makedirs(os.path.join(out, "schemas"), exist_ok=True)
    os.makedirs(os.path.join(out, "catalog"), exist_ok=True)
    os.makedirs(os.path.join(out, "workflows"), exist_ok=True)
    cat = []
    for tid, t in TYPES.items():
        with open(os.path.join(out, "schemas", f"{tid}.json"), "w") as f:
            json.dump(t["schema"], f, indent=2, ensure_ascii=False)
        cat.append({k: t[k] for k in ("id", "name", "family", "description", "key_fields", "keywords", "negative_keywords",
                                      "confusable_with")} | {"schema": f"schemas/{tid}.json", "examples": [], "thumbnails": []})
    with open(os.path.join(out, "catalog", "types.yaml"), "w") as f:
        f.write("# Document type catalog for the DocExtract test set (DocExtract catalog format).\n")
        yaml.safe_dump(cat, f, sort_keys=False, allow_unicode=True, width=110)
    with open(os.path.join(out, "catalog", "out_of_catalogue.yaml"), "w") as f:
        f.write("# Types that appear in the test set but are NOT in the catalog. Expected label: unknown.\n")
        yaml.safe_dump(UNKNOWN_TYPES, f, sort_keys=False, width=110)
    for wid, wf in WORKFLOWS.items():
        with open(os.path.join(out, "workflows", f"{wid}.yaml"), "w") as f:
            yaml.safe_dump({"id": wid, **wf}, f, sort_keys=False, allow_unicode=True, width=120)


# --------------------------------------------------------------------------- rendering job (runs in a worker)
def job(spec):
    out = spec["out"]
    pdf = os.path.join(out, spec["pdf"])
    os.makedirs(os.path.dirname(pdf), exist_ok=True)
    pages, boxes = render(spec["render_type"], spec["data"], spec["style"], pdf)
    variants = {}
    for v in spec["variants"]:
        base = os.path.join(out, spec["variant_dir"], f"{spec['doc_id']}__{v}")
        os.makedirs(os.path.dirname(base), exist_ok=True)
        path, tr = make_variant(pdf, base, v, seed_of(spec["seed"], v) % (2**32))
        variants[v] = {"file": os.path.relpath(path, out), "pages": tr}
    return {"doc_id": spec["doc_id"], "pages": pages, "boxes": boxes, "variants": variants}


def bundle_job(spec):
    import subprocess
    out = spec["out"]
    path = os.path.join(out, spec["pdf"])
    subprocess.run(["pdfunite", *[os.path.join(out, p) for p in spec["parts"]], path], check=True)
    variants = {}
    for v in spec["variants"]:
        base = os.path.join(out, os.path.dirname(spec["pdf"]), f"{spec['bundle_id']}__{v}")
        p, tr = make_variant(path, base, v, spec["seed"] % (2**32))
        variants[v] = {"file": os.path.relpath(p, out), "pages": tr}
    return {"bundle_id": spec["bundle_id"], "variants": variants}


# --------------------------------------------------------------------------- main
def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default=os.path.join(HERE, ".."))
    ap.add_argument("--seed", type=int, default=20261219)
    ap.add_argument("--cases-per-workflow", type=int, default=20)
    ap.add_argument("--dev-fraction", type=float, default=0.25)
    ap.add_argument("--unknown-docs", type=int, default=30)
    ap.add_argument("--bundles-per-workflow", type=int, default=4)
    ap.add_argument("--jobs", type=int, default=os.cpu_count() or 4)
    ap.add_argument("--clean", action="store_true", help="delete data/ first")
    a = ap.parse_args()
    out = os.path.abspath(a.out)
    data_dir = os.path.join(out, "data")
    if a.clean and os.path.isdir(data_dir):
        shutil.rmtree(data_dir)
    write_config(out)
    specs, golds, case_files, problems = [], {}, [], []
    rnd = random.Random(a.seed)
    variant_cycle = {}

    def pick_variant(doc_type, pages_hint, key):
        n = variant_cycle.get(key, 0)
        variant_cycle[key] = n + 1
        if doc_type in CARD_TYPES:
            return ["photo", "clean_scan", "skew", "noisy", "low_res"][n % 5]
        v = IMG_VARIANTS[n % len(IMG_VARIANTS)]
        if v == "photo" and pages_hint > 1:
            v = "skew"
        return v

    def add_doc(doc_id, wf, case_id, split, doc_type, label, data, style, tags, slot=None):
        rt = doc_type
        est_pages = 2 if "multi_page" in tags else 1
        v = pick_variant(doc_type, est_pages, (wf, doc_type))
        if doc_type in ("quotation",) or label == "unknown":
            pass
        specs.append({"out": out, "doc_id": doc_id, "render_type": rt, "data": data, "style": style, "seed": seed_of(a.seed, doc_id),
                      "pdf": f"data/documents/{wf}/{doc_id}.pdf", "variant_dir": f"data/documents/{wf}", "variants": [v]})
        golds[doc_id] = {"document_id": doc_id, "doc_type": doc_type, "label": label, "workflow": wf, "case_id": case_id,
                         "slot": slot, "split": split, "layout": style.get("layout"), "tags": tags,
                         "handwriting": bool(style.get("handwriting")),
                         "style": {k: v_ for k, v_ in style.items() if not k.startswith("_")},
                         "data": data if label != "unknown" else None,
                         "schema": f"schemas/{doc_type}.json" if label != "unknown" else None}

    unknown_kinds = list(UNKNOWN_TYPES)
    for wf, gen in C.GENERATORS.items():
        scen = []
        while len(scen) < a.cases_per_workflow:
            block = list(dict.fromkeys(SCENARIOS[wf]))  # each distinct scenario once per block
            block += ["clean"] * (len(SCENARIOS[wf]) - len(block))
            rnd.shuffle(block)
            scen += block
        n_dev = max(1, round(a.cases_per_workflow * a.dev_fraction))
        dev_idx = set(rnd.sample(range(a.cases_per_workflow), n_dev))
        for i in range(a.cases_per_workflow):
            case_id = f"{ABBR[wf]}-{i + 1:04d}"
            split = "dev" if i in dev_idx else "test"
            layouts = ("A", "B") if split == "dev" else ("A", "B", "C")
            fk = Fake(seed_of(a.seed, case_id))
            case_date = dt.date(2026, 1, 15) + dt.timedelta(days=fk.r.randint(0, 320))
            cb = gen(fk, case_id, case_date, layouts, scenario=scen[i])
            docs_meta = []
            for k, d in enumerate(cb.docs, 1):
                doc_id = f"{case_id}-{k:02d}-{d['type']}"
                add_doc(doc_id, wf, case_id, split, d["type"], d["type"], d["data"], d["style"], d["tags"], slot=d["slot"])
                docs_meta.append({"doc_id": doc_id, "slot": d["slot"], "type": d["type"], "data": d["data"]})
            if cb.scenario_name == "unknown_doc":
                kind = unknown_kinds[i % len(unknown_kinds)]
                udata, ust = C.gen_unknown(fk, kind, layouts)
                doc_id = f"{case_id}-{len(cb.docs) + 1:02d}-unknown"
                add_doc(doc_id, wf, case_id, split, kind, "unknown", udata, ust, ["out_of_catalogue"])
                golds[doc_id]["true_type"] = kind
                docs_meta.append({"doc_id": doc_id, "slot": None, "type": "unknown", "label": "unknown", "data": None})
            wfdef = WORKFLOWS[wf]
            expected = check_case(wfdef, case_date, docs_meta)
            problems += verify(case_id, cb, expected)
            case_files.append({"case_id": case_id, "workflow": wf, "case_date": case_date.isoformat(), "split": split,
                               "scenario": cb.scenario_name, "scenario_notes": cb.scenario, "country": cb.country,
                               "documents": [{"doc_id": m["doc_id"], "slot": m["slot"],
                                              "expected_label": m.get("label") or m["type"]} for m in docs_meta],
                               "expected": expected})
    # standalone out-of-catalogue documents (classification negatives)
    for i in range(a.unknown_docs):
        kind = unknown_kinds[i % len(unknown_kinds)]
        doc_id = f"UNK-{i + 1:04d}-{kind}"
        fk = Fake(seed_of(a.seed, doc_id))
        split = "dev" if i % 4 == 0 else "test"
        udata, ust = C.gen_unknown(fk, kind, ("A", "B") if split == "dev" else ("A", "B", "C"))
        add_doc(doc_id, "unknown", None, split, kind, "unknown", udata, ust, ["out_of_catalogue"])
        golds[doc_id]["true_type"] = kind

    print(f"rendering {len(specs)} documents with {a.jobs} workers ...", flush=True)
    with Pool(a.jobs) as pool:
        results = pool.map(job, specs, chunksize=4)
    res_by_id = {r["doc_id"]: r for r in results}

    # gold files and index
    gold_dir = os.path.join(data_dir, "gold")
    os.makedirs(gold_dir, exist_ok=True)
    index = []
    for doc_id, g in golds.items():
        r = res_by_id[doc_id]
        g["pages"] = r["pages"]
        g["page_labels"] = [{"page": p + 1, "label": g["label"]} for p in range(r["pages"])]
        g["fields"] = r["boxes"] if g["label"] != "unknown" else {}
        g["files"] = {"clean_digital": f"data/documents/{g['workflow']}/{doc_id}.pdf",
                      **{v: x["file"] for v, x in r["variants"].items()}}
        g["image_transforms"] = {v: x["pages"] for v, x in r["variants"].items()}
        tags = list(g["tags"])
        if r["pages"] > 1 and "multi_page" not in tags:
            tags.append("multi_page")
        if r["pages"] == 1 and "multi_page" in tags:
            tags.remove("multi_page")
        g["tags"] = sorted(tags)
        with open(os.path.join(gold_dir, f"{doc_id}.gold.json"), "w") as f:
            json.dump(g, f, indent=1, ensure_ascii=False)
        for v, fpath in g["files"].items():
            index.append({"file": fpath, "doc_id": doc_id, "variant": v, "workflow": g["workflow"], "case_id": g["case_id"],
                          "split": g["split"], "label": g["label"], "doc_type": g["doc_type"], "pages": r["pages"],
                          "layout": g["layout"], "tags": g["tags"], "gold": f"data/gold/{doc_id}.gold.json"})

    # case files (with file paths per document)
    case_dir = os.path.join(data_dir, "cases")
    os.makedirs(case_dir, exist_ok=True)
    for cf in case_files:
        for d in cf["documents"]:
            d["files"] = golds[d["doc_id"]]["files"]
            d["gold"] = f"data/gold/{d['doc_id']}.gold.json"
        with open(os.path.join(case_dir, f"{cf['case_id']}.json"), "w") as f:
            json.dump(cf, f, indent=1, ensure_ascii=False)

    # bundles: several documents of one case in one PDF, plus scanned copies
    bundle_specs, bundle_gold = [], []
    by_wf = {}
    for cf in case_files:
        by_wf.setdefault(cf["workflow"], []).append(cf)
    bi = 0
    for wf, cfs in by_wf.items():
        pool_cases = [c for c in cfs if len(c["documents"]) >= 3]
        for j in range(min(a.bundles_per_workflow, len(pool_cases))):
            cf = pool_cases[(j * 7) % len(pool_cases)]
            bi += 1
            bid = f"BND-{bi:04d}-{ABBR[wf]}"
            docs = [d["doc_id"] for d in cf["documents"]]
            if j % 2 == 1:
                uid = [k for k in golds if k.startswith("UNK-")][bi % a.unknown_docs] if a.unknown_docs else None
                if uid:
                    docs.insert(1, uid)
            segs, p0 = [], 1
            for d in docs:
                n = res_by_id[d]["pages"]
                segs.append({"pages": list(range(p0, p0 + n)), "label": golds[d]["label"], "doc_id": d,
                             "true_type": golds[d].get("true_type", golds[d]["doc_type"])})
                p0 += n
            v = ["clean_scan", "noisy", "skew", "low_res"][j % 4]
            bundle_specs.append({"out": out, "bundle_id": bid, "pdf": f"data/bundles/{bid}.pdf",
                                 "parts": [golds[d]["files"]["clean_digital"] for d in docs], "variants": [v],
                                 "seed": seed_of(a.seed, bid)})
            bundle_gold.append({"bundle_id": bid, "workflow": wf, "case_id": cf["case_id"], "split": cf["split"],
                                "pages": p0 - 1, "segments": segs,
                                "page_labels": [{"page": p, "label": s["label"]} for s in segs for p in s["pages"]],
                                "files": {"clean_digital": f"data/bundles/{bid}.pdf"}})
    os.makedirs(os.path.join(data_dir, "bundles"), exist_ok=True)
    with Pool(a.jobs) as pool:
        bres = {r["bundle_id"]: r for r in pool.map(bundle_job, bundle_specs)}
    for bg in bundle_gold:
        for v, x in bres[bg["bundle_id"]]["variants"].items():
            bg["files"][v] = x["file"]
        with open(os.path.join(data_dir, "bundles", f"{bg['bundle_id']}.gold.json"), "w") as f:
            json.dump(bg, f, indent=1)
        for v, fpath in bg["files"].items():
            index.append({"file": fpath, "doc_id": bg["bundle_id"], "variant": v, "workflow": bg["workflow"], "case_id": bg["case_id"],
                          "split": bg["split"], "label": "bundle", "doc_type": "bundle", "pages": bg["pages"], "layout": None,
                          "tags": ["bundle", "multi_document"], "gold": f"data/bundles/{bg['bundle_id']}.gold.json"})

    idx_dir = os.path.join(data_dir, "index")
    os.makedirs(idx_dir, exist_ok=True)
    with open(os.path.join(idx_dir, "files.jsonl"), "w") as f:
        for row in sorted(index, key=lambda r: r["file"]):
            f.write(json.dumps(row) + "\n")
    with open(os.path.join(idx_dir, "page_labels.jsonl"), "w") as f:
        for row in sorted(index, key=lambda r: r["file"]):
            gold = json.load(open(os.path.join(out, row["gold"])))
            for pl in gold["page_labels"]:
                f.write(json.dumps({"file": row["file"], "page": pl["page"], "label": pl["label"], "split": row["split"],
                                    "variant": row["variant"]}) + "\n")
    for split in ("dev", "test"):
        with open(os.path.join(idx_dir, f"cases_{split}.txt"), "w") as f:
            f.write("\n".join(c["case_id"] for c in case_files if c["split"] == split) + "\n")

    stats = make_stats(golds, case_files, bundle_gold, index)
    with open(os.path.join(data_dir, "stats.json"), "w") as f:
        json.dump(stats, f, indent=1)
    if problems:
        with open(os.path.join(data_dir, "build_warnings.txt"), "w") as f:
            f.write("\n".join(problems) + "\n")
    print(json.dumps(stats["totals"], indent=1))
    print(f"{len(problems)} verification warnings")
    for p in problems[:40]:
        print("  ", p)


def verify(case_id, cb, exp):
    """Check that the expected case result shows every scenario's intended effect, and nothing unintended."""
    out = []
    flags = {f["concept"]: f for f in exp["flags"]}
    explained = set()
    for n in cb.scenario:
        it = n["intent"]
        if it in ("match", "partial_match", "mismatch", "missing", "not_comparable"):
            f = flags.get(n["concept"])
            explained.add(n["concept"])
            if f is None or f["status"] != it:
                out.append(f"{case_id}: {n['kind']} expected {n['concept']}={it}, got {f and f['status']}")
            if n.get("warning") and f and n["warning"] not in " ".join(f["warnings"]) and "lookalike" not in " ".join(f["warnings"]):
                out.append(f"{case_id}: expected warning {n['warning']} on {n['concept']}")
        elif it == "incomplete" and exp["status"] != "incomplete":
            out.append(f"{case_id}: expected incomplete, got {exp['status']}")
        elif it == "rule_fail":
            r = next((r for r in exp["rules"] if r["rule"] == n["rule"]), None)
            if not r or r["passed"] is not False:
                out.append(f"{case_id}: expected rule {n['rule']} to fail, got {r}")
        elif it == "unknown_document" and not exp["completeness"]["unknown_documents"]:
            out.append(f"{case_id}: expected an unknown document")
    for c, f in flags.items():
        if f["status"] != "match" and c not in explained:
            out.append(f"{case_id}: unintended {c}={f['status']} ({cb.scenario_name})")
    failed_rules = [r["rule"] for r in exp["rules"] if r["passed"] is False]
    intended_rules = {n.get("rule") for n in cb.scenario if n["intent"] == "rule_fail"}
    for r in failed_rules:
        if r not in intended_rules:
            out.append(f"{case_id}: unintended rule failure {r} ({cb.scenario_name})")
    return out


def make_stats(golds, case_files, bundles, index):
    docs = [g for g in golds.values()]
    st = {"totals": {"cases": len(case_files), "documents": len(docs), "files": len(index), "bundles": len(bundles),
                     "pages_clean_digital": sum(g["pages"] for g in docs),
                     "labelled_fields": sum(len(g["fields"]) for g in docs)}}
    st["documents_by_workflow"] = dict(Counter(g["workflow"] for g in docs))
    st["documents_by_type"] = dict(Counter(g["doc_type"] if g["label"] != "unknown" else f"unknown:{g['doc_type']}" for g in docs))
    st["documents_by_split"] = dict(Counter(g["split"] for g in docs))
    st["files_by_variant"] = dict(Counter(r["variant"] for r in index))
    st["files_by_workflow_and_variant"] = {}
    for r in index:
        st["files_by_workflow_and_variant"].setdefault(r["workflow"], Counter())[r["variant"]] += 1
    st["files_by_workflow_and_variant"] = {k: dict(v) for k, v in st["files_by_workflow_and_variant"].items()}
    tagc = Counter()
    for g in docs:
        for t in g["tags"]:
            tagc[t] += 1
    st["documents_by_content_tag"] = dict(tagc)
    st["documents_by_layout"] = dict(Counter(g["layout"] for g in docs))
    st["cases_by_workflow"] = dict(Counter(c["workflow"] for c in case_files))
    st["cases_by_status"] = dict(Counter(c["expected"]["status"] for c in case_files))
    st["cases_by_scenario"] = {}
    for c in case_files:
        st["cases_by_scenario"].setdefault(c["workflow"], Counter())[c["scenario"]] += 1
    st["cases_by_scenario"] = {k: dict(v) for k, v in st["cases_by_scenario"].items()}
    fl = Counter()
    for c in case_files:
        for f in c["expected"]["flags"]:
            fl[f["status"]] += 1
    st["expected_flags_by_status"] = dict(fl)
    return st


if __name__ == "__main__":
    main()
