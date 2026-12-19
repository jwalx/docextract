"""PDF drawing helpers that record where every gold value is printed.

Coordinates used by callers are PDF points with the origin at the TOP LEFT of
the page (the convention of DocExtract's output), and recorded boxes are
[x0, y0, x1, y1] in the same system.
"""
from __future__ import annotations

import datetime as dt
import os

from reportlab.lib.colors import Color, HexColor, black
from reportlab.pdfbase import pdfmetrics
from reportlab.pdfbase.ttfonts import TTFont
from reportlab.pdfgen import canvas as rl_canvas

HERE = os.path.dirname(os.path.abspath(__file__))
_FONTS = {
    "Sans": "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    "Sans-Bold": "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
    "Serif": "/usr/share/fonts/truetype/liberation/LiberationSerif-Regular.ttf",
    "Serif-Bold": "/usr/share/fonts/truetype/liberation/LiberationSerif-Bold.ttf",
    "Narrow": "/usr/share/fonts/truetype/crosextra/Carlito-Regular.ttf",
    "Narrow-Bold": "/usr/share/fonts/truetype/crosextra/Carlito-Bold.ttf",
    "Mono": "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
    "Hand": os.path.join(HERE, "fonts", "IndieFlower-Regular.ttf"),
    "Hand2": os.path.join(HERE, "fonts", "ReenieBeanie.ttf"),
}
_registered = False


def register_fonts():
    global _registered
    if _registered:
        return
    for name, path in _FONTS.items():
        pdfmetrics.registerFont(TTFont(name, path))
    _registered = True


FAMILIES = {"sans": ("Sans", "Sans-Bold"), "serif": ("Serif", "Serif-Bold"), "narrow": ("Narrow", "Narrow-Bold")}

# ---------------------------------------------------------------- formatting
MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"]
CUR_SYMBOL = {"GBP": "£", "USD": "$", "EUR": "€", "INR": "₹", "SGD": "S$", "AED": "AED "}


def fmt_date(iso: str | None, style: str) -> str:
    if not iso:
        return ""
    d = dt.date.fromisoformat(iso)
    if style == "iso":
        return d.isoformat()
    if style == "mdy":
        return d.strftime("%m/%d/%Y")
    if style == "dmy_dot":
        return d.strftime("%d.%m.%Y")
    if style == "long":
        return f"{d.day} {MONTHS[d.month - 1]} {d.year}"
    if style == "long_us":
        return f"{MONTHS[d.month - 1]} {d.day}, {d.year}"
    if style == "dmy_dash":
        return f"{d.day:02d}-{MONTHS[d.month - 1].upper()}-{d.year}"
    return d.strftime("%d/%m/%Y")


def fmt_num(v: float | int | None, style: str = "en", decimals: int = 2) -> str:
    if v is None:
        return ""
    s = f"{v:,.{decimals}f}"
    if style == "eu":
        s = s.replace(",", "_").replace(".", ",").replace("_", ".")
    elif style == "in" and decimals >= 0:
        neg = v < 0
        whole, _, frac = f"{abs(v):.{decimals}f}".partition(".")
        if len(whole) > 3:
            head, tail = whole[:-3], whole[-3:]
            groups = []
            while len(head) > 2:
                groups.insert(0, head[-2:])
                head = head[:-2]
            if head:
                groups.insert(0, head)
            whole = ",".join(groups) + "," + tail
        s = ("-" if neg else "") + whole + ("." + frac if frac else "")
    return s


def fmt_money(v: float | None, cur: str, style: str = "en", show: str = "code") -> str:
    if v is None:
        return ""
    n = fmt_num(v, style)
    if show == "symbol":
        return f"{CUR_SYMBOL.get(cur, cur + ' ')}{n}"
    if show == "none":
        return n
    return f"{cur} {n}" if style != "eu" else f"{n} {cur}"


def addr_lines(a: dict | None, abbreviate: bool = False) -> list[str]:
    if not a:
        return []
    l1 = a["line1"]
    if abbreviate:
        from fakedata import STREET_ABBR
        for k, v in STREET_ABBR.items():
            l1 = l1.replace(k, v)
    out = [l1]
    if a.get("line2"):
        out.append(a["line2"])
    out.append(f"{a['city']} {a['postcode']}".strip())
    out.append(a["country"])
    return out


