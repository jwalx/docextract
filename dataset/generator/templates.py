"""One renderer per document type. Each prints exactly the gold values it is given
(formatted per the style) and records the box of every value it prints.

render(doc_type, data, style, path) -> (page_count, boxes)
"""
from __future__ import annotations

from render import Doc, fmt_date, fmt_money, fmt_num

A4 = (595.28, 841.89)
LETTER = (612, 792)
CARD = (243.0, 153.0)
PASSPORT = (354.0, 249.0)


class Ctx:
    def __init__(self, style):
        self.s = style
        self.cur = None

    def d(self, iso):
        return fmt_date(iso, self.s.get("date", "dmy"))

    def m(self, v, cur=None):
        return fmt_money(v, cur or self.cur, self.s.get("num", "en"), self.s.get("money", "code"))

    def n(self, v, dec=2):
        return fmt_num(v, self.s.get("num", "en"), dec)

    def q(self, v):
        if v is None:
            return ""
        return fmt_num(v, self.s.get("num", "en"), 0 if float(v).is_integer() else 2)

    def L(self, options):
        """Pick a label wording by layout variant (A/B/C)."""
        i = "ABC".index(self.s.get("layout", "A")) % len(options)
        return options[i]


def lines_of(addr):
    return [p.strip() for p in addr.split(", ")] if addr else []


def new_doc(path, style, title, size=None, watermark=None, page_numbers="Page {i} of {n}"):
    size = size or (LETTER if style.get("paper") == "letter" else A4)
    return Doc(path, size=size, family=style.get("family", "sans"), title=title, watermark=watermark,
               page_numbers=page_numbers)


