"""Reference implementation of DocExtract's case checks, used to produce the expected
case results in this dataset (and usable as a baseline to score against).

Input: a workflow definition (workflows/<id>.yaml), a case date, and a list of
documents [{"doc_id", "slot", "type" or "label", "data"}]. Output: slot status,
completeness, flags per concept, rule results and an overall status.
"""
from __future__ import annotations

import datetime as dt
from types import SimpleNamespace

from normalize import SEVERITY, compare, to_date

ORDER = {"mismatch": 4, "missing": 3, "not_comparable": 2, "partial_match": 1, "match": 0}


def get_path(data, path):
    """'a/0/b' -> value; returns (found_in_schema, value)."""
    cur = data
    for part in path.split("/"):
        if isinstance(cur, dict):
            if part not in cur:
                return False, None
            cur = cur[part]
        elif isinstance(cur, list):
            try:
                cur = cur[int(part)]
            except (ValueError, IndexError):
                return True, None
        else:
            return True, None
    return True, cur


def resolve(field, docs_by_slot):
    """Yield (doc, field_label, present_in_schema, value) for a link field over all docs in the slot."""
    if isinstance(field, dict) and "join" in field:
        parts = field["join"]
        slot = parts[0].split(".", 1)[0]
        for doc in docs_by_slot.get(slot, []):
            vals, present = [], False
            for p in parts:
                found, v = get_path(doc["data"], p.split(".", 1)[1])
                present = present or found
                if v not in (None, ""):
                    vals.append(str(v))
            yield doc, "+".join(p.split(".", 1)[1] for p in parts), present, (" ".join(vals) if vals else None)
        return
    slot, path = field.split(".", 1)
    for doc in docs_by_slot.get(slot, []):
        found, v = get_path(doc["data"], path)
        yield doc, path, found, v


def _currency(doc):
    return (doc["data"] or {}).get("currency")


def check_link(link, docs_by_slot):
    kind = link["kind"]
    if kind == "table":
        return check_table(link, docs_by_slot)
    values = []
    for f in link["fields"]:
        for doc, label, present, v in resolve(f, docs_by_slot):
            if not present:
                continue
            values.append({"document": doc["doc_id"], "slot": doc["slot"], "field": label,
                           "value": v, "_cur": _currency(doc)})
    if len(values) < 2:
        return None
    present = [x for x in values if x["value"] not in (None, "", [])]
    missing = [x for x in values if x["value"] in (None, "", [])]
    worst, warnings, odd = "match", set(), set()
    for i in range(len(present)):
        for j in range(i + 1, len(present)):
            a, b = present[i], present[j]
            st, w = compare(kind, a["value"], b["value"], link.get("tolerance"), a["_cur"], b["_cur"])
            if w:
                warnings.add(w)
            if st == "mismatch":
                odd.update([a["document"], b["document"]])
            if ORDER[st] > ORDER[worst]:
                worst = st
    if missing and ORDER["missing"] > ORDER[worst]:
        worst = "missing"
    if len(present) < 2 and not missing:
        return None
    # the odd one out: documents that disagree with the majority value
    if worst == "mismatch" and len(present) >= 3:
        groups = []
        for x in present:
            for g in groups:
                if compare(kind, g[0]["value"], x["value"], link.get("tolerance"), g[0]["_cur"], x["_cur"])[0] in ("match", "partial_match"):
                    g.append(x)
                    break
            else:
                groups.append([x])
        groups.sort(key=len, reverse=True)
        if len(groups) > 1 and len(groups[0]) > len(groups[1]):
            odd = {x["document"] for g in groups[1:] for x in g}
    for x in values:
        x.pop("_cur", None)
    return {"concept": link["concept"], "kind": kind, "status": worst,
            "severity": link.get("severity", SEVERITY.get(kind, "low")) if worst in ("mismatch", "missing") else None,
            "warnings": sorted(warnings), "disagreeing_documents": sorted(odd) if worst == "mismatch" else [],
            "missing_in": sorted({x["document"] for x in missing}), "values": values}


