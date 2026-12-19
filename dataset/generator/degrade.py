"""Turn a clean PDF into scanned / photographed variants.

Each variant records, per page, a 3x3 matrix that maps gold boxes in PDF points
(top-left origin) to pixel coordinates in the variant image, so grounding can be
scored on any variant.
"""
from __future__ import annotations

import glob
import math
import os
import random
import subprocess
import tempfile

import numpy as np
from PIL import Image, ImageDraw, ImageFilter

VARIANTS = {
    # name: (dpi, description)
    "clean_scan": (200, "Image-only PDF at 200 dpi, grayscale, light sensor noise"),
    "skew": (200, "Rotated 1.5-6 degrees, slight noise"),
    "noisy": (200, "Gaussian and salt-and-pepper noise, blur, scanner streaks, heavy JPEG compression"),
    "low_res": (96, "96 dpi grayscale, JPEG quality 60"),
    "fax": (200, "1-bit dithered 200 dpi multi-page TIFF (CCITT G4), slight rotation"),
    "photo": (150, "Phone photo: perspective warp, background, uneven lighting, blur (single-page JPEG)"),
}


def rasterize(pdf, dpi):
    tmp = tempfile.mkdtemp(prefix="dxr_")
    subprocess.run(["pdftoppm", "-r", str(dpi), "-gray", "-png", pdf, os.path.join(tmp, "p")], check=True)
    files = sorted(glob.glob(os.path.join(tmp, "p*.png")), key=lambda f: int(f.rsplit("-", 1)[1].split(".")[0]))
    imgs = [Image.open(f).convert("L") for f in files]
    for im in imgs:
        im.load()
    for f in files:
        os.remove(f)
    os.rmdir(tmp)
    return imgs


def _scale(dpi):
    s = dpi / 72.0
    return np.array([[s, 0, 0], [0, s, 0], [0, 0, 1.0]])


def _noise(im, rng, sigma):
    a = np.asarray(im, dtype=np.float32)
    a = a + rng.normal(0, sigma, a.shape)
    return Image.fromarray(np.clip(a, 0, 255).astype(np.uint8))


def _salt_pepper(im, rng, amount):
    a = np.array(im)
    m = rng.random(a.shape)
    a[m < amount / 2] = 0
    a[m > 1 - amount / 2] = 255
    return Image.fromarray(a)


def _rotate(im, deg, fill=255):
    w, h = im.size
    out = im.rotate(deg, resample=Image.BICUBIC, expand=True, fillcolor=fill)
    W, H = out.size
    t = math.radians(deg)
    # PIL rotates counter-clockwise in image coords (y down) -> point mapping
    c, s = math.cos(t), math.sin(t)
    # map original pixel (x, y) -> new: translate to centre, rotate by -t (y down), translate to new centre
    M = np.array([[1, 0, W / 2], [0, 1, H / 2], [0, 0, 1]]) @ np.array([[c, s, 0], [-s, c, 0], [0, 0, 1]]) @ \
        np.array([[1, 0, -w / 2], [0, 1, -h / 2], [0, 0, 1]])
    return out, M


def _homography(src, dst):
    A, b = [], []
    for (x, y), (u, v) in zip(src, dst):
        A.append([x, y, 1, 0, 0, 0, -u * x, -u * y]); b.append(u)
        A.append([0, 0, 0, x, y, 1, -v * x, -v * y]); b.append(v)
    h = np.linalg.solve(np.array(A, float), np.array(b, float))
    return np.append(h, 1).reshape(3, 3)


