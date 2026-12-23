#!/usr/bin/env python3
"""Field-level extraction accuracy against the gold JSON.

    python eval/score_extraction.py --pred predictions/ --split test [--variant clean_digital,noisy] [--out report.json]

Predictions: one JSON file per input file, named <file stem>.json (for example
FRT-0003-02-packing_list__noisy.json), holding either the DocExtract envelope
({"data": ..., "fields": ...}) or the bare data object.

How a field counts as correct (DocExtract design, Evaluation method):
  - identifiers (ids, numbers, codes, IBAN, MRZ): exact after removing spaces, dashes, dots and case
  - dates: same calendar day (any common format is parsed)
  - numbers: within 0.01 absolute or 0.01% relative
  - other text: normalised similarity >= 0.9 (case, accents and punctuation ignored)
"exact" additionally reports byte-for-byte equality of the string form.
Arrays of objects (line items, transactions) are paired row by row by best match
before cells are compared; unpaired gold rows are misses, unpaired predicted rows
false positives. Null in gold means "not on the document": predicting a value there
is a false positive. Paths in the gold's optional "ignore" list (printed but unreadable:
blurred or covered) are left out of the score.
"""
from __future__ import annotations

import argparse
import json
import os
import sys
from collections import defaultdict

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from common import ROOT, load_gold, load_index, load_prediction, load_schema, pred_data, prf  # noqa: E402
from normalize import norm_identifier, norm_text, sim, to_date, to_number  # noqa: E402

ID_HINTS = ("number", "_id", "id_", "code", "iban", "mrz", "reference", "account", "_no", "awb", "bl_", "member", "group",
            "grn", "po_", "certificate", "passport", "container", "seal", "tax", "gstin", "irn", "voyage", "flight", "hs_", "mrn", "medical_record")


def field_kind(name, schema_node):
    t = schema_node.get("type") if schema_node else None
    types = t if isinstance(t, list) else [t]
    if "number" in types or "integer" in types:
        return "number"
    if schema_node and schema_node.get("format") == "date":
        return "date"
    if any(h in name for h in ID_HINTS) or name in ("sex", "currency", "incoterm", "flag", "unit"):
        return "identifier"
    return "text"


def is_correct(kind, g, p):
    if kind == "number":
        a, b = to_number(g), to_number(p)
        return a is not None and b is not None and (abs(a - b) <= 0.01 or abs(a - b) <= abs(a) * 1e-4)
    if kind == "date":
        a, b = to_date(g), to_date(p)
        return a is not None and a == b
    if kind == "identifier":
        return norm_identifier(g) == norm_identifier(p)
    return sim(norm_text(g), norm_text(p)) >= 0.9


def empty(v):
    return v is None or v == "" or v == []


class Tally:
    def __init__(self):
        self.tp = self.fp = self.fn = self.tn = self.exact = self.n_gold = 0

    def add(self, other):
        for k in vars(self):
            setattr(self, k, getattr(self, k) + getattr(other, k))

    def report(self):
        r = prf(self.tp, self.fp, self.fn)
        r["exact_match_rate"] = round(self.exact / self.n_gold, 4) if self.n_gold else None
        r["null_correct"] = self.tn
        return r


def compare_leaf(name, node, g, p, path, out, per_field, ignore=()):
    if path in ignore:
        return Tally()
    kind = field_kind(name, node)
    t = Tally()
    if empty(g) and empty(p):
        t.tn += 1
    elif empty(g):
        t.fp += 1
    elif empty(p):
        t.fn += 1
        t.n_gold += 1
    else:
        t.n_gold += 1
        if is_correct(kind, g, p):
            t.tp += 1
        else:
            t.fp += 1
            t.fn += 1
            out.append({"path": path, "gold": g, "pred": p})
        if str(g).strip() == str(p).strip():
            t.exact += 1
    per_field[path.split("/")[0] if "/" not in path else path.split("/")[0] + "[]/" + path.split("/")[-1]].add(t)
    return t


def row_similarity(item_schema, g, p):
    props = item_schema.get("properties", {})
    keys = [k for k in props if not empty(g.get(k))]
    if not keys:
        return 0.0
    ok = sum(1 for k in keys if not empty(p.get(k)) and is_correct(field_kind(k, props[k]), g[k], p[k]))
    return ok / len(keys)