def check_table(link, docs_by_slot):
    tables = []
    for f in link["fields"]:
        slot = f.split(".", 1)[0]
        for doc, label, present, v in resolve(f, docs_by_slot):
            if present:
                tables.append((doc, slot, v or []))
    if len(tables) < 2:
        return None
    keymap = link["key"]
    rows = {}
    for doc, slot, tab in tables:
        for row in tab:
            k = str(row.get(keymap[slot]) or "").strip().lower()
            rows.setdefault(k, {})[doc["doc_id"]] = (slot, row)
    row_results, worst = [], "match"
    for k, per_doc in rows.items():
        res = {"key": k, "status": "match", "missing_in": [], "columns": {}}
        for doc, slot, tab in tables:
            if doc["doc_id"] not in per_doc:
                res["missing_in"].append(doc["doc_id"])
        if res["missing_in"]:
            res["status"] = "missing"
        for col, per_slot in link["compare"].items():
            vals = [(d, per_doc[d][1].get(per_slot[s])) for d, (s, r) in per_doc.items() if s in per_slot]
            vals = [(d, v) for d, v in vals if v is not None]
            st = "match"
            for i in range(len(vals)):
                for j in range(i + 1, len(vals)):
                    kind = "identifier" if col.endswith("code") else "quantity"
                    s2, _ = compare(kind, vals[i][1], vals[j][1])
                    if s2 == "mismatch":
                        st = "mismatch"
            res["columns"][col] = {"status": st, "values": {d: v for d, v in vals}}
            if st == "mismatch":
                res["status"] = "mismatch"
        if ORDER[res["status"]] > ORDER[worst]:
            worst = res["status"]
        row_results.append(res)
    return {"concept": link["concept"], "kind": "table", "status": worst,
            "severity": link.get("severity", "high") if worst in ("mismatch", "missing") else None, "warnings": [],
            "disagreeing_documents": sorted({d for r in row_results if r["status"] == "mismatch"
                                             for c in r["columns"].values() if c["status"] == "mismatch" for d in c["values"]}),
            "missing_in": sorted({d for r in row_results for d in r["missing_in"]}), "rows": row_results}


class _Obj(SimpleNamespace):
    def __getattr__(self, k):
        return None


def _wrap(data):
    return _Obj(**(data or {}))


def eval_rules(wf, docs_by_slot, case_date):
    env_slots = {}
    for slot_def in wf["documents"]:
        s = slot_def["slot"]
        docs = docs_by_slot.get(s, [])
        env_slots[s] = _wrap(docs[0]["data"]) if docs else None
        env_slots[s + "_all"] = [d["data"] for d in docs]
    out = []
    for rule in wf.get("rules", []):
        env = {"d": to_date, "days": lambda a, b: (to_date(b) - to_date(a)).days, "case_date": case_date,
               "abs": abs, "sum": sum, "any": any, "all": all, **env_slots}
        try:
            ok = bool(eval(rule["expr"], {"__builtins__": {}, **env}))
            out.append({"rule": rule["id"], "passed": ok})
        except Exception as e:  # missing slot or value
            out.append({"rule": rule["id"], "passed": None, "error": type(e).__name__})
    return out


def check_case(wf, case_date, documents):
    """documents: [{doc_id, slot (may be None), type/label, data}] -> case result."""
    if isinstance(case_date, str):
        case_date = dt.date.fromisoformat(case_date)
    docs_by_slot, unknown, extra = {}, [], []
    type_to_slot = {}
    for sd in wf["documents"]:
        for t in sd["types"]:
            type_to_slot.setdefault(t, sd["slot"])
    for d in documents:
        label = d.get("label") or d.get("type")
        slot = d.get("slot") or type_to_slot.get(label)
        if label == "unknown" or label is None:
            unknown.append(d["doc_id"])
            continue
        if slot is None:
            extra.append(d["doc_id"])
            continue
        docs_by_slot.setdefault(slot, []).append({**d, "slot": slot})
    slots, missing_required = {}, []
    for sd in wf["documents"]:
        n = len(docs_by_slot.get(sd["slot"], []))
        hi = sd["count"].split("..")[-1]
        if n == 0:
            slots[sd["slot"]] = "missing" if sd["required"] else "not_provided"
            if sd["required"]:
                missing_required.append(sd["slot"])
        elif hi != "n" and n > int(hi):
            slots[sd["slot"]] = "duplicate"
        else:
            slots[sd["slot"]] = "filled"
    flags = [f for f in (check_link(l, docs_by_slot) for l in wf["links"]) if f]
    rules = eval_rules(wf, docs_by_slot, case_date)
    if missing_required:
        status = "incomplete"
    elif unknown or extra or any(f["status"] in ("mismatch", "missing", "not_comparable") for f in flags) or \
            any(r["passed"] is False for r in rules):
        status = "needs_review"
    else:
        status = "complete"
    return {"slots": slots, "completeness": {"missing_required": missing_required, "unknown_documents": unknown,
                                             "extra_documents": extra},
            "flags": flags, "rules": rules, "status": status}
