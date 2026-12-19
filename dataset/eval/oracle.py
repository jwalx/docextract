"""A noisy oracle: turns gold into plausible imperfect predictions.

Used by make_fake_predictions.py and mock_server.py to test the scoring and
benchmark scripts end to end before DocExtract exists. Its numbers say nothing
about DocExtract.
"""
from __future__ import annotations

import copy
import random

LOOKALIKE = {"0": "O", "1": "l", "5": "S", "8": "B", "O": "0", "l": "1"}


def _noisy_value(v, r):
    if isinstance(v, bool) or v is None:
        return v
    if isinstance(v, (int, float)):
        return round(v * r.choice([0.1, 10, 1.01, 0.99]), 2) if isinstance(v, float) else v + r.choice([-1, 1])
    s = str(v)
    if not s:
        return s
    i = r.randrange(len(s))
    ch = s[i]
    return s[:i] + LOOKALIKE.get(ch, r.choice("aeiou")) + s[i + 1:]


def perturb(data, rate=0.05, seed=0, drop_rate=None, row_drop=0.02):
    r = random.Random(seed)
    drop_rate = rate / 3 if drop_rate is None else drop_rate
    d = copy.deepcopy(data)

    def walk(x):
        if isinstance(x, dict):
            for k, v in list(x.items()):
                if isinstance(v, (dict, list)):
                    walk(v)
                    if isinstance(v, list) and v and isinstance(v[0], dict):
                        x[k] = [row for row in v if r.random() > row_drop]
                elif v is not None:
                    u = r.random()
                    if u < drop_rate:
                        x[k] = None
                    elif u < rate:
                        x[k] = _noisy_value(v, r)
        elif isinstance(x, list):
            for i, v in enumerate(x):
                if isinstance(v, (dict, list)):
                    walk(v)
                elif r.random() < rate:
                    x[i] = _noisy_value(v, r)
    walk(d)
    return d


def noisy_label(label, all_labels, rate, seed):
    r = random.Random(seed)
    return r.choice(all_labels) if r.random() < rate else label