def letterhead(doc, c, name, addr, title, right_kv, accent="#1f4e79"):
    """Three header layouts. right_kv: list of (label, value, key)."""
    lay = c.s.get("layout", "A")
    W = doc.W
    if lay == "A":
        doc.text(40, 58, name, size=14, bold=True, key=right_kv and None)
        y = doc.lines(40, 74, lines_of(addr), size=8.5)
        doc.text(W - 40, 58, title, size=18, bold=True, align="right", color=accent)
        yy = 80
        for lab, val, key in right_kv:
            doc.text(W - 190, yy, lab, size=8.5, bold=True)
            doc.text(W - 40, yy, val, size=8.5, align="right", key=key)
            yy += 13
        return max(y, yy) + 14
    if lay == "B":
        doc.text(W / 2, 52, title.upper(), size=17, bold=True, align="center")
        doc.hline(40, W - 40, 62, width=1.2)
        doc.text(40, 82, name, size=12, bold=True)
        y = doc.lines(40, 96, lines_of(addr), size=8.5)
        yy = 82
        for lab, val, key in right_kv:
            doc.text(W - 220, yy, lab + ":", size=8.5)
            doc.text(W - 125, yy, val, size=8.5, key=key, bold=True)
            yy += 13
        return max(y, yy) + 14
    # C: coloured band
    doc.rect(0, 0, W, 70, fill=accent, stroke=False)
    doc.text(40, 42, title, size=20, bold=True, color="#ffffff")
    doc.text(W - 40, 30, name, size=11, bold=True, align="right", color="#ffffff")
    for i, ln in enumerate(lines_of(addr)):
        doc.text(W - 40, 43 + i * 9.5, ln, size=7, align="right", color="#ffffff")
    yy = 92
    for i, (lab, val, key) in enumerate(right_kv):
        col = i % 3
        row = i // 3
        x = 40 + col * 175
        doc.text(x, yy + row * 26, lab.upper(), size=6.5, color="#555555")
        doc.text(x, yy + row * 26 + 11, val, size=9.5, key=key, bold=True)
    return yy + ((len(right_kv) + 2) // 3) * 26 + 10


def record_name(doc, key, x, y, value, c, size=9.5, bold=False):
    doc.text(x, y, value, size=size, key=key, bold=bold)


def party_block(doc, x, y, label, name, addr, name_key, addr_key, extra=(), w=240):
    doc.text(x, y, label, size=7.5, bold=True, color="#444444")
    y += 12
    if name:
        doc.text(x, y, name, size=9.5, bold=True, key=name_key)
        y += 12
    for ln in lines_of(addr):
        doc.text(x, y, ln, size=8.5, key=addr_key)
        y += 11
    for lab, val, key in extra:
        if val:
            doc.text(x, y, f"{lab} ", size=8.5)
            doc.text(x + doc.width(f"{lab} ", doc.reg, 8.5), y, val, size=8.5, key=key)
            y += 11
    return y


def totals(doc, c, y, rows, x_label=None, x_val=None):
    x_label = x_label or doc.W - 230
    x_val = x_val or doc.W - 42
    for lab, val, key, strong in rows:
        if val is None:
            continue
        doc.text(x_label, y, lab, size=9, bold=strong)
        doc.text(x_val, y, c.m(val), size=9.5 if strong else 9, bold=strong, align="right", key=key)
        y += 14
    return y


def footer_note(doc, text, y=None):
    y = y or doc.H - 40
    doc.text(40, y, text, size=6.5, color="#666666")


# ====================================================================== identity
def id_card(d, s, path):
    c = Ctx(s)
    doc = Doc(path, size=CARD, family="sans", page_numbers=None, title="Specimen identity card", watermark="SPECIMEN")
    W, H = CARD
    doc.rect(0, 0, W, H, fill="#e9f1f7", stroke=False)
    doc.rect(0, 0, W, 24, fill="#2b5d84", stroke=False)
    doc.text(8, 10, "REPUBLIC OF UTOPIA", size=6.5, bold=True, color="#ffffff")
    doc.text(8, 19, c.L(["IDENTITY CARD", "NATIONAL ID CARD", "IDENTITY CARD / CARTE D'IDENTITE"]), size=6, color="#ffffff")
    doc.text(W - 8, 15, "SPECIMEN", size=8, bold=True, align="right", color="#ffdddd")
    # photo placeholder: plain silhouette, no face
    doc.rect(8, 32, 50, 64, fill="#c9d3dc")
    doc.c.setFillColorRGB(0.55, 0.6, 0.66)
    doc.c.circle(33, H - 52, 11, stroke=0, fill=1)
    doc.c.ellipse(15, H - 96, 51, H - 70, stroke=0, fill=1)
    pos = [(66, 32, "Surname", d["surname"], "surname"), (66, 46, "Given names", d["given_names"], "given_names"),
           (66, 60, "Date of birth", c.d(d["date_of_birth"]), "date_of_birth"), (162, 60, "Sex", d["sex"], "sex"),
           (66, 74, "Nationality", d["nationality"], "nationality"), (162, 74, "Place of birth", d["place_of_birth"], "place_of_birth"),
           (66, 88, "Card no.", d["document_number"], "document_number"), (162, 88, "Date of issue", c.d(d["date_of_issue"]), "date_of_issue"),
           (66, 102, "Date of expiry", c.d(d["date_of_expiry"]), "date_of_expiry")]
    for xx, yy, lab, val, key in pos:
        doc.text(xx, yy + 4, lab, size=4.2, color="#555555")
        doc.text(xx, yy + 10.5, val or "", size=6, key=key, bold=key in ("surname", "document_number"))
    if d.get("address"):
        doc.text(8, 121, "Address", size=4.2, color="#555555")
        doc.text(8, 127.5, d["address"], size=5.0, key="address")
    doc.text(8, 134, "Authority", size=4.2, color="#555555")
    doc.text(8, 140.5, d["issuing_authority"] or "", size=5.0, key="issuing_authority")
    doc.text(W - 8, 149, "Not a valid document - test specimen with fictional data", size=3.6, align="right", color="#aa0000")
    return doc.save(), doc.boxes


def passport(d, s, path):
    c = Ctx({**s, "date": "dmy_dash"})
    doc = Doc(path, size=PASSPORT, family="sans", page_numbers=None, title="Specimen passport data page", watermark="SPECIMEN")
    W, H = PASSPORT
    doc.rect(0, 0, W, H, fill="#f3efe4", stroke=False)
    doc.text(12, 16, "UTOPIA", size=8, bold=True, color="#5b3a1a")
    doc.text(W / 2, 16, "PASSPORT / PASSEPORT", size=8, bold=True, align="center", color="#5b3a1a")
    doc.text(W - 12, 16, "SPECIMEN", size=9, bold=True, align="right", color="#b00000")
    doc.rect(12, 28, 78, 98, fill="#d9d2c3")
    doc.c.setFillColorRGB(0.62, 0.58, 0.5)
    doc.c.circle(51, H - 60, 15, stroke=0, fill=1)
    doc.c.ellipse(24, H - 126, 78, H - 88, stroke=0, fill=1)
    x = 100
    rows = [[("Type", "P", None), ("Code", "UTO", None), ("Passport No.", d["passport_number"], "passport_number")],
            [("Surname", d["surname"], "surname")], [("Given names", d["given_names"], "given_names")],
            [("Nationality", d["nationality"], "nationality"), ("Sex", d["sex"], "sex")],
            [("Date of birth", c.d(d["date_of_birth"]), "date_of_birth"), ("Place of birth", d["place_of_birth"], "place_of_birth")],
            [("Date of issue", c.d(d["date_of_issue"]), "date_of_issue"), ("Authority", d["issuing_authority"], "issuing_authority")],
            [("Date of expiry", c.d(d["date_of_expiry"]), "date_of_expiry")]]
    y = 30
    for row in rows:
        xx = x
        for lab, val, key in row:
            doc.text(xx, y + 4, lab, size=4.8, color="#5b5b5b")
            doc.text(xx, y + 12, val or "", size=7, key=key, bold=key in ("surname", "passport_number"))
            xx += 48 if lab in ("Type", "Code") else 115
        y += 17.5
    doc.rect(0, H - 52, W, 52, fill="#ffffff", stroke=False)
    doc.text(10, H - 32, d["mrz_line1"] or "", size=7.6, font="Mono", key="mrz_line1")
    doc.text(10, H - 16, d["mrz_line2"] or "", size=7.6, font="Mono", key="mrz_line2")
    return doc.save(), doc.boxes


def insurance_card(d, s, path):
    c = Ctx(s)
    doc = Doc(path, size=CARD, family="sans", page_numbers=None, title="Specimen member card")
    W, H = CARD
    doc.rect(0, 0, W, H, fill="#ffffff", stroke=False)
    doc.rect(0, 0, W, 30, fill="#0f7b6c", stroke=False)
    doc.text(10, 19, d["insurer_name"] or "", size=8.5, bold=True, color="#ffffff", key="insurer_name")
    doc.text(W - 8, 12, "SPECIMEN", size=6.5, bold=True, align="right", color="#ffe0e0")
    rows = [("Member", d["member_name"], "member_name"), ("Member ID", d["member_id"], "member_id"),
            ("Group", d["group_number"], "group_number"), ("Plan", d["plan_name"], "plan_name"),
            ("DOB", c.d(d["date_of_birth"]), "date_of_birth"), ("Effective", c.d(d["effective_date"]), "effective_date")]
    y = 44
    for lab, val, key in rows:
        doc.text(10, y, lab, size=5.5, color="#555555")
        doc.text(62, y, val or "", size=7.2, key=key, bold=key in ("member_id", "member_name"))
        y += 14
    doc.text(W - 8, H - 8, "Fictional insurer - test data only", size=3.8, align="right", color="#aa0000")
    return doc.save(), doc.boxes


# ====================================================================== household / banking
def utility_bill(d, s, path):
    c = Ctx(s)
    c.cur = d["currency"]
    doc = new_doc(path, s, "Utility bill")
    y = _issuer_header(doc, c, d["provider_name"], "provider_name", s["_provider_addr"], None,
                       c.L(["Your Bill", "Electricity Bill", "Statement of Charges"]),
                       [(c.L(["Account number", "Account no.", "Customer ref"]), d["account_number"], "account_number"),
                        ("Bill date", c.d(d["bill_date"]), "bill_date"), ("Due date", c.d(d["due_date"]), "due_date")],
                       "#2e7d32")
    y = party_block(doc, 40, y + 6, c.L(["Bill to / service address", "Supply address", "Customer"]),
                    d["customer_name"], d["service_address"], "customer_name", "service_address")
    y += 14
    doc.text(40, y, f"Billing period: ", size=9, bold=True)
    x = 40 + doc.width("Billing period: ", doc.bold, 9)
    w = doc.text(x, y, c.d(d["billing_period_start"]), size=9, key="billing_period_start")
    doc.text(x + w + 4, y, "to", size=9)
    doc.text(x + w + 18, y, c.d(d["billing_period_end"]), size=9, key="billing_period_end")
    y += 22
    rows = [{"_i": i, "description": ch["description"], "amount": c.m(ch["amount"])} for i, ch in enumerate(d["charges"])]
    y = doc.table(40, y, [("Description", 360, "left", "description"), ("Amount", 155, "right", "amount")], rows, key="charges")
    y += 10
    doc.rect(doc.W - 250, y, 210, 26, fill="#eef6ee")
    doc.text(doc.W - 242, y + 17, c.L(["Total amount due", "Amount due", "Please pay"]), size=10, bold=True)
    doc.text(doc.W - 48, y + 17, c.m(d["amount_due"]), size=11, bold=True, align="right", key="amount_due")
    footer_note(doc, "Fictional provider. Test document generated for DocExtract evaluation; not a real bill.")
    return doc.save(), doc.boxes


def bank_statement(d, s, path):
    c = Ctx(s)
    c.cur = d["currency"]
    doc = new_doc(path, s, "Bank statement")
    W = doc.W

    def head():
        doc.text(40, 50, d["bank_name"], size=15, bold=True, key="bank_name", color="#0b3d91")
        doc.text(W - 40, 50, c.L(["Statement of Account", "Account Statement", "Current Account Statement"]), size=12,
                 bold=True, align="right")
        return 64

    y = head()
    y = party_block(doc, 40, y + 14, "", d["account_holder_name"], d["account_holder_address"],
                    "account_holder_name", "account_holder_address")
    yy = 92
    for lab, val, key in [(c.L(["Account number", "IBAN", "Account"]), d["account_number"], "account_number"),
                          ("Statement from", c.d(d["statement_period_start"]), "statement_period_start"),
                          ("Statement to", c.d(d["statement_period_end"]), "statement_period_end"),
                          ("Currency", d["currency"], "currency")]:
        doc.text(W - 250, yy, lab, size=8.5, bold=True)
        doc.text(W - 40, yy, val, size=8.5, align="right", key=key)
        yy += 13
    y = max(y, yy) + 12
    doc.rect(40, y, W - 80, 30, fill="#f2f5fa")
    sums = [("Opening balance", d["opening_balance"], "opening_balance"), ("Money in", d["total_credits"], "total_credits"),
            ("Money out", d["total_debits"], "total_debits"), ("Closing balance", d["closing_balance"], "closing_balance")]
    for i, (lab, v, key) in enumerate(sums):
        x = 48 + i * (W - 96) / 4
        doc.text(x, y + 11, lab, size=7, color="#555555")
        doc.text(x, y + 24, c.m(v), size=9, bold=True, key=key)
    y += 44
    rows = []
    for i, t in enumerate(d["transactions"]):
        rows.append({"_i": i, "date": c.d(t["date"]), "description": t["description"],
                     "debit": c.n(t["debit"]) if t["debit"] is not None else "",
                     "credit": c.n(t["credit"]) if t["credit"] is not None else "",
                     "balance": c.n(t["balance"]) if t["balance"] is not None else ""})
    cols = [("Date", 70, "left", "date"), ("Description", 215, "left", "description"), ("Paid out", 75, "right", "debit"),
            ("Paid in", 75, "right", "credit"), ("Balance", 80, "right", "balance")]
    doc.table(40, y, cols, rows, key="transactions", size=8, grid=s.get("layout") != "B",
              zebra="#f6f6f6" if s.get("layout") == "B" else None, on_new_page=lambda: head() + 20, bottom=70)
    footer_note(doc, "Fictional bank. Test document generated for DocExtract evaluation; not a real statement.")
    return doc.save(), doc.boxes


# ====================================================================== procurement
def _issuer_header(doc, c, issuer_name, issuer_key, issuer_addr, issuer_addr_key, title, kv, accent):
    """Letterhead variant that records the issuer name and address boxes."""
    lay = c.s.get("layout", "A")
    W = doc.W
    if lay == "C":
        doc.rect(0, 0, W, 72, fill=accent, stroke=False)
        doc.text(40, 44, title, size=20, bold=True, color="#ffffff")
        doc.text(W - 40, 28, issuer_name, size=11, bold=True, align="right", color="#ffffff", key=issuer_key)
        for i, ln in enumerate(lines_of(issuer_addr)):
            doc.text(W - 40, 41 + i * 9, ln, size=7, align="right", color="#ffffff", key=issuer_addr_key)
        y = 94
        for i, (lab, val, key) in enumerate(kv):
            x = 40 + (i % 3) * 175
            yy = y + (i // 3) * 26
            doc.text(x, yy, lab.upper(), size=6.5, color="#555555")
            doc.text(x, yy + 11, val, size=9.5, bold=True, key=key)
        return y + ((len(kv) + 2) // 3) * 26 + 8
    if lay == "B":
        doc.text(W / 2, 50, title.upper(), size=17, bold=True, align="center")
        doc.hline(40, W - 40, 60, width=1.2)
        doc.text(40, 80, issuer_name, size=12, bold=True, key=issuer_key)
        y = 94
        for ln in lines_of(issuer_addr):
            doc.text(40, y, ln, size=8.5, key=issuer_addr_key)
            y += 11
        yy = 80
        for lab, val, key in kv:
            doc.text(W - 230, yy, lab + ":", size=8.5)
            doc.text(W - 135, yy, val, size=8.5, bold=True, key=key)
            yy += 13
        return max(y, yy) + 12
    doc.text(40, 56, issuer_name, size=14, bold=True, key=issuer_key)
    y = 72
    for ln in lines_of(issuer_addr):
        doc.text(40, y, ln, size=8.5, key=issuer_addr_key)
        y += 11
    doc.text(W - 40, 56, title, size=18, bold=True, align="right", color=accent)
    yy = 78
    for lab, val, key in kv:
        doc.text(W - 200, yy, lab, size=8.5, bold=True)
        doc.text(W - 40, yy, val, size=8.5, align="right", key=key)
        yy += 13
    return max(y, yy) + 12


def purchase_order(d, s, path):
    c = Ctx(s)
    c.cur = d["currency"]
    doc = new_doc(path, s, "Purchase order")
    y = _issuer_header(doc, c, d["buyer_name"], "buyer_name", d["buyer_address"], "buyer_address",
                       c.L(["PURCHASE ORDER", "Purchase Order", "Purchase Order"]),
                       [(c.L(["PO number", "P.O. No.", "Order no."]), d["po_number"], "po_number"),
                        (c.L(["Order date", "Date", "Date of order"]), c.d(d["order_date"]), "order_date"),
                        (c.L(["Delivery by", "Required date", "Deliver by"]), c.d(d["delivery_date"]), "delivery_date")],
                       "#6a1b9a")
    y0 = y + 6
    y1 = party_block(doc, 40, y0, c.L(["SUPPLIER", "Vendor", "To (supplier)"]), d["supplier_name"], d["supplier_address"],
                     "supplier_name", "supplier_address", [(c.L(["VAT no.", "Tax ID:", "Supplier VAT:"]), d["supplier_tax_id"], "supplier_tax_id")])
    y2 = party_block(doc, 310, y0, c.L(["SHIP TO", "Deliver to", "Delivery address"]), None, d["ship_to_address"], None, "ship_to_address")
    y = max(y1, y2) + 12
    rows = [{"_i": i, "line_no": str(li["line_no"]), "item_code": li["item_code"], "description": li["description"],
             "quantity": c.q(li["quantity"]), "unit": li["unit"], "unit_price": c.n(li["unit_price"]), "amount": c.n(li["amount"])}
            for i, li in enumerate(d["line_items"])]
    cols = [("#", 22, "center", "line_no"), ("Item", 62, "left", "item_code"), ("Description", 200, "left", "description"),
            ("Qty", 40, "right", "quantity"), ("Unit", 38, "left", "unit"), ("Unit price", 70, "right", "unit_price"),
            ("Amount", 83, "right", "amount")]
    y = doc.table(40, y, cols, rows, key="line_items")
    y = totals(doc, c, y + 16, [("Subtotal", d["subtotal"], "subtotal", False), ("Tax", d["tax_amount"], "tax_amount", False),
                                ("Total", d["total"], "total", True)])
    if d.get("payment_terms"):
        doc.text(40, y + 10, "Payment terms: ", size=8.5, bold=True)
        doc.text(110, y + 10, d["payment_terms"], size=8.5, key="payment_terms")
    doc.text(40, y + 26, f"Currency: ", size=8.5, bold=True)
    doc.text(110, y + 26, d["currency"], size=8.5, key="currency")
    footer_note(doc, "Fictional companies. Test document generated for DocExtract evaluation.")
    return doc.save(), doc.boxes


def invoice(d, s, path, title=None):
    c = Ctx(s)
    c.cur = d["currency"]
    doc = new_doc(path, s, "Invoice")
    title = title or c.L(["INVOICE", "Tax Invoice", "Invoice"])
    y = _issuer_header(doc, c, d["supplier_name"], "supplier_name", d["supplier_address"], "supplier_address", title,
                       [(c.L(["Invoice no.", "Invoice #", "Invoice number"]), d["invoice_number"], "invoice_number"),
                        (c.L(["Invoice date", "Date", "Issue date"]), c.d(d["invoice_date"]), "invoice_date"),
                        (c.L(["Due date", "Payment due", "Due"]), c.d(d["due_date"]), "due_date"),
                        (c.L(["Your PO", "PO reference", "Order ref"]), d["po_reference"] or "", "po_reference")],
                       "#c62828")
    if d.get("supplier_tax_id"):
        doc.text(40, y, c.L(["VAT registration no. ", "Tax ID: ", "VAT: "]), size=8.5)
        doc.text(40 + doc.width(c.L(["VAT registration no. ", "Tax ID: ", "VAT: "]), doc.reg, 8.5), y, d["supplier_tax_id"],
                 size=8.5, key="supplier_tax_id")
        y += 14
    y = party_block(doc, 40, y + 4, c.L(["BILL TO", "Invoice to", "Customer"]), d["buyer_name"], d["buyer_address"],
                    "buyer_name", "buyer_address") + 12
    rows = [{"_i": i, "description": li["description"], "quantity": c.q(li["quantity"]), "unit_price": c.n(li["unit_price"]),
             "amount": c.n(li["amount"])} for i, li in enumerate(d["line_items"])]
    cols = [("Description", 285, "left", "description"), ("Qty", 50, "right", "quantity"),
            ("Unit price", 85, "right", "unit_price"), ("Amount", 95, "right", "amount")]
    y = doc.table(40, y, cols, rows, key="line_items", grid=s.get("layout") != "C", zebra="#f7f7f7" if s.get("layout") == "C" else None)
    y = totals(doc, c, y + 16, [("Subtotal", d["subtotal"], "subtotal", False), ("Tax", d["tax_amount"], "tax_amount", False),
                                (c.L(["Total due", "TOTAL", "Amount due"]), d["total"], "total", True)])
    y += 8
    if d.get("payment_terms"):
        doc.text(40, y, "Terms: ", size=8.5, bold=True)
        doc.text(80, y, d["payment_terms"], size=8.5, key="payment_terms")
        y += 13
    if d.get("bank_iban"):
        doc.text(40, y, "Pay to IBAN: ", size=8.5, bold=True)
        doc.text(105, y, d["bank_iban"], size=8.5, key="bank_iban")
        y += 13
    doc.text(40, y, "Currency: ", size=8.5, bold=True)
    doc.text(95, y, d["currency"], size=8.5, key="currency")
    footer_note(doc, "Fictional companies. Test document generated for DocExtract evaluation.")
    return doc.save(), doc.boxes


def delivery_note(d, s, path):
    c = Ctx(s)
    doc = new_doc(path, s, "Delivery note")
    y = _issuer_header(doc, c, d["supplier_name"], "supplier_name", s["_supplier_addr"], None,
                       c.L(["DELIVERY NOTE", "Dispatch Note", "Delivery Note"]),
                       [(c.L(["Delivery note no.", "DN number", "Note no."]), d["delivery_note_number"], "delivery_note_number"),
                        (c.L(["Delivery date", "Dispatched", "Date"]), c.d(d["delivery_date"]), "delivery_date"),
                        (c.L(["Your order", "PO ref", "Customer PO"]), d["po_reference"] or "", "po_reference")],
                       "#ef6c00")
    y = party_block(doc, 40, y + 6, "DELIVER TO", d["recipient_name"], d["delivery_address"], "recipient_name", "delivery_address")
    if d.get("carrier"):
        doc.text(330, y - 24, "Carrier: ", size=8.5, bold=True)
        doc.text(372, y - 24, d["carrier"], size=8.5, key="carrier")
    y += 14
    rows = [{"_i": i, "item_code": li["item_code"], "description": li["description"], "quantity_ordered": c.q(li["quantity_ordered"]),
             "quantity_delivered": c.q(li["quantity_delivered"]), "unit": li["unit"]} for i, li in enumerate(d["line_items"])]
    cols = [("Item", 70, "left", "item_code"), ("Description", 240, "left", "description"), ("Ordered", 65, "right", "quantity_ordered"),
            ("Delivered", 70, "right", "quantity_delivered"), ("Unit", 70, "left", "unit")]
    y = doc.table(40, y, cols, rows, key="line_items") + 18
    doc.text(40, y, "Total packages: ", size=9, bold=True)
    doc.text(125, y, str(d["total_packages"]) if d["total_packages"] is not None else "", size=9, key="total_packages")
    y += 40
    doc.text(40, y, "Received in good condition by:", size=8.5)
    doc.hline(190, 400, y + 2)
    if d.get("received_by"):
        hand = "Hand" if s.get("handwriting") else None
        doc.text(196, y - 2, d["received_by"], size=13 if hand else 9, font=hand, key="received_by")
    footer_note(doc, "Fictional companies. Test document generated for DocExtract evaluation.")
    return doc.save(), doc.boxes


def goods_received_note(d, s, path):
    c = Ctx({**s, "layout": "B"})
    doc = new_doc(path, s, "Goods received note")
    W = doc.W
    doc.text(40, 50, s["_buyer_name"], size=12, bold=True)
    doc.text(W - 40, 50, "GOODS RECEIVED NOTE", size=15, bold=True, align="right")
    doc.hline(40, W - 40, 60)
    y = 82
    kvs = [("GRN no.", d["grn_number"], "grn_number"), ("Received", c.d(d["received_date"]), "received_date"),
           ("PO ref", d["po_reference"] or "", "po_reference"), ("Supplier DN", d["delivery_note_reference"] or "", "delivery_note_reference"),
           ("Supplier", d["supplier_name"], "supplier_name"), ("Warehouse", d["warehouse"], "warehouse")]
    for i, (lab, val, key) in enumerate(kvs):
        x = 40 + (i % 2) * 260
        yy = y + (i // 2) * 16
        doc.text(x, yy, lab + ":", size=8.5, bold=True)
        doc.text(x + 70, yy, val, size=8.5, key=key)
    y += 60
    rows = [{"_i": i, "item_code": li["item_code"], "description": li["description"], "quantity_received": c.q(li["quantity_received"]),
             "quantity_rejected": c.q(li["quantity_rejected"])} for i, li in enumerate(d["line_items"])]
    cols = [("Item", 75, "left", "item_code"), ("Description", 270, "left", "description"),
            ("Received", 85, "right", "quantity_received"), ("Rejected", 85, "right", "quantity_rejected")]
    y = doc.table(40, y, cols, rows, key="line_items") + 40
    doc.text(40, y, "Inspected by:", size=8.5, bold=True)
    hand = "Hand" if s.get("handwriting") else None
    doc.text(110, y, d["inspected_by"] or "", size=13 if hand else 9, font=hand, key="inspected_by")
    footer_note(doc, "Fictional companies. Internal test document generated for DocExtract evaluation.")
    return doc.save(), doc.boxes


# ====================================================================== medical
def claim_form(d, s, path):
    c = Ctx(s)
    c.cur = d["currency"]
    doc = new_doc(path, s, "Health insurance claim form", watermark=None)
    W = doc.W
    hand = "Hand" if s.get("handwriting") else None
    vs = 12 if hand else 9
    doc.text(40, 46, s["_insurer"], size=12, bold=True)
    doc.text(W - 40, 46, "HEALTH INSURANCE CLAIM FORM", size=13, bold=True, align="right")
    doc.text(W - 40, 58, "Fictional insurer - specimen form for testing", size=6.5, align="right", color="#aa0000")
    x0, w = 40, W - 80
    y = 70
    doc.rect(x0, y, w, 14, fill="#dde7f0")
    doc.text(x0 + 4, y + 10, "SECTION A - PATIENT AND INSURED", size=7.5, bold=True)
    y += 14
    h = 34 if hand else 30
    grid = [[(0.5, "1. Patient name (first, last)", d["patient_name"], "patient_name"),
             (0.25, "2. Patient date of birth", c.d(d["patient_date_of_birth"]), "patient_date_of_birth"),
             (0.25, "3. Member ID", d["member_id"], "member_id")],
            [(0.75, "4. Patient address", d["patient_address"], "patient_address"),
             (0.25, "5. Group number", d["group_number"], "group_number")],
            [(0.5, "6. Insured (policy holder) name", d["insured_name"], "insured_name"),
             (0.5, "7. Patient relationship to insured", d["relationship_to_insured"], "relationship_to_insured")]]
    for row in grid:
        xx = x0
        for frac, lab, val, key in row:
            doc.boxed_field(xx, y, w * frac, h, lab, val, key=key, size=vs, font=hand)
            xx += w * frac
        y += h
    doc.rect(x0, y, w, 14, fill="#dde7f0")
    doc.text(x0 + 4, y + 10, "SECTION B - PROVIDER AND TREATMENT", size=7.5, bold=True)
    y += 14
    grid = [[(0.5, "8. Hospital / provider name", d["provider_name"], "provider_name"),
             (0.5, "9. Provider ID", d["provider_id"], "provider_id")],
            [(0.25, "10. Admission date", c.d(d["admission_date"]), "admission_date"),
             (0.25, "11. Discharge date", c.d(d["discharge_date"]), "discharge_date"),
             (0.5, "12. Diagnosis codes (ICD-10), main first", None, None)]]
    for ri, row in enumerate(grid):
        xx = x0
        for frac, lab, val, key in row:
            doc.boxed_field(xx, y, w * frac, h, lab, val, key=key, size=vs, font=hand)
            if key is None and ri == 1:
                cx = xx + 4
                for i, code in enumerate(d["diagnosis_codes"]):
                    cw = doc.text(cx, y + 6.5 + 4 + vs, code, size=vs, font=hand, key=f"diagnosis_codes/{i}")
                    cx += cw + 14
            xx += w * frac
        y += h
    y += 8
    doc.text(x0, y, "13. Services", size=7.5, bold=True)
    y += 4
    rows = [{"_i": i, "service_date": c.d(sv["service_date"]), "service_code": sv["service_code"],
             "description": sv["description"], "charge": c.n(sv["charge"])} for i, sv in enumerate(d["services"])]
    cols = [("Date", 80, "left", "service_date"), ("Code", 70, "left", "service_code"), ("Description", 255, "left", "description"),
            ("Charge", 110, "right", "charge")]
    if hand:
        _hand_table(doc, x0, y, cols, rows, "services", vs)
        y += (len(rows) + 1) * 20
    else:
        y = doc.table(x0, y, cols, rows, key="services")
    y += 10
    doc.boxed_field(W - 40 - 180, y, 180, h, f"14. Total charges ({d['currency']})", c.n(d["total_charges"]), key="total_charges",
                    size=vs, font=hand)
    doc.boxed_field(x0, y, 200, h, "15. Date signed", c.d(d["signature_date"]), key="signature_date", size=vs, font=hand)
    y += h + 14
    doc.text(x0, y, "I certify that the information above is true to the best of my knowledge. (Specimen form - fictional data.)",
             size=6.5, color="#444444")
    return doc.save(), doc.boxes


def _hand_table(doc, x, y, cols, rows, key, size):
    total = sum(c[1] for c in cols)
    doc.rect(x, y, total, 16, fill="#eeeeee")
    cx = x
    for h, w, al, _ in cols:
        doc.text(cx + 3, y + 11, h, size=7.5, bold=True)
        cx += w
    y += 16
    for r in rows:
        doc.rect(x, y, total, 20, width=0.3)
        cx = x
        for h, w, al, f in cols:
            tx = cx + 4 if al != "right" else cx + w - 4
            doc.text(tx, y + 14, r[f], size=size, font="Hand", align=al, key=f"{key}/{r['_i']}/{f}")
            cx += w
        y += 20
    return y


def medical_invoice(d, s, path):
    c = Ctx(s)
    c.cur = d["currency"]
    doc = new_doc(path, s, "Itemised hospital bill")
    y = _issuer_header(doc, c, d["provider_name"], "provider_name", d["provider_address"], "provider_address",
                       c.L(["Itemised Bill", "Statement of Charges", "Patient Invoice"]),
                       [(c.L(["Account no.", "Bill number", "Invoice no."]), d["invoice_number"], "invoice_number"),
                        ("Bill date", c.d(d["invoice_date"]), "invoice_date"),
                        ("Provider ID", d["provider_id"], "provider_id")], "#00695c")
    kv = [("Patient", d["patient_name"], "patient_name"), ("Date of birth", c.d(d["patient_date_of_birth"]), "patient_date_of_birth"),
          ("Insurance member ID", d["member_id"] or "", "member_id"), ("Admitted", c.d(d["admission_date"]), "admission_date"),
          ("Discharged", c.d(d["discharge_date"]), "discharge_date")]
    for i, (lab, val, key) in enumerate(kv):
        x = 40 + (i % 2) * 260
        yy = y + 6 + (i // 2) * 15
        doc.text(x, yy, lab + ":", size=8.5, bold=True)
        doc.text(x + 105, yy, val, size=8.5, key=key)
    y += 6 + 3 * 15 + 10
    rows = [{"_i": i, "service_date": c.d(li["service_date"]), "service_code": li["service_code"], "description": li["description"],
             "quantity": c.q(li["quantity"]), "amount": c.n(li["amount"])} for i, li in enumerate(d["line_items"])]
    cols = [("Date", 72, "left", "service_date"), ("Code", 62, "left", "service_code"), ("Description", 245, "left", "description"),
            ("Qty", 40, "right", "quantity"), ("Amount", 96, "right", "amount")]
    y = doc.table(40, y, cols, rows, key="line_items")
    totals(doc, c, y + 16, [("Total charges", d["total_charges"], "total_charges", False),
                            ("Patient amount due", d["amount_due"], "amount_due", True)])
    doc.text(40, y + 16, "Currency: ", size=8.5, bold=True)
    doc.text(90, y + 16, d["currency"], size=8.5, key="currency")
    footer_note(doc, "Fictional hospital and patient. Test document generated for DocExtract evaluation.")
    return doc.save(), doc.boxes


def discharge_summary(d, s, path):
    c = Ctx(s)
    doc = new_doc(path, {**s, "family": s.get("family", "serif")}, "Discharge summary")
    W = doc.W
    doc.text(40, 52, d["hospital_name"], size=14, bold=True, key="hospital_name")
    doc.text(W - 40, 52, "DISCHARGE SUMMARY", size=13, bold=True, align="right")
    doc.hline(40, W - 40, 62)
    y = 82
    kv = [("Patient", d["patient_name"], "patient_name"), ("DOB", c.d(d["patient_date_of_birth"]), "patient_date_of_birth"),
          ("MRN", d["medical_record_number"], "medical_record_number"), ("Consultant", d["attending_physician"], "attending_physician"),
          ("Admitted", c.d(d["admission_date"]), "admission_date"), ("Discharged", c.d(d["discharge_date"]), "discharge_date")]
    for i, (lab, val, key) in enumerate(kv):
        x = 40 + (i % 2) * 260
        yy = y + (i // 2) * 15
        doc.text(x, yy, lab + ":", size=9, bold=True)
        doc.text(x + 70, yy, val, size=9, key=key)
    y += 60
    def sec(t, yy):
        doc.text(40, yy, t, size=10, bold=True)
        return yy + 15
    y = sec("Diagnoses", y)
    y = doc.paragraph(40, y, W - 80, [("Primary:", None), (d["primary_diagnosis"], "primary_diagnosis"), ("(", None),
                                       (d["primary_diagnosis_code"], "primary_diagnosis_code"), (")", None)])
    if d["secondary_diagnosis_codes"]:
        segs = [("Secondary:", None)]
        for i, code in enumerate(d["secondary_diagnosis_codes"]):
            segs.append((code + ("," if i < len(d["secondary_diagnosis_codes"]) - 1 else ""), f"secondary_diagnosis_codes/{i}"))
        y = doc.paragraph(40, y, W - 80, segs)
    y += 6
    y = sec("Procedures", y)
    for i, p in enumerate(d["procedures"]):
        y = doc.paragraph(52, y, W - 100, [("-", None), (p, f"procedures/{i}")])
    if not d["procedures"]:
        y = doc.paragraph(52, y, W - 100, [("None.", None)])
    y += 6
    y = sec("Clinical course", y)
    y = doc.paragraph(40, y, W - 80, [(s["_course"], None)])
    y += 6
    y = sec("Medications on discharge", y)
    rows = [{"_i": i, "name": m["name"], "strength": m["strength"], "instructions": m["instructions"]}
            for i, m in enumerate(d["discharge_medications"])]
    y = doc.table(40, y, [("Medicine", 110, "left", "name"), ("Strength / form", 120, "left", "strength"),
                          ("Directions", 285, "left", "instructions")], rows, key="discharge_medications", size=8) + 14
    y = sec("Follow-up", y)
    y = doc.paragraph(40, y, W - 80, [(d["follow_up"], "follow_up")])
    footer_note(doc, "Fictional patient and clinicians. Synthetic clinical text for DocExtract evaluation; not medical advice.")
    return doc.save(), doc.boxes


def lab_report(d, s, path):
    c = Ctx(s)
    doc = new_doc(path, s, "Laboratory report")
    W = doc.W
    doc.text(40, 50, d["lab_name"], size=13, bold=True, key="lab_name", color="#4a148c")
    doc.text(W - 40, 50, "LABORATORY REPORT", size=12, bold=True, align="right")
    doc.rect(40, 62, W - 80, 62, fill="#f6f2fa")
    kv = [("Patient", d["patient_name"], "patient_name"), ("DOB", c.d(d["patient_date_of_birth"]), "patient_date_of_birth"),
          ("MRN", d["medical_record_number"], "medical_record_number"), ("Requested by", d["ordering_physician"], "ordering_physician"),
          ("Collected", c.d(d["collection_date"]), "collection_date"), ("Reported", c.d(d["report_date"]), "report_date")]
    for i, (lab, val, key) in enumerate(kv):
        x = 48 + (i % 2) * 260
        yy = 78 + (i // 2) * 16
        doc.text(x, yy, lab + ":", size=8.5, bold=True)
        doc.text(x + 78, yy, val, size=8.5, key=key)
    rows = [{"_i": i, "test_name": r["test_name"], "value": c.n(r["value"], 1 if r["value"] < 100 else 0), "unit": r["unit"],
             "reference_range": r["reference_range"], "flag": r["flag"] or ""} for i, r in enumerate(d["results"])]
    doc.table(40, 140, [("Test", 175, "left", "test_name"), ("Result", 70, "right", "value"), ("Unit", 80, "left", "unit"),
                        ("Reference range", 130, "left", "reference_range"), ("Flag", 60, "center", "flag")],
              rows, key="results", grid=False, zebra="#f4f4f4")
    footer_note(doc, "Fictional laboratory and patient. Synthetic results for DocExtract evaluation; not medical advice.")
    return doc.save(), doc.boxes


def prescription(d, s, path):
    c = Ctx(s)
    doc = Doc(path, size=(420, 595), family=s.get("family", "sans"), page_numbers=None, title="Prescription")
    W = doc.W
    hand = "Hand2" if s.get("handwriting") else None
    vs = 15 if hand else 9
    doc.text(30, 40, d["clinic_name"], size=12, bold=True, key="clinic_name")
    doc.text(30, 56, "Prescriber: ", size=8.5)
    doc.text(80, 56, d["prescriber_name"], size=8.5, key="prescriber_name")
    doc.text(30, 69, "Prescriber ID: ", size=8.5)
    doc.text(92, 69, d["prescriber_id"], size=8.5, key="prescriber_id")
    doc.hline(30, W - 30, 80)
    y = 104
    for lab, val, key in [("Patient", d["patient_name"], "patient_name"), ("DOB", c.d(d["patient_date_of_birth"]), "patient_date_of_birth"),
                          ("Date", c.d(d["prescription_date"]), "prescription_date")]:
        doc.text(30, y, lab + ":", size=8.5, bold=True)
        doc.text(80, y, val, size=vs, font=hand, key=key)
        y += 22 if hand else 15
    doc.text(30, y + 14, "Rx", size=22, bold=True)
    y += 40
    for i, m in enumerate(d["medications"]):
        doc.text(40, y, m["name"], size=vs, font=hand, key=f"medications/{i}/name")
        doc.text(40 + doc.width(m["name"], hand or doc.reg, vs) + 8, y, m["strength"], size=vs, font=hand, key=f"medications/{i}/strength")
        y += vs * 1.4
        doc.text(52, y, "Sig:", size=8)
        for j, ln in enumerate(doc.wrap(m["instructions"], W - 110, vs, hand)):
            doc.text(76, y + j * vs * 1.3, ln, size=vs, font=hand, key=f"medications/{i}/instructions")
        y += vs * 1.3 * len(doc.wrap(m["instructions"], W - 110, vs, hand))
        doc.text(52, y, "Qty:", size=8)
        doc.text(76, y, str(m["quantity"]), size=vs, font=hand, key=f"medications/{i}/quantity")
        y += vs * 2
    doc.text(30, y + 6, "Refills:", size=8.5, bold=True)
    doc.text(70, y + 6, str(d["refills"]) if d["refills"] is not None else "", size=vs, font=hand, key="refills")
    doc.hline(W - 180, W - 30, doc.H - 70)
    doc.text(W - 180, doc.H - 58, "Signature (specimen)", size=7)
    doc.text(30, doc.H - 24, "Fictional clinic and patient. Specimen prescription for DocExtract evaluation; not valid.", size=6,
             color="#aa0000")
    return doc.save(), doc.boxes


# ====================================================================== freight
def commercial_invoice(d, s, path, title=None):
    c = Ctx(s)
    c.cur = d["currency"]
    doc = new_doc(path, s, "Commercial invoice")
    title = title or "COMMERCIAL INVOICE"
    W = doc.W
    doc.text(W / 2, 44, title, size=16, bold=True, align="center")
    x0, w, h = 36, W - 72, 52
    exp_lines = [d["exporter_name"]] + lines_of(d["exporter_address"])
    doc.rect(x0, 56, w / 2, 78)
    doc.text(x0 + 3, 64, "Exporter / Seller", size=6.5, color="#333333")
    yy = 76
    for i, ln in enumerate(exp_lines):
        doc.text(x0 + 5, yy, ln, size=8.5, bold=i == 0, key="exporter_name" if i == 0 else "exporter_address")
        yy += 10.5
    if d.get("exporter_tax_id"):
        doc.text(x0 + 5, yy, "Tax ID: ", size=7.5)
        doc.text(x0 + 38, yy, d["exporter_tax_id"], size=7.5, key="exporter_tax_id")
    right = [("Invoice no.", d["invoice_number"], "invoice_number"), ("Date", c.d(d["invoice_date"]), "invoice_date"),
             ("Incoterms", d["incoterm"], "incoterm"), ("Currency", d["currency"], "currency")]
    for i, (lab, val, key) in enumerate(right):
        doc.boxed_field(x0 + w / 2 + (i % 2) * w / 4, 56 + (i // 2) * 39, w / 4, 39, lab, val, key=key)
    doc.rect(x0, 134, w / 2, 70)
    doc.text(x0 + 3, 142, "Consignee / Buyer", size=6.5, color="#333333")
    yy = 154
    for i, ln in enumerate([d["consignee_name"]] + lines_of(d["consignee_address"])):
        doc.text(x0 + 5, yy, ln, size=8.5, bold=i == 0, key="consignee_name" if i == 0 else "consignee_address")
        yy += 10.5
    for i, (lab, val, key) in enumerate([("Port of loading", d["port_of_loading"], "port_of_loading"),
                                         ("Port of discharge", d["port_of_discharge"], "port_of_discharge"),
                                         ("Country of origin", d["country_of_origin"], "country_of_origin")]):
        doc.boxed_field(x0 + w / 2, 134 + i * 23.33, w / 2, 23.33, lab, val, key=key, size=8)
    y = 216
    rows = [{"_i": i, "description": li["description"], "hs_code": li["hs_code"], "quantity": c.q(li["quantity"]), "unit": li["unit"],
             "unit_price": c.n(li["unit_price"]), "amount": c.n(li["amount"])} for i, li in enumerate(d["line_items"])]
    cols = [("Description of goods", 190, "left", "description"), ("HS code", 58, "left", "hs_code"), ("Qty", 50, "right", "quantity"),
            ("Unit", 38, "left", "unit"), ("Unit price", 85, "right", "unit_price"), ("Amount", 102, "right", "amount")]
    y = doc.table(x0, y, cols, rows, key="line_items", size=8) + 14
    doc.text(W - 40, y, c.m(d["total_amount"]), size=10, bold=True, align="right", key="total_amount")
    doc.text(W - 200, y, "TOTAL", size=10, bold=True)
    y += 22
    for lab, val, key in [("Total packages", str(d["total_packages"]) if d["total_packages"] is not None else "", "total_packages"),
                          ("Net weight (kg)", c.n(d["net_weight_kg"]), "net_weight_kg"),
                          ("Gross weight (kg)", c.n(d["gross_weight_kg"]), "gross_weight_kg")]:
        doc.text(x0, y, lab + ":", size=8.5, bold=True)
        doc.text(x0 + 95, y, val, size=8.5, key=key)
        y += 13
    y += 16
    doc.text(x0, y, "We declare that this invoice shows the actual price of the goods described and that all particulars are true.",
             size=7)
    footer_note(doc, "Fictional companies. Test document generated for DocExtract evaluation.")
    return doc.save(), doc.boxes


def packing_list(d, s, path):
    c = Ctx(s)
    doc = new_doc(path, s, "Packing list")
    W = doc.W
    y = _issuer_header(doc, c, d["exporter_name"], "exporter_name", s["_exporter_addr"], None, "PACKING LIST",
                       [("Packing list no.", d["packing_list_number"], "packing_list_number"), ("Date", c.d(d["date"]), "date"),
                        ("Invoice ref.", d["invoice_reference"] or "", "invoice_reference")], "#37474f")
    doc.text(40, y + 4, "Consignee:", size=8.5, bold=True)
    doc.text(100, y + 4, d["consignee_name"], size=8.5, key="consignee_name")
    y += 22
    rows = [{"_i": i, "description": li["description"], "hs_code": li["hs_code"], "quantity": c.q(li["quantity"]),
             "packages": str(li["packages"]), "net_weight_kg": c.n(li["net_weight_kg"]), "gross_weight_kg": c.n(li["gross_weight_kg"])}
            for i, li in enumerate(d["line_items"])]
    cols = [("Description", 190, "left", "description"), ("HS code", 60, "left", "hs_code"), ("Qty", 50, "right", "quantity"),
            ("Pkgs", 40, "right", "packages"), ("Net kg", 85, "right", "net_weight_kg"), ("Gross kg", 90, "right", "gross_weight_kg")]
    y = doc.table(40, y, cols, rows, key="line_items", size=8) + 16
    for lab, val, key in [("Total packages", str(d["total_packages"]) if d["total_packages"] is not None else "", "total_packages"),
                          ("Total net weight (kg)", c.n(d["total_net_weight_kg"]), "total_net_weight_kg"),
                          ("Total gross weight (kg)", c.n(d["total_gross_weight_kg"]), "total_gross_weight_kg"),
                          ("Total volume (CBM)", c.n(d["total_volume_cbm"], 3), "total_volume_cbm")]:
        doc.text(W - 260, y, lab + ":", size=8.5, bold=True)
        doc.text(W - 40, y, val, size=8.5, align="right", key=key)
        y += 13
    if d["container_numbers"]:
        doc.text(40, y + 8, "Container(s):", size=8.5, bold=True)
        cx = 110
        for i, cn in enumerate(d["container_numbers"]):
            cx += doc.text(cx, y + 8, cn, size=8.5, key=f"container_numbers/{i}") + 12
    footer_note(doc, "Fictional companies. Test document generated for DocExtract evaluation.")
    return doc.save(), doc.boxes


def bill_of_lading(d, s, path):
    c = Ctx(s)
    doc = new_doc(path, s, "Bill of lading")
    W = doc.W
    x0, w = 30, W - 60
    doc.text(W - 34, 40, d["carrier_name"], size=12, bold=True, align="right", key="carrier_name")
    doc.text(W - 34, 54, "BILL OF LADING FOR OCEAN TRANSPORT", size=9, bold=True, align="right")
    doc.text(W - 34, 66, "SPECIMEN - fictional carrier - not negotiable", size=6.5, align="right", color="#aa0000")
    y = 76
    half = w / 2

    def party(x, yy, ww, hh, label, name, addr, nk, ak):
        doc.rect(x, yy, ww, hh)
        doc.text(x + 3, yy + 8, label, size=6.5, color="#333333")
        ty = yy + 20
        if name:
            doc.text(x + 5, ty, name, size=8.5, bold=True, key=nk)
            ty += 10.5
        for ln in lines_of(addr):
            doc.text(x + 5, ty, ln, size=8, key=ak)
            ty += 10

    party(x0, y, half, 66, "Shipper", d["shipper_name"], d["shipper_address"], "shipper_name", "shipper_address")
    doc.boxed_field(x0 + half, y, half, 33, "B/L No.", d["bl_number"], key="bl_number", size=11)
    doc.boxed_field(x0 + half, y + 33, half / 2, 33, "Number of original B/Ls", str(d["number_of_originals"]), key="number_of_originals")
    doc.boxed_field(x0 + half * 1.5, y + 33, half / 2, 33, "Freight", d["freight_terms"], key="freight_terms")
    y += 66
    party(x0, y, half, 66, "Consignee", d["consignee_name"], d["consignee_address"], "consignee_name", "consignee_address")
    doc.boxed_field(x0 + half, y, half, 66, "Notify party", d["notify_party"] or "", key="notify_party")
    y += 66
    cells = [("Vessel", d["vessel_name"], "vessel_name"), ("Voyage No.", d["voyage_number"], "voyage_number"),
             ("Port of loading", d["port_of_loading"], "port_of_loading"), ("Port of discharge", d["port_of_discharge"], "port_of_discharge")]
    for i, (lab, val, key) in enumerate(cells):
        doc.boxed_field(x0 + i * w / 4, y, w / 4, 32, lab, val, key=key, size=8)
    y += 32
    doc.rect(x0, y, w, 16, fill="#e8e8e8")
    hdr = [("Container / seal", 0), ("No. of packages", 0.3), ("Description of goods", 0.45), ("Gross kg", 0.78), ("CBM", 0.9)]
    for lab, fx in hdr:
        doc.text(x0 + 3 + w * fx, y + 11, lab, size=7, bold=True)
    y += 16
    doc.rect(x0, y, w, 150)
    yy = y + 14
    for i, (cn, sn) in enumerate(zip(d["container_numbers"], d["seal_numbers"])):
        doc.text(x0 + 4, yy, cn, size=8, key=f"container_numbers/{i}")
        doc.text(x0 + 4, yy + 10, f"Seal: ", size=7)
        doc.text(x0 + 26, yy + 10, sn, size=7.5, key=f"seal_numbers/{i}")
        yy += 24
    doc.text(x0 + 4 + w * 0.3, y + 14, str(d["total_packages"]) if d["total_packages"] is not None else "", size=8.5, key="total_packages")
    doc.text(x0 + 4 + w * 0.3, y + 24, "PACKAGES", size=7)
    dy = y + 14
    for ln in doc.wrap(d["description_of_goods"] or "", w * 0.31, 8):
        doc.text(x0 + 4 + w * 0.45, dy, ln, size=8, key="description_of_goods")
        dy += 10
    doc.text(x0 + 4 + w * 0.78, y + 14, c.n(d["gross_weight_kg"]), size=8.5, key="gross_weight_kg")
    doc.text(x0 + 4 + w * 0.9, y + 14, c.n(d["measurement_cbm"], 3), size=8.5, key="measurement_cbm")
    y += 150
    doc.boxed_field(x0, y, w / 3, 32, "Shipped on board date", c.d(d["shipped_on_board_date"]), key="shipped_on_board_date")
    doc.boxed_field(x0 + w / 3, y, w / 3, 32, "Place and date of issue", c.d(d["date_of_issue"]), key="date_of_issue")
    doc.boxed_field(x0 + 2 * w / 3, y, w / 3, 32, "Signed for the carrier", "As agent (specimen)")
    y += 44
    doc.paragraph(x0, y, w, [("RECEIVED by the carrier the goods as specified above in apparent good order and condition unless "
                              "otherwise stated, to be transported to the port of discharge. This is a fictional specimen produced "
                              "for document-extraction testing and has no legal effect.", None)], size=6.5)
    return doc.save(), doc.boxes


def air_waybill(d, s, path):
    c = Ctx(s)
    doc = new_doc(path, s, "Air waybill")
    W = doc.W
    x0, w = 30, W - 60
    doc.text(x0, 40, d["awb_number"], size=14, bold=True, key="awb_number")
    doc.text(W - 34, 40, "AIR WAYBILL", size=13, bold=True, align="right")
    doc.text(W - 34, 52, "Not negotiable - specimen, fictional carrier", size=6.5, align="right", color="#aa0000")
    y = 62
    half = w / 2

    def party(x, yy, ww, hh, label, name, addr, nk, ak):
        doc.rect(x, yy, ww, hh)
        doc.text(x + 3, yy + 8, label, size=6.5, color="#333333")
        ty = yy + 20
        doc.text(x + 5, ty, name, size=8.5, bold=True, key=nk)
        ty += 10.5
        for ln in lines_of(addr):
            doc.text(x + 5, ty, ln, size=8, key=ak)
            ty += 10
    party(x0, y, half, 66, "Shipper's name and address", d["shipper_name"], d["shipper_address"], "shipper_name", "shipper_address")
    doc.boxed_field(x0 + half, y, half, 66, "Issued by", d["issuing_carrier"], key="issuing_carrier", size=10)
    y += 66
    party(x0, y, half, 66, "Consignee's name and address", d["consignee_name"], d["consignee_address"], "consignee_name",
          "consignee_address")
    doc.boxed_field(x0 + half, y, half, 66, "Accounting information", "FREIGHT PREPAID")
    y += 66
    cells = [("Airport of departure", d["airport_of_departure"], "airport_of_departure"),
             ("Airport of destination", d["airport_of_destination"], "airport_of_destination"),
             ("Flight", d["flight_number"], "flight_number"), ("Flight date", c.d(d["flight_date"]), "flight_date")]
    for i, (lab, val, key) in enumerate(cells):
        doc.boxed_field(x0 + i * w / 4, y, w / 4, 32, lab, val, key=key, size=8)
    y += 32
    cells = [("No. of pieces", str(d["total_pieces"]) if d["total_pieces"] is not None else "", "total_pieces", 0.15),
             ("Gross weight kg", c.n(d["gross_weight_kg"], 1), "gross_weight_kg", 0.17),
             ("Chargeable weight kg", c.n(d["chargeable_weight_kg"], 1), "chargeable_weight_kg", 0.18),
             ("Nature and quantity of goods", d["nature_of_goods"], "nature_of_goods", 0.5)]
    xx = x0
    for lab, val, key, fr in cells:
        doc.rect(xx, y, w * fr, 110)
        doc.text(xx + 3, y + 8, lab, size=6.5, color="#333333")
        ty = y + 24
        for ln in (doc.wrap(val, w * fr - 10, 8.5) if val else []):
            doc.text(xx + 5, ty, ln, size=8.5, key=key)
            ty += 11
        xx += w * fr
    y += 110
    doc.boxed_field(x0, y, w / 2, 32, "Executed on (date)", c.d(d["date_of_issue"]), key="date_of_issue")
    doc.boxed_field(x0 + w / 2, y, w / 2, 32, "Signature of issuing carrier or its agent", "specimen")
    return doc.save(), doc.boxes


def certificate_of_origin(d, s, path):
    c = Ctx(s)
    doc = new_doc(path, {**s, "family": "serif"}, "Certificate of origin")
    W = doc.W
    x0, w = 36, W - 72
    doc.text(W / 2, 44, "CERTIFICATE OF ORIGIN", size=16, bold=True, align="center")
    doc.text(W / 2, 58, d["issuing_body"] or "", size=9, align="center", key="issuing_body")
    y = 70
    def party(x, yy, ww, hh, label, name, addr, nk, ak):
        doc.rect(x, yy, ww, hh)
        doc.text(x + 3, yy + 8, label, size=6.5)
        ty = yy + 20
        doc.text(x + 5, ty, name, size=8.5, bold=True, key=nk)
        ty += 10.5
        for ln in lines_of(addr):
            doc.text(x + 5, ty, ln, size=8, key=ak)
            ty += 10
    party(x0, y, w / 2, 70, "1. Exporter", d["exporter_name"], d["exporter_address"], "exporter_name", "exporter_address")
    doc.boxed_field(x0 + w / 2, y, w / 2, 35, "Certificate No.", d["certificate_number"], key="certificate_number", size=11)
    doc.boxed_field(x0 + w / 2, y + 35, w / 2, 35, "3. Country of origin", d["country_of_origin"], key="country_of_origin", size=10)
    y += 70
    party(x0, y, w / 2, 70, "2. Consignee", d["consignee_name"], d["consignee_address"], "consignee_name", "consignee_address")
    doc.boxed_field(x0 + w / 2, y, w / 2, 35, "4. Transport details", d["transport_details"], key="transport_details", size=8)
    doc.boxed_field(x0 + w / 2, y + 35, w / 2, 35, "5. Invoice number", d["invoice_reference"] or "", key="invoice_reference")
    y += 82
    rows = [{"_i": i, "description": g["description"], "hs_code": g["hs_code"], "quantity": c.q(g["quantity"])}
            for i, g in enumerate(d["goods"])]
    y = doc.table(x0, y, [("6. Description of goods", 300, "left", "description"), ("HS code", 100, "left", "hs_code"),
                          ("Quantity", 123, "right", "quantity")], rows, key="goods") + 24
    y = doc.paragraph(x0, y, w, [("The undersigned authority certifies that the goods described above originate in the country "
                                  "shown in box 3. (Fictional issuing body; specimen certificate for testing only.)", None)], size=8.5)
    doc.text(x0, y + 20, "Date of issue: ", size=9, bold=True)
    doc.text(x0 + 75, y + 20, c.d(d["date_of_issue"]), size=9, key="date_of_issue")
    return doc.save(), doc.boxes


# ====================================================================== financial
def payslip(d, s, path):
    c = Ctx(s)
    c.cur = d["currency"]
    doc = new_doc(path, s, "Payslip", page_numbers=None)
    W = doc.W
    y = _issuer_header(doc, c, d["employer_name"], "employer_name", d["employer_address"], "employer_address",
                       c.L(["PAYSLIP", "Pay Statement", "Payslip"]),
                       [("Employee", d["employee_name"], "employee_name"), ("Employee no.", d["employee_id"], "employee_id"),
                        ("Pay date", c.d(d["pay_date"]), "pay_date")], "#283593")
    doc.text(40, y + 4, "Pay period:", size=8.5, bold=True)
    w = doc.text(100, y + 4, c.d(d["pay_period_start"]), size=8.5, key="pay_period_start")
    doc.text(104 + w, y + 4, "-", size=8.5)
    doc.text(112 + w, y + 4, c.d(d["pay_period_end"]), size=8.5, key="pay_period_end")
    y += 20
    e_rows = [{"_i": i, "description": e["description"], "amount": c.n(e["amount"])} for i, e in enumerate(d["earnings"])]
    d_rows = [{"_i": i, "description": e["description"], "amount": c.n(e["amount"])} for i, e in enumerate(d["deductions"])]
    y1 = doc.table(40, y, [("Earnings", 160, "left", "description"), ("Amount", 90, "right", "amount")], e_rows, key="earnings")
    y2 = doc.table(305, y, [("Deductions", 160, "left", "description"), ("Amount", 90, "right", "amount")], d_rows, key="deductions")
    y = max(y1, y2) + 14
    for lab, v, key, x in [("Gross pay", d["gross_pay"], "gross_pay", 40), ("Total deductions", d["total_deductions"], "total_deductions", 305)]:
        doc.text(x, y, lab, size=9, bold=True)
        doc.text(x + 250, y, c.m(v), size=9, align="right", key=key)
    y += 24
    doc.rect(305, y - 14, 250, 24, fill="#e8eaf6")
    doc.text(312, y + 2, "NET PAY", size=11, bold=True)
    doc.text(548, y + 2, c.m(d["net_pay"]), size=11, bold=True, align="right", key="net_pay")
    if d.get("ytd_gross") is not None:
        doc.text(40, y + 2, "Year to date gross:", size=8.5)
        doc.text(140, y + 2, c.m(d["ytd_gross"]), size=8.5, key="ytd_gross")
    doc.text(40, y + 18, "Currency:", size=8.5)
    doc.text(90, y + 18, d["currency"], size=8.5, key="currency")
    footer_note(doc, "Fictional employer and employee. Test document generated for DocExtract evaluation.", y=y + 50)
    return doc.save(), doc.boxes


def employment_letter(d, s, path):
    c = Ctx({**s, "date": "long" if s.get("date") != "mdy" else "long_us"})
    c.cur = d["currency"]
    doc = new_doc(path, {**s, "family": "serif"}, "Employment letter", page_numbers=None)
    W = doc.W
    doc.text(40, 56, d["employer_name"], size=15, bold=True, key="employer_name")
    y = 72
    for ln in lines_of(d["employer_address"]):
        doc.text(40, y, ln, size=9, key="employer_address")
        y += 11
    doc.hline(40, W - 40, y + 4)
    y += 30
    doc.text(40, y, c.d(d["letter_date"]), size=10.5, key="letter_date")
    y += 30
    doc.text(40, y, "To whom it may concern,", size=10.5)
    y += 24
    salary = c.m(d["annual_salary"])
    segs = [("This letter confirms that", None), (d["employee_name"], "employee_name"), ("has been employed by", None),
            (d["employer_name"] + ",", None), ("as", None), (d["job_title"], "job_title"), ("since", None),
            (c.d(d["employment_start_date"]) + ".", "employment_start_date"),
            ("The employment is", None), (d["employment_type"], "employment_type"), ("and the current annual gross salary is", None),
            (salary + ".", "annual_salary")]
    y = doc.paragraph(40, y, W - 80, segs, size=10.5)
    y += 8
    y = doc.paragraph(40, y, W - 80, [("This letter is issued at the employee's request for the purpose of a loan application "
                                       "and does not create any liability for the company. Please contact our HR team if you need "
                                       "anything further.", None)], size=10.5)
    y += 40
    doc.text(40, y, "Yours faithfully,", size=10.5)
    y += 36
    if s.get("handwriting"):
        doc.text(40, y, d["signatory_name"], size=18, font="Hand2")
    y += 18
    doc.text(40, y, d["signatory_name"], size=10.5, bold=True, key="signatory_name")
    doc.text(40, y + 14, d["signatory_title"], size=10.5, key="signatory_title")
    doc.text(40, doc.H - 40, f"Fictional employer. Test letter generated for DocExtract evaluation. Currency: {d['currency']}",
             size=6.5, color="#666666")
    return doc.save(), doc.boxes


def loan_application(d, s, path):
    c = Ctx(s)
    c.cur = d["currency"]
    doc = new_doc(path, s, "Loan application")
    W = doc.W
    hand = "Hand" if s.get("handwriting") else None
    vs = 12 if hand else 9
    doc.text(40, 48, s["_bank"], size=13, bold=True)
    doc.text(W - 40, 48, "PERSONAL LOAN APPLICATION", size=13, bold=True, align="right")
    doc.text(W - 40, 60, "Fictional lender - specimen form", size=6.5, align="right", color="#aa0000")
    x0, w = 40, W - 80
    h = 34 if hand else 30
    y = 76
    sections = [
        ("1. ABOUT YOU", [[(0.6, "Full name", d["applicant_name"], "applicant_name"), (0.4, "Date of birth", c.d(d["date_of_birth"]), "date_of_birth")],
                          [(1.0, "Home address", d["address"], "address")],
                          [(0.4, "Phone", d["phone"], "phone"), (0.6, "Email", d["email"], "email")]]),
        ("2. EMPLOYMENT AND INCOME", [[(0.6, "Employer", d["employer_name"], "employer_name"), (0.4, "Job title", d["job_title"], "job_title")],
                                     [(0.4, "Employed since", c.d(d["employment_start_date"]), "employment_start_date"),
                                      (0.6, f"Monthly gross income ({d['currency']})", c.n(d["monthly_gross_income"]), "monthly_gross_income")]]),
        ("3. THE LOAN", [[(0.35, f"Amount requested ({d['currency']})", c.n(d["loan_amount"]), "loan_amount"),
                          (0.25, "Term (months)", str(d["loan_term_months"]) if d["loan_term_months"] is not None else "", "loan_term_months"),
                          (0.4, "Purpose", d["loan_purpose"], "loan_purpose")],
                         [(0.6, "Pay the loan into account (IBAN)", d["bank_account_number"], "bank_account_number"),
                          (0.4, "Date of application", c.d(d["application_date"]), "application_date")]]),
    ]
    for title, grid in sections:
        doc.rect(x0, y, w, 14, fill="#e3e9f2")
        doc.text(x0 + 4, y + 10, title, size=7.5, bold=True)
        y += 14
        for row in grid:
            xx = x0
            for frac, lab, val, key in row:
                doc.boxed_field(xx, y, w * frac, h, lab, val, key=key, size=vs, font=hand)
                xx += w * frac
            y += h
        y += 10
    doc.text(x0, y + 6, "Declaration: I confirm the information above is correct. (Specimen form; fictional data.)", size=7)
    doc.text(x0, y + 18, f"Currency: {d['currency']}", size=7)
    return doc.save(), doc.boxes


def tax_summary(d, s, path):
    c = Ctx(s)
    c.cur = d["currency"]
    doc = new_doc(path, s, "Annual earnings summary", page_numbers=None)
    W = doc.W
    doc.rect(40, 40, W - 80, 40, fill="#eceff1")
    doc.text(50, 58, "ANNUAL EARNINGS AND TAX SUMMARY", size=13, bold=True)
    doc.text(50, 72, "Employer's end-of-year statement (fictional generic layout, not a government form)", size=7)
    doc.text(W - 50, 64, "Tax year ", size=10, align="right")
    doc.text(W - 50, 76, d["tax_year"], size=11, bold=True, align="right", key="tax_year")
    y = 108
    rows = [("Employer", d["employer_name"], "employer_name"), ("Employer tax reference", d["employer_tax_id"], "employer_tax_id"),
            ("Employee", d["employee_name"], "employee_name"), ("Employee tax reference", d["employee_tax_reference"], "employee_tax_reference")]
    for lab, val, key in rows:
        doc.text(50, y, lab, size=9, bold=True)
        doc.text(210, y, val or "", size=9, key=key)
        y += 16
    y += 10
    rows = [("Total pay in this employment", d["total_gross_pay"], "total_gross_pay"),
            ("Income tax deducted", d["total_tax_withheld"], "total_tax_withheld"),
            ("Social / national insurance contributions", d["total_social_contributions"], "total_social_contributions")]
    for lab, val, key in rows:
        doc.rect(50, y - 12, W - 100, 20)
        doc.text(56, y + 1, lab, size=9)
        doc.text(W - 56, y + 1, c.m(val), size=9.5, bold=True, align="right", key=key)
        y += 20
    doc.text(50, y + 14, f"All amounts in {d['currency']}.", size=8)
    doc.record("currency", [50 + doc.width("All amounts in ", doc.reg, 8), y + 14 - 6.4,
                            50 + doc.width(f"All amounts in {d['currency']}", doc.reg, 8), y + 14 + 1.9], d["currency"])
    footer_note(doc, "Fictional employer and employee. Test document generated for DocExtract evaluation.")
    return doc.save(), doc.boxes


# ====================================================================== out-of-catalogue (unknown)
def quotation(d, s, path):
    data = dict(d)
    return invoice(data, s, path, title="QUOTATION")


def proforma_invoice(d, s, path):
    return commercial_invoice(d, s, path, title="PRO FORMA INVOICE")


def _prose(path, s, title, heading_lines, paras):
    doc = new_doc(path, s, title, page_numbers=None)
    W = doc.W
    y = 56
    for i, ln in enumerate(heading_lines):
        doc.text(40, y, ln, size=13 if i == 0 else 9, bold=i == 0)
        y += 16 if i == 0 else 12
    y += 16
    for p in paras:
        y = doc.paragraph(40, y, W - 80, [(p, None)], size=10) + 8
    footer_note(doc, "Fictional content generated for DocExtract evaluation.")
    return doc.save(), doc.boxes


def cover_letter(d, s, path):
    return _prose(path, s, "Cover letter", [d["company"], d["date"], "", f"Dear {d['to']},"], d["paras"])


def meeting_minutes(d, s, path):
    return _prose(path, s, "Minutes", [f"Minutes - {d['title']}", d["date"], f"Attendees: {d['attendees']}"], d["paras"])


def internal_memo(d, s, path):
    return _prose(path, s, "Memo", ["MEMO", f"To: {d['to']}", f"From: {d['from']}", f"Date: {d['date']}", f"Subject: {d['subject']}"],
                  d["paras"])


def restaurant_menu(d, s, path):
    doc = new_doc(path, {**s, "family": "serif"}, "Menu", page_numbers=None)
    W = doc.W
    doc.text(W / 2, 70, d["name"], size=22, bold=True, align="center")
    doc.text(W / 2, 88, "Seasonal menu", size=10, align="center")
    y = 130
    for section, items in d["sections"]:
        doc.text(W / 2, y, section.upper(), size=12, bold=True, align="center")
        y += 20
        for name, price in items:
            doc.text(90, y, name, size=10)
            doc.text(W - 90, y, price, size=10, align="right")
            y += 16
        y += 14
    footer_note(doc, "Fictional restaurant generated for DocExtract evaluation.")
    return doc.save(), doc.boxes


RENDERERS = {k: v for k, v in globals().items() if callable(v) and k in {
    "id_card", "passport", "insurance_card", "utility_bill", "bank_statement", "purchase_order", "invoice", "delivery_note",
    "goods_received_note", "claim_form", "medical_invoice", "discharge_summary", "lab_report", "prescription",
    "commercial_invoice", "packing_list", "bill_of_lading", "air_waybill", "certificate_of_origin", "payslip",
    "employment_letter", "loan_application", "tax_summary", "quotation", "proforma_invoice", "cover_letter",
    "meeting_minutes", "internal_memo", "restaurant_menu"}}


def render(doc_type, data, style, path):
    return RENDERERS[doc_type](data, style, path)