def compare_obj(schema, gold, pred, prefix, errors, per_field, rows_tally, ignore=()):
    total = Tally()
    pred = pred if isinstance(pred, dict) else {}
    for name, node in schema.get("properties", {}).items():
        g, p = gold.get(name), pred.get(name)
        path = f"{prefix}{name}"
        if node.get("type") == "array":
            items = node.get("items", {})
            g, p = g or [], p if isinstance(p, list) else []
            if items.get("type") == "object":
                # greedy best-match pairing
                pairs, used = [], set()
                cand = sorted(((row_similarity(items, gr, pr), i, j) for i, gr in enumerate(g) for j, pr in enumerate(p)
                               if isinstance(pr, dict)), reverse=True)
                gi_used = set()
                for s, i, j in cand:
                    if s <= 0 or i in gi_used or j in used:
                        continue
                    pairs.append((i, j))
                    gi_used.add(i)
                    used.add(j)
                rt = rows_tally.setdefault(path, {"gold_rows": 0, "pred_rows": 0, "matched_rows": 0, "exact_rows": 0})
                rt["gold_rows"] += len(g)
                rt["pred_rows"] += len(p)
                rt["matched_rows"] += len(pairs)
                for i, j in pairs:
                    t = compare_obj(items, g[i], p[j], f"{path}/{i}/", errors, per_field, rows_tally, ignore)
                    total.add(t)
                    if t.fp == 0 and t.fn == 0:
                        rt["exact_rows"] += 1
                for i in range(len(g)):
                    if i not in gi_used:
                        t = compare_obj(items, g[i], {}, f"{path}/{i}/", errors, per_field, rows_tally, ignore)
                        total.add(t)
                for j in range(len(p)):
                    if j not in used and isinstance(p[j], dict):
                        t = compare_obj(items, {}, p[j], f"{path}/x{j}/", errors, per_field, rows_tally, ignore)
                        total.add(t)
            else:
                rest = list(p)
                for i, gv in enumerate(g):
                    hit = next((k for k, pv in enumerate(rest) if is_correct(field_kind(name, items), gv, pv)), None)
                    t = Tally()
                    t.n_gold = 1
                    if hit is not None:
                        rest.pop(hit)
                        t.tp = 1
                        t.exact = 1
                    else:
                        t.fn = 1
                        errors.append({"path": f"{path}/{i}", "gold": gv, "pred": None})
                    per_field[name + "[]"].add(t)
                    total.add(t)
                for pv in rest:
                    t = Tally()
                    t.fp = 1
                    per_field[name + "[]"].add(t)
                    total.add(t)
        elif node.get("type") == "object":
            total.add(compare_obj(node, g or {}, p or {}, path + "/", errors, per_field, rows_tally, ignore))
        else:
            total.add(compare_leaf(name, node, g, p, path, errors, per_field, ignore))
    return total


def schema_valid(schema, data):
    try:
        import jsonschema
    except ImportError:
        return None
    try:
        jsonschema.validate(data, schema, cls=jsonschema.Draft202012Validator, format_checker=jsonschema.FormatChecker())
        return True
    except jsonschema.ValidationError:
        return False


def iou(a, b):
    ix = max(0, min(a[2], b[2]) - max(a[0], b[0]))
    iy = max(0, min(a[3], b[3]) - max(a[1], b[1]))
    inter = ix * iy
    u = (a[2] - a[0]) * (a[3] - a[1]) + (b[2] - b[0]) * (b[3] - b[1]) - inter
    return inter / u if u > 0 else 0.0


