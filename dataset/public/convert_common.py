"""Write a converted public dataset in the same layout as the synthetic set, so the
eval/ scorers work on it unchanged with --root <output folder>."""
from __future__ import annotations

import json
import os
import shutil

HERE = os.path.dirname(os.path.abspath(__file__))


class Writer:
    def __init__(self, out, source_id, schemas=()):
        self.out, self.source = out, source_id
        for d in ("data/documents", "data/gold", "data/index", "schemas"):
            os.makedirs(os.path.join(out, d), exist_ok=True)
        for s in schemas:
            shutil.copy(os.path.join(HERE, "schemas", f"{s}.json"), os.path.join(out, "schemas", f"{s}.json"))
        self.rows = []

    def add(self, doc_id, image_bytes_or_path, ext, doc_type, label, data, split="test", extra=None):
        rel = f"data/documents/{doc_id}{ext}"
        dst = os.path.join(self.out, rel)
        if isinstance(image_bytes_or_path, (bytes, bytearray)):
            open(dst, "wb").write(image_bytes_or_path)
        else:
            shutil.copy(image_bytes_or_path, dst)
        gold = {"document_id": doc_id, "doc_type": doc_type, "label": label, "workflow": self.source, "case_id": None,
                "split": split, "layout": None, "tags": ["public", self.source], "data": data, "fields": {}, "pages": 1,
                "page_labels": [{"page": 1, "label": label}], "files": {"public_scan": rel}, "image_transforms": {},
                "source": self.source, **(extra or {})}
        g = f"data/gold/{doc_id}.gold.json"
        json.dump(gold, open(os.path.join(self.out, g), "w"), ensure_ascii=False, indent=1)
        self.rows.append({"file": rel, "doc_id": doc_id, "variant": "public_scan", "workflow": self.source, "case_id": None,
                          "split": split, "label": label, "doc_type": doc_type, "pages": 1, "layout": None,
                          "tags": ["public", self.source], "gold": g})

    def close(self):
        with open(os.path.join(self.out, "data/index/files.jsonl"), "w") as f:
            for r in self.rows:
                f.write(json.dumps(r) + "\n")
        print(f"{self.source}: {len(self.rows)} documents -> {self.out}")
