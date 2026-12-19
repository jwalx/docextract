#!/usr/bin/env python3
"""Turn the dataset scorers' JSON reports into one Markdown summary.

    python tools/report/report.py reports/extraction.json reports/classification.json reports/cases.json reports/speed.json > reports/summary.md
"""
import json
import sys


def pick(d, *keys):
    for k in keys:
        if isinstance(d, dict) and k in d:
            d = d[k]
        else:
            return None
    return d


def fmt(v):
    return f"{v:.3f}" if isinstance(v, float) else ("-" if v is None else str(v))


def main(paths):
    print("# DocExtract evaluation\n")
    for p in paths:
        r = json.load(open(p))
        print(f"## {p}\n")
        rows = []
        for k, v in r.items():
            if isinstance(v, (int, float, str)) or v is None:
                rows.append((k, v))
            elif isinstance(v, dict) and all(isinstance(x, (int, float)) or x is None for x in v.values()) and len(v) <= 6:
                rows.append((k, ", ".join(f"{a} {fmt(b)}" for a, b in v.items())))
        print("| Metric | Value |\n|---|---|")
        for k, v in rows:
            print(f"| {k} | {fmt(v)} |")
        print()


if __name__ == "__main__":
    main(sys.argv[1:])
