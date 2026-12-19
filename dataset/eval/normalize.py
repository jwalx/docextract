"""Value normalisers shared by the scorers and the cross-document reference checker.

They follow the DocExtract design: identifiers fold look-alike characters,
organisations drop legal suffixes, people compare name parts, dates compare as
ISO dates, amounts as numbers (with currency), addresses on number, postcode and
street.
"""
from __future__ import annotations

import datetime as dt
import re
import unicodedata
from difflib import SequenceMatcher

LEGAL = {"ltd", "limited", "llc", "l", "c", "inc", "incorporated", "corp", "corporation", "gmbh", "ag", "pvt", "private", "plc",
         "pte", "fze", "co", "company", "sa", "srl", "bv", "the"}
ABBR = {"rd": "road", "st": "street", "ave": "avenue", "dr": "drive", "ln": "lane", "pl": "place", "tce": "terrace",
        "cres": "crescent", "ct": "court", "apt": "flat", "no": "number"}
FOLD = str.maketrans({"O": "0", "I": "1", "S": "5"})


def strip_accents(s: str) -> str:
    return "".join(ch for ch in unicodedata.normalize("NFKD", s) if not unicodedata.combining(ch))


def norm_text(s) -> str:
    if s is None:
        return ""
    s = strip_accents(str(s)).lower()
    s = re.sub(r"[^\w\s]", " ", s)
    return re.sub(r"\s+", " ", s).strip()


def norm_identifier(s) -> str:
    if s is None:
        return ""
    return re.sub(r"[\s\-\./]", "", str(s)).upper()


def fold_identifier(s) -> str:
    return norm_identifier(s).translate(FOLD)


def norm_org(s) -> str:
    t = norm_text(str(s).replace("&", " and ")) if s is not None else ""
    return " ".join(w for w in t.split() if w not in LEGAL)


def norm_person(s) -> list[str]:
    if s is None:
        return []
    s = str(s)
    if "," in s:  # "Surname, Given names"
        last, _, first = s.partition(",")
        s = f"{first} {last}"
    return sorted(norm_text(s).split())


def to_date(v):
    if v is None or v == "":
        return None
    if isinstance(v, dt.date):
        return v
    s = str(v).strip()
    for fmt in ("%Y-%m-%d", "%d/%m/%Y", "%m/%d/%Y", "%d.%m.%Y", "%d %b %Y", "%b %d, %Y", "%d-%b-%Y", "%d %B %Y"):
        try:
            return dt.datetime.strptime(s, fmt).date()
        except ValueError:
            pass
    return None


def to_number(v):
    if v is None or v == "":
        return None
    if isinstance(v, (int, float)):
        return float(v)
    s = re.sub(r"[^\d,.\-]", "", str(v))
    if s.count(",") and s.count("."):
        s = s.replace(",", "") if s.rfind(".") > s.rfind(",") else s.replace(".", "").replace(",", ".")
    elif s.count(",") == 1 and len(s.split(",")[1]) == 2:
        s = s.replace(",", ".")
    else:
        s = s.replace(",", "")
    try:
        return float(s)
    except ValueError:
        return None


def norm_address(s) -> dict:
    t = norm_text(s)
    words = [ABBR.get(w, w) for w in t.split()]
    t = " ".join(words)
    nums = re.findall(r"\b\d+[a-z]?\b", t)
    return {"text": t, "number": nums[0] if nums else None, "tokens": set(words)}


def sim(a: str, b: str) -> float:
    if not a and not b:
        return 1.0
    return SequenceMatcher(None, a, b).ratio()


def token_sort_sim(a: str, b: str) -> float:
    return sim(" ".join(sorted(a.split())), " ".join(sorted(b.split())))


# ---------------------------------------------------------------- pairwise comparison by kind
def compare(kind: str, a, b, tolerance=None, cur_a=None, cur_b=None) -> tuple[str, str | None]:
    """Return (status, warning) with status in match | partial_match | mismatch | not_comparable."""
    if kind == "identifier":
        na, nb = norm_identifier(a), norm_identifier(b)
        if na == nb:
            return "match", None
        if fold_identifier(a) == fold_identifier(b):
            return "match", "lookalike_characters"
        return "mismatch", None
    if kind == "identifier_set":
        sa = {fold_identifier(x) for x in (a or [])}
        sb = {fold_identifier(x) for x in (b or [])}
        return ("match", None) if sa == sb else ("mismatch", None)
    if kind == "organisation":
        s = token_sort_sim(norm_org(a), norm_org(b))
        if s >= 0.95:
            return "match", None
        if s >= 0.85:
            return "partial_match", None
        return "mismatch", None
    if kind == "person":
        pa, pb = norm_person(a), norm_person(b)
        if pa == pb:
            return "match", None
        sa, sb = set(pa), set(pb)
        small, big = (sa, sb) if len(sa) <= len(sb) else (sb, sa)
        if small and small < big:
            return "partial_match", "name_part_missing"
        # initials: every token of one side equals a token or the initial of a token on the other
        def init_ok(x, y):
            return all(any(t == u or (len(t) == 1 and u.startswith(t)) or (len(u) == 1 and t.startswith(u)) for u in y) for t in x)
        if len(pa) == len(pb) and init_ok(pa, pb) and init_ok(pb, pa):
            return "match", "initials"
        return "mismatch", None
    if kind == "date":
        da, db = to_date(a), to_date(b)
        tol = int(tolerance or 0)
        if da is None or db is None:
            return "not_comparable", "unparseable_date"
        return ("match", None) if abs((da - db).days) <= tol else ("mismatch", None)
    if kind in ("amount", "quantity"):
        if kind == "amount" and cur_a and cur_b and cur_a.upper() != cur_b.upper():
            return "not_comparable", "currency_differs"
        na, nb = to_number(a), to_number(b)
        if na is None or nb is None:
            return "not_comparable", "unparseable_number"
        tol = 0.01 if kind == "amount" else 0.0
        if tolerance:
            t = str(tolerance)
            tol = max(abs(na), abs(nb)) * float(t[:-1]) / 100 if t.endswith("%") else float(t)
        return ("match", None) if abs(na - nb) <= tol + 1e-9 else ("mismatch", None)
    if kind == "address":
        A, B = norm_address(a), norm_address(b)
        if A["text"] == B["text"]:
            return "match", None
        if A["number"] != B["number"]:
            return "mismatch", None
        s = sim(A["text"], B["text"])
        if s >= 0.9:
            return "match", None
        if s >= 0.75:
            return "partial_match", None
        return "mismatch", None
    # text
    ta, tb = norm_text(a), norm_text(b)
    if ta == tb:
        return "match", None
    s = token_sort_sim(ta, tb)
    if s >= 0.9:
        return "partial_match", None
    return "mismatch", None


SEVERITY = {"identifier": "high", "identifier_set": "high", "amount": "high", "quantity": "high", "date": "high", "table": "high",
            "person": "low", "organisation": "low", "address": "low", "text": "low"}