def addr_text(a: dict | None) -> str | None:
    return ", ".join(addr_lines(a)) if a else None


# ---------------------------------------------------------------- canvas
class _NumberedCanvas(rl_canvas.Canvas):
    """Defers page output so 'Page x of y' can be written at save time."""

    def __init__(self, *a, footer=None, **kw):
        super().__init__(*a, **kw)
        self._saved = []
        self._footer = footer

    def showPage(self):
        self._saved.append(dict(self.__dict__))
        self._startPage()

    def save(self):
        n = len(self._saved)
        for i, state in enumerate(self._saved):
            self.__dict__.update(state)
            if self._footer:
                self._footer(self, i + 1, n)
            super().showPage()
        super().save()


class Doc:
    def __init__(self, path: str, size=(595.28, 841.89), family="sans", page_numbers: str | None = "Page {i} of {n}",
                 title: str = "", watermark: str | None = None):
        register_fonts()
        self.path = path
        self.W, self.H = size
        self.reg, self.bold = FAMILIES.get(family, (family, family))
        self.boxes: dict[str, dict] = {}
        self.page = 1
        self.watermark = watermark
        pn = page_numbers

        def footer(c, i, n):
            if pn:
                c.setFont(self.reg, 7.5)
                c.setFillColor(HexColor("#555555"))
                c.drawRightString(self.W - 36, self.H - 20, pn.format(i=i, n=n))
                c.setFillColor(black)
        self.c = _NumberedCanvas(path, pagesize=size, footer=footer)
        self.c.setTitle(title)
        self.c.setAuthor("DocExtract synthetic test set (fictional data)")

    # -- basic primitives (top-left coordinates)
    def _wm(self):
        if not self.watermark:
            return
        c = self.c
        c.saveState()
        c.setFillColor(Color(0.85, 0.1, 0.1, alpha=0.18))
        c.setFont(self.bold, min(self.W, self.H) / 7)
        c.translate(self.W / 2, self.H / 2)
        c.rotate(28)
        c.drawCentredString(0, 0, self.watermark)
        c.restoreState()

    def new_page(self):
        self._wm()
        self.c.showPage()
        self.page += 1

    def width(self, s: str, font: str, size: float) -> float:
        return pdfmetrics.stringWidth(s, font, size)

    def text(self, x, y, s, size=9, bold=False, font=None, key=None, align="left", color=None, record_raw=True):
        s = "" if s is None else str(s)
        f = font or (self.bold if bold else self.reg)
        c = self.c
        c.setFont(f, size)
        if color:
            c.setFillColor(HexColor(color))
        w = self.width(s, f, size)
        if align == "right":
            x0 = x - w
        elif align == "center":
            x0 = x - w / 2
        else:
            x0 = x
        c.drawString(x0, self.H - y, s)
        if color:
            c.setFillColor(black)
        if key and s:
            self.record(key, [x0, y - size * 0.80, x0 + w, y + size * 0.24], s)
        return w

    def record(self, key, bbox, raw):
        bbox = [round(v, 1) for v in bbox]
        if key in self.boxes and self.boxes[key]["page"] == self.page:
            b = self.boxes[key]
            b["bbox"] = [min(b["bbox"][0], bbox[0]), min(b["bbox"][1], bbox[1]),
                         max(b["bbox"][2], bbox[2]), max(b["bbox"][3], bbox[3])]
            b["raw_text"] = (b["raw_text"] + " " + raw).strip()
        else:
            self.boxes[key] = {"page": self.page, "bbox": bbox, "raw_text": raw}

    def lines(self, x, y, lines, size=9, lead=None, key=None, bold=False, font=None):
        lead = lead or size * 1.3
        for i, ln in enumerate(lines):
            self.text(x, y + i * lead, ln, size=size, key=key, bold=bold, font=font)
        return y + len(lines) * lead

    def rect(self, x, y, w, h, fill=None, stroke=True, width=0.6, color="#000000"):
        c = self.c
        c.setLineWidth(width)
        c.setStrokeColor(HexColor(color))
        if fill:
            c.setFillColor(HexColor(fill))
        c.rect(x, self.H - y - h, w, h, stroke=1 if stroke else 0, fill=1 if fill else 0)
        c.setFillColor(black)
        c.setStrokeColor(black)

    def hline(self, x0, x1, y, width=0.6, color="#000000"):
        c = self.c
        c.setLineWidth(width)
        c.setStrokeColor(HexColor(color))
        c.line(x0, self.H - y, x1, self.H - y)
        c.setStrokeColor(black)

    def wrap(self, s, width, size, font=None):
        f = font or self.reg
        words, out, cur = s.split(), [], ""
        for w in words:
            t = (cur + " " + w).strip()
            if self.width(t, f, size) <= width:
                cur = t
            else:
                if cur:
                    out.append(cur)
                cur = w
        if cur:
            out.append(cur)
        return out

    def paragraph(self, x, y, width, segments, size=9.5, lead=None, font=None):
        """segments: list of (text, key|None). Values keep their boxes across line wraps."""
        f = font or self.reg
        lead = lead or size * 1.42
        cx, cy = x, y
        space = self.width(" ", f, size)
        for text, key in segments:
            for word in str(text).split(" "):
                if word == "":
                    continue
                w = self.width(word, f, size)
                if cx + w > x + width and cx > x:
                    cx, cy = x, cy + lead
                self.text(cx, cy, word, size=size, font=f, key=key)
                cx += w + space
        return cy + lead

    # -- composite blocks
    def kv(self, x, y, label, value, key=None, size=9, label_w=95, bold_label=True, sep=":"):
        self.text(x, y, f"{label}{sep}", size=size, bold=bold_label)
        if isinstance(value, list):
            return self.lines(x + label_w, y, value, size=size, key=key)
        self.text(x + label_w, y, value, size=size, key=key)
        return y + size * 1.45

    def boxed_field(self, x, y, w, h, label, value, key=None, size=9, label_size=6.5, font=None, fill=None):
        """Form cell: small label top-left, value (str or list of lines) below."""
        self.rect(x, y, w, h, fill=fill)
        self.text(x + 3, y + label_size + 2, label, size=label_size, color="#333333")
        if value is None or value == "":
            return
        vals = value if isinstance(value, list) else [value]
        yy = y + label_size + 4 + size
        for v in vals:
            if yy > y + h - 1:
                break
            self.text(x + 4, yy, v, size=size, key=key, font=font)
            yy += size * 1.25

    def table(self, x, y, cols, rows, size=8.5, key=None, header_fill="#e8e8e8", zebra=None, bottom=60,
              grid=True, header_repeat="(continued)", on_new_page=None, row_h=None):
        """cols: list of (header, width, align, field). rows: list of dicts with printed strings per field.
        key: array path prefix, e.g. 'line_items' -> boxes 'line_items/0/amount'. Paginates."""
        row_h = row_h or size * 1.75
        total_w = sum(c[1] for c in cols)

        def header(yy):
            self.rect(x, yy, total_w, row_h, fill=header_fill, stroke=grid)
            cx = x
            for h, w, al, _ in cols:
                tx = cx + 3 if al == "left" else (cx + w - 3 if al == "right" else cx + w / 2)
                self.text(tx, yy + row_h * 0.68, h, size=size, bold=True, align=al)
                cx += w
            return yy + row_h

        yy = header(y)
        for i, row in enumerate(rows):
            if yy + row_h > self.H - bottom:
                self.new_page()
                yy = on_new_page() if on_new_page else 50
                if header_repeat:
                    self.text(x, yy - 4, header_repeat, size=7, color="#555555")
                    yy += 6
                yy = header(yy)
            if zebra and i % 2:
                self.rect(x, yy, total_w, row_h, fill=zebra, stroke=False)
            if grid:
                self.rect(x, yy, total_w, row_h, stroke=True, width=0.3)
            cx = x
            for h, w, al, field in cols:
                v = row.get(field, "")
                tx = cx + 3 if al == "left" else (cx + w - 3 if al == "right" else cx + w / 2)
                k = f"{key}/{row['_i']}/{field}" if key is not None and "_i" in row and not field.startswith("_") else None
                self.text(tx, yy + row_h * 0.68, v, size=size, align=al, key=k)
                cx += w
            yy += row_h
        return yy

    def save(self):
        self._wm()
        self.c.showPage()
        self.c.save()
        return self.page