def gold_box_for_variant(gold, key, variant):
    b = gold["fields"].get(key)
    if not b:
        return None, None
    if variant == "clean_digital":
        return b["page"], b["bbox"]
    sys.path.insert(0, os.path.join(ROOT, "generator"))
    from degrade import map_box
    tr = gold["image_transforms"].get(variant, [])
    if b["page"] > len(tr):
        return None, None
    t = tr[b["page"] - 1]
    px = map_box(t["pdf_points_to_pixels"], b["bbox"])
    s = 72.0 / t["dpi"]  # DocExtract reports boxes in points of the (image) page
    return b["page"], [v * s for v in px]


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--pred", required=True)
    ap.add_argument("--root", default=ROOT)
    ap.add_argument("--split", default="test")
    ap.add_argument("--variant")
    ap.add_argument("--workflow")
    ap.add_argument("--out")
    ap.add_argument("--max-errors", type=int, default=200)
    a = ap.parse_args()
    rows = load_index(a.root, a.split, a.variant, a.workflow, label=None)
    rows = [r for r in rows if r["label"] not in ("unknown", "bundle") and load_gold(r["gold"], a.root).get("data") is not None]
    overall = Tally()
    groups = defaultdict(lambda: defaultdict(Tally))
    per_field = defaultdict(lambda: defaultdict(Tally))
    rows_tally_all = {}
    errors, missing, valid_n, valid_ok, doc_exact = [], 0, 0, 0, 0
    ground = {"pairs": 0, "iou50": 0}
    for r in rows:
        gold = load_gold(r["gold"], a.root)
        schema = load_schema(gold["doc_type"], a.root)
        pred = load_prediction(a.pred, r["file"])
        if pred is None:
            missing += 1
        data = pred_data(pred) or {}
        pf = defaultdict(Tally)
        errs = []
        t = compare_obj(schema, gold["data"], data, "", errs, pf, rows_tally_all, tuple(gold.get("ignore") or ()))
        overall.add(t)
        for gk, gv in (("doc_type", gold["doc_type"]), ("variant", r["variant"]), ("workflow", r["workflow"]),
                       ("layout", r["layout"]), ("unseen_layout", "C" if r["layout"] == "C" else "A/B")):
            groups[gk][gv].add(t)
        for tag in r["tags"]:
            groups["content_tag"][tag].add(t)
        for k, v in pf.items():
            per_field[gold["doc_type"]][k].add(v)
        if t.fp == 0 and t.fn == 0:
            doc_exact += 1
        if pred is not None:
            valid_n += 1
            ok = schema_valid(schema, data) if not pred.get("_unparseable") else False
            valid_ok += 1 if ok else 0
        for e in errs:
            if len(errors) < a.max_errors:
                errors.append({"file": r["file"], **e})
        # grounding: predicted box overlaps gold box (IoU >= 0.5), for correct-looking fields that have both
        for key, fv in ((pred or {}).get("fields") or {}).items():
            if not isinstance(fv, dict) or "bbox" not in fv:
                continue
            page, gb = gold_box_for_variant(gold, key, r["variant"])
            if gb is None:
                continue
            ground["pairs"] += 1
            if fv.get("page", 1) == page and iou(gb, fv["bbox"]) >= 0.5:
                ground["iou50"] += 1
    rep = {"files_scored": len(rows), "predictions_missing": missing, "overall": overall.report(),
           "document_exact_rate": round(doc_exact / len(rows), 4) if rows else None,
           "schema_validity_rate": round(valid_ok / valid_n, 4) if valid_n else None,
           "grounding_iou50_rate": round(ground["iou50"] / ground["pairs"], 4) if ground["pairs"] else None,
           "grounding_pairs": ground["pairs"],
           "by": {g: {k: v.report() for k, v in sorted(d.items(), key=lambda x: str(x[0]))} for g, d in groups.items()},
           "tables": {k: {**v, "row_recall": round(v["matched_rows"] / v["gold_rows"], 4) if v["gold_rows"] else None,
                          "row_precision": round(v["matched_rows"] / v["pred_rows"], 4) if v["pred_rows"] else None,
                          "exact_row_rate": round(v["exact_rows"] / v["gold_rows"], 4) if v["gold_rows"] else None}
                      for k, v in rows_tally_all.items()},
           "per_field": {dt: {k: v.report() for k, v in sorted(d.items())} for dt, d in per_field.items()},
           "errors_sample": errors}
    if a.out:
        with open(a.out, "w") as f:
            json.dump(rep, f, indent=1, default=str)
    o = rep["overall"]
    print(f"files {len(rows)} (missing predictions: {missing})")
    print(f"field P/R/F1  {o['precision']:.4f} / {o['recall']:.4f} / {o['f1']:.4f}   exact-string {o['exact_match_rate']}")
    print(f"document exact {rep['document_exact_rate']}   schema-valid {rep['schema_validity_rate']}   grounding@0.5 {rep['grounding_iou50_rate']}")
    for g in ("variant", "workflow", "unseen_layout"):
        print(f"  by {g}: " + ", ".join(f"{k}={v['f1']:.3f}" for k, v in rep["by"][g].items()))


if __name__ == "__main__":
    main()
