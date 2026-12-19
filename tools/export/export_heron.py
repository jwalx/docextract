#!/usr/bin/env python3
"""Export the Docling Heron layout model (RT-DETRv2, Apache-2.0) to ONNX.

    pip install torch transformers onnx onnxruntime pillow
    python tools/export/export_heron.py --out models/layout/heron.onnx [--check page.png]

The ONNX model takes `pixel_values` [1, 3, 640, 640] (RGB / 255) and returns
`logits` [1, Q, 17] and `pred_boxes` [1, Q, 4] (normalised cx, cy, w, h),
which is what crates/layout reads. `--check` runs both PyTorch and ONNX
Runtime on one image and reports the largest difference, so the export can be
trusted before use.
"""
import argparse

import numpy as np
import torch
from transformers import AutoModelForObjectDetection

REPO = "ds4sd/docling-layout-heron"


class Raw(torch.nn.Module):
    def __init__(self, m):
        super().__init__()
        self.m = m

    def forward(self, pixel_values):
        o = self.m(pixel_values=pixel_values)
        return o.logits, o.pred_boxes


def load_image(path, size):
    from PIL import Image
    img = Image.open(path).convert("RGB").resize((size, size), Image.BILINEAR)
    return torch.from_numpy(np.asarray(img, dtype=np.float32).transpose(2, 0, 1)[None] / 255.0)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", required=True)
    ap.add_argument("--repo", default=REPO)
    ap.add_argument("--size", type=int, default=640)
    ap.add_argument("--opset", type=int, default=17)
    ap.add_argument("--check", help="an image to compare PyTorch and ONNX outputs on")
    a = ap.parse_args()
    model = AutoModelForObjectDetection.from_pretrained(a.repo).eval()
    print("labels:", model.config.id2label)
    wrapped = Raw(model)
    dummy = torch.rand(1, 3, a.size, a.size)
    torch.onnx.export(wrapped, (dummy,), a.out, input_names=["pixel_values"], output_names=["logits", "pred_boxes"], opset_version=a.opset)
    print("wrote", a.out)
    if a.check:
        import onnxruntime as ort
        x = load_image(a.check, a.size)
        with torch.no_grad():
            tl, tb = wrapped(x)
        s = ort.InferenceSession(a.out, providers=["CPUExecutionProvider"])
        ol, ob = s.run(None, {"pixel_values": x.numpy()})
        print("max |logits| diff:", float(np.abs(ol - tl.numpy()).max()))
        print("max |boxes| diff: ", float(np.abs(ob - tb.numpy()).max()))


if __name__ == "__main__":
    main()