def _photo(im, rng):
    w, h = im.size
    pad = int(0.12 * max(w, h))
    W, H = w + 2 * pad, h + 2 * pad
    j = lambda k: rng.uniform(-k, k)
    src = [(0, 0), (w, 0), (w, h), (0, h)]
    dst = [(pad + j(pad * 0.6), pad + j(pad * 0.6)), (pad + w + j(pad * 0.6), pad + j(pad * 0.6)),
           (pad + w + j(pad * 0.5), pad + h + j(pad * 0.5)), (pad + j(pad * 0.5), pad + h + j(pad * 0.5))]
    Hf = _homography(src, dst)          # page -> photo
    Hi = np.linalg.inv(Hf)              # photo -> page (what PIL wants)
    Hi = Hi / Hi[2, 2]
    rgb = im.convert("RGB")
    bg_col = tuple(int(c) for c in rng.choice([(96, 72, 52), (60, 60, 64), (150, 140, 120), (35, 45, 60)]))
    warped = rgb.transform((W, H), Image.PERSPECTIVE, tuple(Hi.flatten()[:8]), resample=Image.BICUBIC, fillcolor=(255, 0, 255))
    a = np.asarray(warped).astype(np.float32)
    mask = (a[..., 0] == 255) & (a[..., 1] == 0) & (a[..., 2] == 255)
    bg = np.empty_like(a)
    bg[...] = bg_col
    bg += rng.normal(0, 10, bg.shape)
    a[mask] = bg[mask]
    # uneven lighting: linear gradient plus a soft shadow
    yy, xx = np.mgrid[0:H, 0:W]
    gx, gy = rng.uniform(-0.25, 0.25), rng.uniform(-0.25, 0.25)
    light = 1.0 + gx * (xx / W - 0.5) + gy * (yy / H - 0.5)
    cx, cy = rng.uniform(0, W), rng.uniform(0, H)
    light -= 0.18 * np.exp(-(((xx - cx) / (W * 0.35)) ** 2 + ((yy - cy) / (H * 0.35)) ** 2))
    a = a * light[..., None]
    a[..., 0] *= rng.uniform(0.98, 1.04)
    a[..., 2] *= rng.uniform(0.92, 1.0)
    out = Image.fromarray(np.clip(a, 0, 255).astype(np.uint8)).filter(ImageFilter.GaussianBlur(rng.uniform(0.6, 1.2)))
    return out, Hf


def _streaks(im, rng):
    d = ImageDraw.Draw(im)
    w, h = im.size
    for _ in range(rng.integers(1, 4)):
        x = int(rng.uniform(0, w))
        d.line([(x, 0), (x, h)], fill=int(rng.uniform(120, 200)), width=int(rng.integers(1, 3)))
    return im


def make_variant(pdf, out_base, variant, seed):
    """Write the variant file and return (path, per-page transforms)."""
    rng = np.random.default_rng(seed)
    r = random.Random(seed)
    dpi = VARIANTS[variant][0]
    pages = rasterize(pdf, dpi)
    S = _scale(dpi)
    outs, transforms = [], []
    for im in pages:
        M = S.copy()
        if variant == "clean_scan":
            im = _noise(im, rng, 3)
        elif variant == "skew":
            deg = r.choice([-1, 1]) * r.uniform(1.5, 6)
            im, R = _rotate(im, deg)
            M = R @ M
            im = _noise(im, rng, 5)
        elif variant == "noisy":
            im = im.filter(ImageFilter.GaussianBlur(0.8))
            im = _noise(im, rng, 14)
            im = _salt_pepper(im, rng, 0.006)
            im = _streaks(im, rng)
            deg = r.uniform(-0.8, 0.8)
            im, R = _rotate(im, deg)
            M = R @ M
        elif variant == "low_res":
            im = _noise(im, rng, 4)
        elif variant == "fax":
            deg = r.uniform(-1.2, 1.2)
            im, R = _rotate(im, deg)
            M = R @ M
            im = _noise(im, rng, 18).convert("1")
        elif variant == "photo":
            im, Hf = _photo(im, rng)
            M = Hf @ M
        outs.append(im)
        transforms.append({"width": im.size[0], "height": im.size[1], "dpi": dpi,
                           "pdf_points_to_pixels": [[round(float(v), 6) for v in row] for row in M]})
    if variant == "photo":
        path = out_base + ".jpg"
        outs[0].save(path, "JPEG", quality=82, dpi=(dpi, dpi))
        transforms = transforms[:1]
    elif variant == "fax":
        path = out_base + ".tif"
        outs[0].save(path, save_all=True, append_images=outs[1:], compression="group4", dpi=(dpi, dpi))
    else:
        path = out_base + ".pdf"
        q = {"clean_scan": 80, "skew": 78, "noisy": 40, "low_res": 60}[variant]
        tmpj = []
        for i, im in enumerate(outs):
            # store each page as JPEG inside the PDF to keep files small
            tj = f"{out_base}.__p{i}.jpg"
            im.save(tj, "JPEG", quality=q)
            tmpj.append(Image.open(tj))
        tmpj[0].save(path, "PDF", save_all=True, append_images=tmpj[1:], resolution=dpi)
        for i in range(len(outs)):
            os.remove(f"{out_base}.__p{i}.jpg")
    return path, transforms


def map_box(M, box):
    """Map [x0,y0,x1,y1] in PDF points to an axis-aligned pixel box using matrix M."""
    x0, y0, x1, y1 = box
    pts = np.array([[x0, y0, 1], [x1, y0, 1], [x1, y1, 1], [x0, y1, 1]], float).T
    q = np.array(M) @ pts
    q = q[:2] / q[2]
    return [float(q[0].min()), float(q[1].min()), float(q[0].max()), float(q[1].max())]
