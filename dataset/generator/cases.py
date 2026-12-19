"""Case generators: one function per workflow. Each returns the documents of one
case (gold data, style hints, tags) plus the scenario applied, so build.py can
render them and compute expected cross-document flags.

Gold data is always exactly what is printed on the page. A scenario that makes
two documents disagree changes what one document prints, and the gold of that
document changes with it; the disagreement is what the case-level expectations
record.
"""
from __future__ import annotations

import copy
import datetime as dt

from fakedata import (AIRPORTS, BANKS, CARRIERS_AIR, CARRIERS_SEA, COUNTRIES, DRUGS, GOODS, HOSPITALS, ICD10, INCOTERMS,
                      INSURERS, JOB_TITLES, LAB_PANEL, PORTS, SERVICES, STREET_ABBR, SUPPLY_ITEMS, Fake, mrz_td3)
from render import addr_text

R2 = lambda v: round(v + 1e-9, 2)


def iso(d):
    return d.isoformat() if d else None


def style_for(fk: Fake, country: str, layouts=("A", "B", "C"), **extra):
    r = fk.r
    cdate = COUNTRIES[country]["date"]
    st = {
        "layout": r.choice(layouts),
        "family": r.choice(["sans", "serif", "narrow"]),
        "date": r.choice([cdate, cdate, "iso", "long"]) if cdate != "mdy" else r.choice(["mdy", "mdy", "long_us", "iso"]),
        "num": "eu" if (country == "DE" and r.random() < 0.7) else ("in" if country == "IN" and r.random() < 0.6 else "en"),
        "money": r.choice(["code", "code", "symbol"]),
        "paper": "letter" if country == "US" else "a4",
    }
    st.update(extra)
    return st


def person_name(p):
    return p["full_name"]


def swap_letter(fk: Fake, s: str) -> str:
    """A one-letter typo inside the longest word (a real mismatch, not OCR noise)."""
    words = s.split(" ")
    i = max(range(len(words)), key=lambda k: len(words[k]))
    w = words[i]
    j = fk.r.randint(1, len(w) - 2)
    vowels = "aeiou"
    ch = w[j]
    repl = fk.r.choice([v for v in vowels if v != ch.lower()]) if ch.lower() in vowels else fk.r.choice([c for c in "nrstlm" if c != ch.lower()])
    words[i] = w[:j] + repl + w[j + 1:]
    return " ".join(words)


def abbreviate_addr(a: dict) -> dict:
    a = dict(a)
    for k, v in STREET_ABBR.items():
        if a["line1"].endswith(k):
            a["line1"] = a["line1"][: -len(k)] + v
            return a
    return a


def change_house_no(fk: Fake, a: dict) -> dict:
    a = dict(a)
    no, rest = a["line1"].split(" ", 1)
    a["line1"] = f"{int(no) + fk.r.randint(2, 30)} {rest}"
    return a


class CaseBuilder:
    def __init__(self, fk: Fake, case_id: str, case_date: dt.date, layouts):
        self.fk, self.case_id, self.case_date, self.layouts = fk, case_id, case_date, layouts
        self.docs: list[dict] = []
        self.scenario: list[dict] = []

    def add(self, slot, doc_type, data, style, tags=(), notes=None):
        self.docs.append({"slot": slot, "type": doc_type, "data": data, "style": style, "tags": sorted(set(tags))})
        return data

    def note(self, kind, intent, **kw):
        self.scenario.append({"kind": kind, "intent": intent, **kw})

    def drop_slot(self, slot):
        self.docs = [d for d in self.docs if d["slot"] != slot]


# =========================================================================== KYC
KYC_SCENARIOS = ["clean", "clean", "clean", "name_typo", "middle_name_missing", "address_mismatch", "address_abbrev",
                 "expired_id", "old_proof_of_address", "missing_slot", "missing_field", "unknown_doc"]


def gen_bank_statement(fk: Fake, holder: dict, bank: str, start: dt.date, end: dt.date, cur: str, salary=None,
                       employer=None, address_override=None, holder_name=None, n_tx=None):
    r = fk.r
    opening = fk.money(300, 6000)
    bal = opening
    txs = []
    days = (end - start).days
    n = n_tx or r.randint(14, 55)
    pay_days = []
    if salary:
        d = start
        while d <= end:
            if d.day == 28:
                pay_days.append(d)
            d += dt.timedelta(days=1)
    events = sorted([start + dt.timedelta(days=r.randint(0, days)) for _ in range(n)])
    merch = ["CARD PAYMENT GROCER", "DIRECT DEBIT ENERGY", "STANDING ORDER RENT", "CARD PAYMENT FUEL STN", "ATM WITHDRAWAL",
             "TRANSFER TO SAVINGS", "CARD PAYMENT BOOKSHOP", "MOBILE PHONE DD", "CARD PAYMENT PHARMACY", "ONLINE PAYMENT REF",
             "CARD PAYMENT CAFE", "REFUND ONLINE STORE", "INTEREST PAID", "TRANSFER FROM J SMITH"]
    for ev in sorted(events + pay_days):
        if ev in pay_days and salary:
            amt = salary
            txs.append({"date": iso(ev), "description": f"SALARY {employer.upper()[:22]}", "debit": None, "credit": amt})
            bal = R2(bal + amt)
        else:
            desc = r.choice(merch)
            if desc.startswith(("REFUND", "INTEREST", "TRANSFER FROM")):
                amt = fk.money(2, 180)
                txs.append({"date": iso(ev), "description": desc, "debit": None, "credit": amt})
                bal = R2(bal + amt)
            else:
                amt = fk.money(3, 420) if "RENT" not in desc else fk.money(600, 1500)
                txs.append({"date": iso(ev), "description": desc, "debit": amt, "credit": None})
                bal = R2(bal - amt)
        txs[-1]["balance"] = bal
    tc = R2(sum(t["credit"] or 0 for t in txs))
    td = R2(sum(t["debit"] or 0 for t in txs))
    return {"bank_name": bank, "account_holder_name": holder_name or holder["full_name"],
            "account_holder_address": addr_text(address_override or holder["address"]), "account_number": fk.iban(),
            "currency": cur, "statement_period_start": iso(start), "statement_period_end": iso(end),
            "opening_balance": opening, "closing_balance": bal, "total_credits": tc, "total_debits": td, "transactions": txs}


def gen_identity(fk: Fake, p: dict, case_date: dt.date, kind: str, expired=False, lookalike=False):
    r = fk.r
    issue = case_date - dt.timedelta(days=r.randint(200, 3000))
    expiry = issue + dt.timedelta(days=365 * 10)
    if expired:
        expiry = case_date - dt.timedelta(days=r.randint(15, 400))
        issue = expiry - dt.timedelta(days=365 * 10)
    elif expiry <= case_date:
        expiry = case_date + dt.timedelta(days=r.randint(200, 2000))
    dob = dt.date.fromisoformat(p["date_of_birth"])
    pob = r.choice(["Utopia City", "Port Meridian", "New Harbour", "Lakeside"])
    if kind == "passport":
        num = f"{r.choice('ABCDEFGHJK')}{r.choice('ABCDEFGHJK')}{r.randint(1000000, 9999999)}"
        mrz = mrz_td3(num, p["surname"], p["given_names"], "UTO", dob, p["sex"], expiry)
        return {"passport_number": num, "surname": p["surname"].upper(), "given_names": p["given_names"].upper(),
                "nationality": "UTOPIAN", "date_of_birth": p["date_of_birth"], "sex": p["sex"], "place_of_birth": pob,
                "date_of_issue": iso(issue), "date_of_expiry": iso(expiry), "issuing_authority": "Utopia Passport Office (specimen)",
                "mrz_line1": mrz[0], "mrz_line2": mrz[1]}
    num = f"UT{r.randint(10, 99)}{r.choice('OSI')}{r.randint(100000, 999999)}" if lookalike else f"UT{r.randint(10, 99)}{r.choice('ABCDEFGH')}{r.randint(100000, 999999)}"
    return {"document_number": num, "surname": p["surname"].upper(), "given_names": p["given_names"],
            "date_of_birth": p["date_of_birth"], "sex": p["sex"], "nationality": "Utopian", "place_of_birth": pob,
            "address": addr_text(p["address"]), "date_of_issue": iso(issue), "date_of_expiry": iso(expiry),
            "issuing_authority": "Civil Registry of Utopia (specimen)"}


def gen_kyc(fk: Fake, case_id: str, case_date: dt.date, layouts, scenario=None) -> CaseBuilder:
    r = fk.r
    cb = CaseBuilder(fk, case_id, case_date, layouts)
    sc = scenario or r.choice(KYC_SCENARIOS)
    country = r.choice(["GB", "US", "DE", "IN", "SG", "AE"])
    p = fk.person(country)
    cur = COUNTRIES[country]["cur"]
    kind = r.choice(["id_card", "passport"])
    ident = gen_identity(fk, p, case_date, kind, expired=sc == "expired_id", lookalike=False)
    cb.add("identity", kind, ident, style_for(fk, country, layouts), ["card"])
    # utility bill
    bill_date = case_date - dt.timedelta(days=r.randint(5, 60) if sc != "old_proof_of_address" else r.randint(130, 300))
    ps = bill_date - dt.timedelta(days=r.randint(85, 95))
    pe = bill_date - dt.timedelta(days=3)
    charges = [{"description": "Energy used (kWh x rate)", "amount": fk.money(60, 380)},
               {"description": "Standing charge", "amount": fk.money(8, 40)}]
    if r.random() < 0.5:
        charges.append({"description": "Discount - paperless billing", "amount": -fk.money(2, 8)})
    tax = R2(sum(c["amount"] for c in charges) * 0.05)
    charges.append({"description": "VAT at 5%", "amount": tax})
    ub_addr = p["address"]
    ub_name = p["full_name"]
    if sc == "middle_name_missing" and p["middle_name"]:
        ub_name = f"{p['first_name']} {p['surname']}"
        cb.note("middle_name_missing", "partial_match", concept="holder_name", slot="proof_of_address")
    elif sc == "middle_name_missing":
        sc = "address_abbrev"
    if sc == "address_abbrev":
        ab = abbreviate_addr(p["address"])
        if ab != p["address"]:
            ub_addr = ab
            cb.note("address_abbrev", "match", concept="address", slot="proof_of_address")
        else:
            sc = "clean"
    if sc == "address_mismatch":
        ub_addr = change_house_no(fk, p["address"])
        cb.note("address_mismatch", "mismatch", concept="address", slot="proof_of_address")
    provider_c = fk.company("utility", country)
    ub = {"provider_name": provider_c["name"], "account_number": fk.doc_no("AC", 9), "customer_name": ub_name,
          "service_address": addr_text(ub_addr), "bill_date": iso(bill_date), "billing_period_start": iso(ps),
          "billing_period_end": iso(pe), "due_date": iso(bill_date + dt.timedelta(days=21)), "currency": cur,
          "amount_due": R2(sum(c["amount"] for c in charges)), "charges": charges}
    cb.add("proof_of_address", "utility_bill", ub, style_for(fk, country, layouts, _provider_addr=addr_text(provider_c["address"])),
           ["table"])
    # bank statement
    end = case_date - dt.timedelta(days=r.randint(2, 25))
    start = end - dt.timedelta(days=r.choice([30, 60, 90]))
    bs_name = p["full_name"]
    if sc == "name_typo":
        bs_name = swap_letter(fk, p["full_name"])
        cb.note("name_typo", "mismatch", concept="holder_name", slot="bank_statement")
    bs = gen_bank_statement(fk, p, r.choice(BANKS), start, end, cur, holder_name=bs_name)
    if sc == "missing_field":
        bs["account_holder_address"] = None
        cb.note("missing_field", "missing", concept="address", slot="bank_statement")
    tags = ["table", "multi_page"] if len(bs["transactions"]) > 22 else ["table"]
    cb.add("bank_statement", "bank_statement", bs, style_for(fk, country, layouts), tags)
    if sc == "missing_slot":
        cb.drop_slot("proof_of_address")
        cb.note("missing_slot", "incomplete", slot="proof_of_address")
    if sc == "expired_id":
        cb.note("expired_id", "rule_fail", rule="identity_not_expired")
    if sc == "old_proof_of_address":
        cb.note("old_proof_of_address", "rule_fail", rule="proof_of_address_recent")
    if sc == "unknown_doc":
        cb.note("unknown_doc", "unknown_document")
    cb.scenario_name = sc
    cb.country = country
    return cb


# =========================================================================== supplier payment (logistics)
LOG_SCENARIOS = ["clean", "clean", "clean", "qty_short", "price_change", "po_ref_typo", "supplier_suffix", "tax_id_mismatch",
                 "total_over_tolerance", "missing_slot", "missing_field", "unknown_doc", "lookalike_chars"]


def gen_supplier_payment(fk: Fake, case_id, case_date, layouts, scenario=None) -> CaseBuilder:
    r = fk.r
    cb = CaseBuilder(fk, case_id, case_date, layouts)
    sc = scenario or r.choice(LOG_SCENARIOS)
    country = r.choice(["GB", "US", "DE", "IN", "SG"])
    cur = COUNTRIES[country]["cur"]
    buyer = fk.company("employer", country)
    supplier = fk.company("supply", country)
    order_date = case_date - dt.timedelta(days=r.randint(20, 45))
    po_no = f"PO-{order_date.year}-{r.randint(1000, 9999)}"
    n = r.randint(2, 14)
    items = r.sample(SUPPLY_ITEMS, min(n, len(SUPPLY_ITEMS)))
    tax_rate = {"GB": 0.2, "US": 0.0725, "DE": 0.19, "IN": 0.18, "SG": 0.09}[country]
    lines = []
    for i, (desc, (lo, hi), unit) in enumerate(items):
        q = r.choice([2, 4, 5, 10, 12, 20, 25, 40, 50, 100])
        up = fk.money(lo, hi)
        lines.append({"line_no": i + 1, "item_code": f"SKU-{r.randint(10000, 99999)}", "description": desc, "quantity": q,
                      "unit": unit, "unit_price": up, "amount": R2(q * up)})
    sub = R2(sum(l["amount"] for l in lines))
    tax = R2(sub * tax_rate)
    ship_to = fk.address(country)
    po = {"po_number": po_no, "order_date": iso(order_date), "buyer_name": buyer["name"], "buyer_address": addr_text(buyer["address"]),
          "supplier_name": supplier["name"], "supplier_address": addr_text(supplier["address"]), "supplier_tax_id": supplier["tax_id"],
          "ship_to_address": addr_text(ship_to), "delivery_date": iso(order_date + dt.timedelta(days=r.randint(7, 21))),
          "payment_terms": r.choice(["Net 30", "Net 45", "30 days from invoice", "Net 60"]), "currency": cur,
          "line_items": lines, "subtotal": sub, "tax_amount": tax, "total": R2(sub + tax)}
    tags = ["table"] + (["multi_page"] if n > 11 else [])
    cb.add("purchase_order", "purchase_order", po, style_for(fk, country, layouts), tags)
    # delivery
    dlv_date = order_date + dt.timedelta(days=r.randint(5, 15))
    dlines = [{"item_code": l["item_code"], "description": l["description"], "quantity_ordered": l["quantity"],
               "quantity_delivered": l["quantity"], "unit": l["unit"]} for l in lines]
    if sc == "qty_short":
        k = r.randrange(len(dlines))
        dlines[k]["quantity_delivered"] = max(1, dlines[k]["quantity_ordered"] - r.randint(1, max(1, dlines[k]["quantity_ordered"] // 2)))
        cb.note("qty_short", "mismatch", concept="items", slot="delivery", row=dlines[k]["description"])
    carrier = fk.company("freight", country)["name"]
    dn = {"delivery_note_number": f"DN{r.randint(100000, 999999)}", "delivery_date": iso(dlv_date),
          "po_reference": po_no, "supplier_name": supplier["name"], "recipient_name": buyer["name"],
          "delivery_address": addr_text(ship_to), "carrier": carrier, "line_items": dlines,
          "total_packages": r.randint(1, 30), "received_by": fk.person(country)["full_name"]}
    if sc == "po_ref_typo":
        dn["po_reference"] = f"PO-{order_date.year}-{int(po_no[-4:]) + r.choice([1, -1, 10]):04d}"
        cb.note("po_ref_typo", "mismatch", concept="po_number", slot="delivery")
    hw = r.random() < 0.35
    cb.add("delivery", "delivery_note", dn, style_for(fk, country, layouts, handwriting=hw, _supplier_addr=addr_text(supplier["address"])),
           ["table"] + (["handwriting"] if hw else []))
    # invoice
    inv_date = dlv_date + dt.timedelta(days=r.randint(0, 6))
    ilines = [{"description": l["description"], "quantity": l["quantity"], "unit_price": l["unit_price"], "amount": l["amount"]} for l in lines]
    if sc == "price_change":
        k = r.randrange(len(ilines))
        ilines[k]["unit_price"] = R2(ilines[k]["unit_price"] * r.choice([1.1, 1.15, 1.25]))
        ilines[k]["amount"] = R2(ilines[k]["unit_price"] * ilines[k]["quantity"])
        cb.note("price_change", "mismatch", concept="items", slot="invoice", row=ilines[k]["description"])
    if sc == "total_over_tolerance":
        extra = {"description": "Expedited delivery surcharge", "quantity": 1, "unit_price": R2(sub * 0.06), "amount": R2(sub * 0.06)}
        ilines.append(extra)
        cb.note("total_over_tolerance", "mismatch", concept="order_total", slot="invoice")
        cb.note("total_over_tolerance", "missing", concept="items", slot="invoice", row=extra["description"])
        cb.note("total_over_tolerance", "rule_fail", rule="invoice_within_po_total")
    isub = R2(sum(l["amount"] for l in ilines))
    itax = R2(isub * tax_rate)
    if sc in ("price_change",):
        cb.note("price_change", "mismatch", concept="order_total", slot="invoice") if abs(isub + itax - po["total"]) > po["total"] * 0.005 else None
        if isub + itax > po["total"] * 1.02:
            cb.note("price_change", "rule_fail", rule="invoice_within_po_total")
    sname = supplier["name"]
    if sc == "supplier_suffix":
        base = sname.rsplit(" ", 1)[0] if sname.split()[-1] in ("Ltd", "LLC", "GmbH", "AG", "PLC") else sname
        alt = {"Ltd": "Limited", "Limited": "Ltd", "LLC": "L.L.C.", "Inc.": "Incorporated", "GmbH": "GmbH", "Pvt Ltd": "Private Limited",
               "Private Limited": "Pvt. Ltd.", "Pte Ltd": "Pte. Ltd.", "Corp.": "Corporation", "AG": "AG", "PLC": "plc"}
        suf = next((s for s in sorted(alt, key=len, reverse=True) if sname.endswith(" " + s)), None)
        sname = (sname[: -len(suf)] + alt[suf]).upper() if suf else sname.upper()
        cb.note("supplier_suffix", "match", concept="supplier_name", slot="invoice")
    tid = supplier["tax_id"]
    if sc == "tax_id_mismatch":
        digits = [i for i, ch in enumerate(tid) if ch.isdigit()]
        k = digits[-1]
        tid = tid[:k] + str((int(tid[k]) + 3) % 10) + tid[k + 1:]
        cb.note("tax_id_mismatch", "mismatch", concept="supplier_tax_id", slot="invoice")
    if sc == "lookalike_chars":
        tid2 = tid.replace("0", "O", 1)
        if tid2 != tid:
            tid = tid2
            cb.note("lookalike_chars", "match", concept="supplier_tax_id", slot="invoice", warning="lookalike")
        else:
            sc = "clean"
    inv = {"invoice_number": f"INV-{inv_date.year}-{r.randint(10000, 99999)}", "invoice_date": iso(inv_date),
           "due_date": iso(inv_date + dt.timedelta(days=30)), "po_reference": po_no, "supplier_name": sname,
           "supplier_address": addr_text(supplier["address"]), "supplier_tax_id": tid, "buyer_name": buyer["name"],
           "buyer_address": addr_text(buyer["address"]), "currency": cur, "line_items": ilines, "subtotal": isub,
           "tax_amount": itax, "total": R2(isub + itax), "bank_iban": fk.iban(), "payment_terms": po["payment_terms"]}
    if sc == "missing_field":
        inv["po_reference"] = None
        cb.note("missing_field", "missing", concept="po_number", slot="invoice")
    cb.add("invoice", "invoice", inv, style_for(fk, country, layouts), ["table"] + (["multi_page"] if len(ilines) > 13 else []))
    # GRN (optional)
    if r.random() < 0.6:
        glines = [{"item_code": l["item_code"], "description": l["description"], "quantity_received": l["quantity_delivered"],
                   "quantity_rejected": 0} for l in dlines]
        if r.random() < 0.3:
            k = r.randrange(len(glines))
            rej = max(1, int(glines[k]["quantity_received"] * 0.1))
            glines[k]["quantity_rejected"] = rej
        hw = r.random() < 0.4
        cb.add("grn", "goods_received_note",
               {"grn_number": f"GRN-{r.randint(10000, 99999)}", "received_date": iso(dlv_date), "po_reference": po_no,
                "delivery_note_reference": dn["delivery_note_number"], "supplier_name": supplier["name"],
                "warehouse": f"{buyer['address']['city']} DC{r.randint(1, 4)}", "line_items": glines,
                "inspected_by": fk.person(country)["full_name"]},
               style_for(fk, country, layouts, handwriting=hw, _buyer_name=buyer["name"]), ["table"] + (["handwriting"] if hw else []))
    if sc == "missing_slot":
        cb.drop_slot("delivery")
        cb.note("missing_slot", "incomplete", slot="delivery")
    if sc == "unknown_doc":
        cb.note("unknown_doc", "unknown_document")
    cb.scenario_name = sc
    cb.country = country
    return cb


# =========================================================================== medical claim
MED_SCENARIOS = ["clean", "clean", "clean", "member_id_typo", "dob_mismatch", "total_mismatch", "discharge_date_mismatch",
                 "diagnosis_mismatch", "missing_slot", "missing_field", "unknown_doc", "name_order"]


def gen_medical(fk: Fake, case_id, case_date, layouts, scenario=None) -> CaseBuilder:
    r = fk.r
    cb = CaseBuilder(fk, case_id, case_date, layouts)
    sc = scenario or r.choice(MED_SCENARIOS)
    country = r.choice(["US", "GB", "IN", "SG", "AE"])
    cur = COUNTRIES[country]["cur"]
    p = fk.person(country)
    insurer = r.choice(INSURERS)
    hosp = r.choice(HOSPITALS)
    hosp_addr = addr_text(fk.address(country))
    member_id = f"{r.choice(['UMH', 'SPH', 'MCI', 'BHP'])}{r.randint(10000000, 99999999)}"
    group = f"GRP-{r.randint(1000, 9999)}"
    adm = case_date - dt.timedelta(days=r.randint(10, 40))
    stay = r.randint(0, 6)
    dis = adm + dt.timedelta(days=stay)
    dx = r.sample(ICD10, r.randint(1, 3))
    prov_id = f"PRV-{r.randint(100000, 999999)}"
    svcs = []
    for code, desc, (lo, hi) in r.sample(SERVICES, r.randint(3, 8)):
        sd = adm + dt.timedelta(days=r.randint(0, stay))
        qty = stay if "per day" in desc and stay > 0 else 1
        unit = fk.money(lo, hi)
        svcs.append({"service_date": iso(sd), "service_code": code, "description": desc, "quantity": qty, "amount": R2(unit * qty)})
    svcs.sort(key=lambda s: s["service_date"])
    total = R2(sum(s["amount"] for s in svcs))
    card = {"insurer_name": insurer, "member_name": p["full_name"], "member_id": member_id, "group_number": group,
            "plan_name": r.choice(["Silver Plus", "Gold Family", "Essential Care", "Premier Health"]),
            "date_of_birth": p["date_of_birth"], "effective_date": iso(dt.date(adm.year, 1, 1))}
    cb.add("insurance_card", "insurance_card", card, style_for(fk, country, layouts), ["card"])
    claim_name = p["full_name"]
    if sc == "name_order":
        claim_name = f"{p['surname']}, {p['first_name']}" + (f" {p['middle_name']}" if p["middle_name"] else "")
        cb.note("name_order", "match", concept="patient_name", slot="claim_form")
    claim_svcs = [{"service_date": s["service_date"], "service_code": s["service_code"], "description": s["description"],
                   "charge": s["amount"]} for s in svcs]
    claim_total = total
    if sc == "total_mismatch":
        claim_total = R2(total + r.choice([50, 100, 250, 1000]))
        claim_svcs[-1]["charge"] = R2(claim_svcs[-1]["charge"] + (claim_total - total))
        cb.note("total_mismatch", "mismatch", concept="total_charges", slot="claim_form")
    claim_mid = member_id
    if sc == "member_id_typo":
        claim_mid = member_id[:-2] + member_id[-1] + member_id[-2] if member_id[-1] != member_id[-2] else member_id[:-1] + str((int(member_id[-1]) + 1) % 10)
        cb.note("member_id_typo", "mismatch", concept="member_id", slot="claim_form")
    dx_codes = [c for c, _ in dx]
    claim_dx = list(dx_codes)
    if sc == "diagnosis_mismatch":
        other = r.choice([c for c, _ in ICD10 if c not in dx_codes])
        claim_dx[0] = other
        cb.note("diagnosis_mismatch", "mismatch", concept="primary_diagnosis", slot="claim_form")
    claim = {"patient_name": claim_name, "patient_date_of_birth": p["date_of_birth"], "patient_address": addr_text(p["address"]),
             "member_id": claim_mid, "group_number": group, "insured_name": p["full_name"], "relationship_to_insured": "self",
             "provider_name": hosp, "provider_id": prov_id, "admission_date": iso(adm), "discharge_date": iso(dis),
             "diagnosis_codes": claim_dx, "services": claim_svcs, "total_charges": claim_total, "currency": cur,
             "signature_date": iso(case_date - dt.timedelta(days=r.randint(0, 5)))}
    if sc == "missing_field":
        claim["group_number"] = None
        cb.note("missing_field", "missing", concept="group_number", slot="claim_form")
    hw = r.random() < 0.45
    cb.add("claim_form", "claim_form", claim, style_for(fk, country, layouts, handwriting=hw, _insurer=insurer),
           ["form", "table"] + (["handwriting"] if hw else []))
    inv_dob = p["date_of_birth"]
    if sc == "dob_mismatch":
        d0 = dt.date.fromisoformat(p["date_of_birth"])
        inv_dob = iso(d0.replace(day=min(28, d0.day + r.randint(1, 3))) if d0.day < 26 else d0.replace(day=d0.day - 2))
        cb.note("dob_mismatch", "mismatch", concept="patient_dob", slot="medical_invoice")
    paid = R2(total * r.choice([0, 0.5, 0.8, 0.9]))
    minv = {"invoice_number": f"HB{r.randint(1000000, 9999999)}", "invoice_date": iso(dis + dt.timedelta(days=r.randint(1, 5))),
            "provider_name": hosp, "provider_address": hosp_addr, "provider_id": prov_id, "patient_name": p["full_name"],
            "patient_date_of_birth": inv_dob, "member_id": member_id, "admission_date": iso(adm), "discharge_date": iso(dis),
            "line_items": svcs, "total_charges": total, "amount_due": R2(total - paid), "currency": cur}
    cb.add("medical_invoice", "medical_invoice", minv, style_for(fk, country, layouts), ["table"] + (["multi_page"] if len(svcs) > 20 else []))
    sum_dis = dis
    if sc == "discharge_date_mismatch":
        sum_dis = dis + dt.timedelta(days=1)
        cb.note("discharge_date_mismatch", "mismatch", concept="discharge_date", slot="discharge_summary")
    meds = [{"name": n, "strength": s_, "instructions": ins} for n, s_, ins, _ in r.sample(DRUGS, r.randint(1, 3))]
    physician = f"Dr {fk.person(country)['first_name']} {r.choice(['Hale', 'Moreno', 'Achebe', 'Lindgren', 'Raman', 'Okoye'])}"
    mrn = f"MRN{r.randint(1000000, 9999999)}"
    summ = {"hospital_name": hosp, "patient_name": p["full_name"], "patient_date_of_birth": p["date_of_birth"],
            "medical_record_number": mrn, "admission_date": iso(adm), "discharge_date": iso(sum_dis),
            "attending_physician": physician, "primary_diagnosis_code": dx[0][0], "primary_diagnosis": dx[0][1],
            "secondary_diagnosis_codes": [c for c, _ in dx[1:]],
            "procedures": [s["description"] for s in svcs if s["service_code"] in ("SVC-4120", "SVC-6001", "SVC-2045")],
            "discharge_medications": meds,
            "follow_up": r.choice(["Review with general practitioner in 7 days.", "Outpatient clinic review in 2 weeks; repeat bloods before visit.",
                                   "Return if symptoms worsen; follow-up call in 48 hours."])}
    course = ("The patient was admitted for assessment and treatment. Observations were stable during the stay and the patient "
              "responded to treatment as expected. The patient and family were given written advice before discharge. "
              "(Synthetic clinical narrative for testing only.)")
    cb.add("discharge_summary", "discharge_summary", summ, style_for(fk, country, layouts, _course=course), ["prose", "table"])
    if r.random() < 0.6:
        res = []
        for name, unit, (lo, hi), (rl, rh) in r.sample(LAB_PANEL, r.randint(4, 9)):
            v = round(r.uniform(lo, hi), 1)
            res.append({"test_name": name, "value": v, "unit": unit, "reference_range": f"{rl:g} - {rh:g}",
                        "flag": "H" if v > rh else ("L" if v < rl else None)})
        cb.add("lab_report", "lab_report",
               {"lab_name": r.choice(["Meridian Pathology Lab", "Specimen Diagnostics", "Harbourline Laboratory Services"]),
                "patient_name": p["full_name"], "patient_date_of_birth": p["date_of_birth"], "medical_record_number": mrn,
                "collection_date": iso(adm), "report_date": iso(adm + dt.timedelta(days=1)), "ordering_physician": physician,
                "results": res}, style_for(fk, country, layouts), ["table"])
    if r.random() < 0.5:
        hw = r.random() < 0.6
        rx = [{"name": n, "strength": s_, "instructions": ins, "quantity": q} for n, s_, ins, q in r.sample(DRUGS, r.randint(1, 2))]
        cb.add("prescription", "prescription",
               {"clinic_name": hosp, "prescriber_name": physician, "prescriber_id": f"PRV-{r.randint(100000, 999999)}",
                "patient_name": p["full_name"], "patient_date_of_birth": p["date_of_birth"], "prescription_date": iso(dis),
                "medications": rx, "refills": r.choice([0, 0, 1, 2])},
               style_for(fk, country, layouts, handwriting=hw), ["form"] + (["handwriting"] if hw else []))
    if sc == "missing_slot":
        cb.drop_slot("discharge_summary")
        cb.note("missing_slot", "incomplete", slot="discharge_summary")
    if sc == "unknown_doc":
        cb.note("unknown_doc", "unknown_document")
    cb.scenario_name = sc
    cb.country = country
    return cb


# =========================================================================== export shipment (freight forwarding)
FF_SCENARIOS = ["clean", "clean", "clean", "weight_mismatch", "package_count_mismatch", "consignee_mismatch", "hs_code_mismatch",
                "invoice_ref_typo", "container_mismatch", "missing_slot", "missing_field", "unknown_doc", "origin_mismatch"]


def gen_export(fk: Fake, case_id, case_date, layouts, scenario=None) -> CaseBuilder:
    r = fk.r
    cb = CaseBuilder(fk, case_id, case_date, layouts)
    sc = scenario or r.choice(FF_SCENARIOS)
    exp_c = r.choice(["IN", "SG", "AE", "DE", "GB"])
    cons_c = r.choice([c for c in ["US", "GB", "DE", "AE", "SG"] if c != exp_c])
    exporter = fk.company("trade", exp_c)
    consignee = fk.company("trade", cons_c)
    notify = fk.company("freight", cons_c)
    mode = "air" if r.random() < 0.35 else "sea"
    cur = r.choice(["USD", "USD", "EUR"])
    inv_date = case_date - dt.timedelta(days=r.randint(5, 25))
    goods = r.sample(GOODS, r.randint(1, 5))
    lines, pl_lines = [], []
    tot_pk = 0
    net = gross = 0.0
    for desc, hs, (lo, hi), kg in [(g[1], g[0], g[2], g[3]) for g in goods]:
        q = r.choice([50, 100, 120, 200, 240, 500, 1000, 1200])
        up = fk.money(lo, hi)
        pk = max(1, q // r.choice([10, 20, 24, 50]))
        nw = round(q * kg, 2)
        gw = round(nw * 1.08 + pk * 0.6, 2)
        lines.append({"description": desc, "hs_code": hs, "quantity": q, "unit": "PCS", "unit_price": up, "amount": R2(q * up)})
        pl_lines.append({"description": desc, "hs_code": hs, "quantity": q, "packages": pk, "net_weight_kg": nw, "gross_weight_kg": gw})
        tot_pk += pk
        net += nw
        gross += gw
    net, gross = round(net, 2), round(gross, 2)
    pol = r.choice([p for p in PORTS if p[2] == exp_c] or PORTS)
    pod = r.choice([p for p in PORTS if p[2] == cons_c] or PORTS)
    if mode == "air":
        a1, a2 = r.sample(AIRPORTS, 2)
        pol_s, pod_s = f"{a1[1]} ({a1[0]})", f"{a2[1]} ({a2[0]})"
    else:
        pol_s, pod_s = f"{pol[1]} ({pol[0]})", f"{pod[1]} ({pod[0]})"
    origin = COUNTRIES[exp_c]["name"]
    ci = {"invoice_number": f"EXP/{inv_date.year}/{r.randint(1000, 9999)}", "invoice_date": iso(inv_date),
          "exporter_name": exporter["name"], "exporter_address": addr_text(exporter["address"]), "exporter_tax_id": exporter["tax_id"],
          "consignee_name": consignee["name"], "consignee_address": addr_text(consignee["address"]), "country_of_origin": origin,
          "incoterm": r.choice(INCOTERMS), "port_of_loading": pol_s, "port_of_discharge": pod_s, "currency": cur,
          "line_items": lines, "total_amount": R2(sum(l["amount"] for l in lines)), "total_packages": tot_pk,
          "net_weight_kg": net, "gross_weight_kg": gross}
    cb.add("commercial_invoice", "commercial_invoice", ci, style_for(fk, exp_c, layouts), ["table", "form"])
    containers = [fk.container_no() for _ in range(1 if gross < 12000 else 2)] if mode == "sea" else []
    pl_containers = list(containers)
    if sc == "container_mismatch" and mode == "sea":
        c0 = pl_containers[0]
        pl_containers[0] = c0[:4] + f"{(int(c0[4:10]) + 7) % 1000000:06d}" + c0[10]
        cb.note("container_mismatch", "mismatch", concept="containers", slot="packing_list")
    elif sc == "container_mismatch":
        sc = "weight_mismatch"
    pl_gross = gross
    pl_lines2 = copy.deepcopy(pl_lines)
    if sc == "weight_mismatch":
        pl_gross = round(gross + r.choice([-1, 1]) * round(gross * r.uniform(0.03, 0.12), 2), 2)
        pl_lines2[-1]["gross_weight_kg"] = round(pl_lines2[-1]["gross_weight_kg"] + (pl_gross - gross), 2)
        cb.note("weight_mismatch", "mismatch", concept="gross_weight", slot="packing_list")
    pl_pk = tot_pk
    if sc == "package_count_mismatch":
        pl_pk = tot_pk + r.choice([-2, -1, 1, 3])
        pl_lines2[0]["packages"] = pl_lines2[0]["packages"] + (pl_pk - tot_pk)
        cb.note("package_count_mismatch", "mismatch", concept="total_packages", slot="packing_list")
    if sc == "hs_code_mismatch":
        k = r.randrange(len(pl_lines2))
        pl_lines2[k]["hs_code"] = pl_lines2[k]["hs_code"][:4] + f"{(int(pl_lines2[k]['hs_code'][4:]) + 10) % 100:02d}"
        cb.note("hs_code_mismatch", "mismatch", concept="items", slot="packing_list", row=pl_lines2[k]["description"])
    pl = {"packing_list_number": f"PL-{r.randint(10000, 99999)}", "date": iso(inv_date), "invoice_reference": ci["invoice_number"],
          "exporter_name": exporter["name"], "consignee_name": consignee["name"], "line_items": pl_lines2, "total_packages": pl_pk,
          "total_net_weight_kg": net, "total_gross_weight_kg": pl_gross, "total_volume_cbm": round(gross / r.uniform(180, 320), 3),
          "container_numbers": pl_containers}
    if sc == "invoice_ref_typo":
        pl["invoice_reference"] = ci["invoice_number"][:-1] + str((int(ci["invoice_number"][-1]) + 1) % 10)
        cb.note("invoice_ref_typo", "mismatch", concept="invoice_number", slot="packing_list")
    if sc == "missing_field":
        pl["invoice_reference"] = None
        cb.note("missing_field", "missing", concept="invoice_number", slot="packing_list")
    cb.add("packing_list", "packing_list", pl, style_for(fk, exp_c, layouts, _exporter_addr=addr_text(exporter["address"])), ["table"])
    cons_name, cons_addr = consignee["name"], addr_text(consignee["address"])
    if sc == "consignee_mismatch":
        other = fk.company("trade", cons_c)
        cons_name, cons_addr = other["name"], addr_text(other["address"])
        cb.note("consignee_mismatch", "mismatch", concept="consignee_name", slot="transport_document")
    ship = inv_date + dt.timedelta(days=r.randint(2, 9))
    desc_goods = "; ".join(f"{l['quantity']} PCS {l['description'].upper()} HS {l['hs_code']}" for l in lines)
    if mode == "sea":
        bl = {"bl_number": f"{r.choice(['UTOL', 'SPCL', 'MRDM'])}{r.randint(100000000, 999999999)}", "shipper_name": exporter["name"],
              "shipper_address": addr_text(exporter["address"]), "consignee_name": cons_name, "consignee_address": cons_addr,
              "notify_party": notify["name"], "carrier_name": r.choice(CARRIERS_SEA),
              "vessel_name": r.choice(["MV SPECIMEN STAR", "MV UTOPIA BAY", "MV MERIDIAN DAWN", "MV HARBOUR LIGHT"]),
              "voyage_number": f"{r.randint(100, 999)}{r.choice('EWNS')}", "port_of_loading": pol_s, "port_of_discharge": pod_s,
              "container_numbers": containers, "seal_numbers": [f"SL{r.randint(1000000, 9999999)}" for _ in containers],
              "description_of_goods": desc_goods, "total_packages": tot_pk, "gross_weight_kg": gross,
              "measurement_cbm": pl["total_volume_cbm"], "freight_terms": r.choice(["PREPAID", "COLLECT"]),
              "shipped_on_board_date": iso(ship), "date_of_issue": iso(ship), "number_of_originals": 3}
        cb.add("transport_document", "bill_of_lading", bl, style_for(fk, exp_c, layouts), ["form"])
    else:
        carrier, pre = r.choice(CARRIERS_AIR)
        chg = round(max(gross, gross * r.uniform(1.0, 1.4)), 1)
        awb = {"awb_number": fk.awb_no(pre), "shipper_name": exporter["name"], "shipper_address": addr_text(exporter["address"]),
               "consignee_name": cons_name, "consignee_address": cons_addr, "issuing_carrier": carrier,
               "airport_of_departure": pol_s, "airport_of_destination": pod_s, "flight_number": f"VA{r.randint(100, 999)}",
               "flight_date": iso(ship), "total_pieces": tot_pk, "gross_weight_kg": round(gross, 1), "chargeable_weight_kg": chg,
               "nature_of_goods": ", ".join(l["description"] for l in lines), "date_of_issue": iso(ship - dt.timedelta(days=1))}
        cb.add("transport_document", "air_waybill", awb, style_for(fk, exp_c, layouts), ["form"])
    if r.random() < 0.65 or sc == "origin_mismatch":
        coo_origin = origin
        if sc == "origin_mismatch":
            coo_origin = r.choice([COUNTRIES[c]["name"] for c in COUNTRIES if c != exp_c])
            cb.note("origin_mismatch", "mismatch", concept="country_of_origin", slot="certificate_of_origin")
        coo = {"certificate_number": f"COO-{r.randint(100000, 999999)}", "exporter_name": exporter["name"],
               "exporter_address": addr_text(exporter["address"]), "consignee_name": consignee["name"],
               "consignee_address": addr_text(consignee["address"]), "country_of_origin": coo_origin,
               "transport_details": f"By {'sea' if mode == 'sea' else 'air'} from {pol_s} to {pod_s}",
               "invoice_reference": ci["invoice_number"],
               "goods": [{"description": l["description"], "hs_code": l["hs_code"], "quantity": l["quantity"]} for l in lines],
               "issuing_body": f"{r.choice(['Utopia', 'Meridian', 'Harbour City'])} Chamber of Commerce (fictional)",
               "date_of_issue": iso(inv_date + dt.timedelta(days=1))}
        cb.add("certificate_of_origin", "certificate_of_origin", coo, style_for(fk, exp_c, layouts), ["table", "form"])
    if sc == "missing_slot":
        cb.drop_slot("packing_list")
        cb.note("missing_slot", "incomplete", slot="packing_list")
    if sc == "unknown_doc":
        cb.note("unknown_doc", "unknown_document")
    cb.scenario_name = sc
    cb.country = exp_c
    cb.mode = mode
    return cb


# =========================================================================== loan application (financial)
FIN_SCENARIOS = ["clean", "clean", "clean", "employer_name_variant", "income_overstated", "salary_not_in_statement",
                 "start_date_mismatch", "account_mismatch", "name_typo", "missing_slot", "missing_field", "unknown_doc", "currency_mismatch"]


def gen_loan(fk: Fake, case_id, case_date, layouts, scenario=None) -> CaseBuilder:
    r = fk.r
    cb = CaseBuilder(fk, case_id, case_date, layouts)
    sc = scenario or r.choice(FIN_SCENARIOS)
    country = r.choice(["GB", "US", "DE", "IN", "SG", "AE"])
    cur = COUNTRIES[country]["cur"]
    p = fk.person(country)
    emp = fk.company("employer", country)
    title = r.choice(JOB_TITLES)
    start = case_date - dt.timedelta(days=r.randint(400, 3500))
    scale = {"GBP": 1, "USD": 1.3, "EUR": 1.15, "INR": 25, "SGD": 1.7, "AED": 4.6}[cur]
    annual = round(r.randint(26, 95) * 1000 * scale, -2)
    monthly_gross = R2(annual / 12)
    # payslips for the last 1..3 months
    n_slips = r.randint(1, 3)
    slips = []
    ytd = 0.0
    for k in range(n_slips, 0, -1):
        m_end = (case_date.replace(day=1) - dt.timedelta(days=1))
        for _ in range(k - 1):
            m_end = m_end.replace(day=1) - dt.timedelta(days=1)
        m_start = m_end.replace(day=1)
        pay_date = m_end.replace(day=28)
        earn = [{"description": "Basic salary", "amount": monthly_gross}]
        if r.random() < 0.3:
            earn.append({"description": "Overtime", "amount": fk.money(50, 400) * scale})
            earn[-1]["amount"] = R2(earn[-1]["amount"])
        gross = R2(sum(e["amount"] for e in earn))
        ded = [{"description": "Income tax", "amount": R2(gross * r.uniform(0.12, 0.22))},
               {"description": "Social insurance", "amount": R2(gross * r.uniform(0.04, 0.09))},
               {"description": "Pension", "amount": R2(gross * 0.05)}]
        tded = R2(sum(d["amount"] for d in ded))
        ytd = R2(ytd + gross) if ytd else R2(gross * m_end.month)
        slips.append({"employer_name": emp["name"], "employer_address": addr_text(emp["address"]), "employee_name": p["full_name"],
                      "employee_id": f"E{r.randint(10000, 99999)}", "pay_period_start": iso(m_start), "pay_period_end": iso(m_end),
                      "pay_date": iso(pay_date), "currency": cur, "earnings": earn, "deductions": ded, "gross_pay": gross,
                      "total_deductions": tded, "net_pay": R2(gross - tded), "ytd_gross": ytd})
    emp_id = slips[0]["employee_id"]
    for s_ in slips:
        s_["employee_id"] = emp_id
    if sc == "employer_name_variant":
        slips[-1]["employer_name"] = slips[-1]["employer_name"].upper()
        cb.note("employer_name_variant", "match", concept="employer_name", slot="payslip")
    if sc == "name_typo":
        slips[0]["employee_name"] = swap_letter(fk, p["full_name"])
        cb.note("name_typo", "mismatch", concept="applicant_name", slot="payslip")
    if sc == "currency_mismatch":
        other = "USD" if cur != "USD" else "EUR"
        slips[-1]["currency"] = other
        cb.note("currency_mismatch", "not_comparable", concept="monthly_income", slot="payslip")
    for s_ in slips:
        cb.add("payslip", "payslip", s_, style_for(fk, country, layouts), ["table"])
    # bank statement covering the payslip months
    st_end = case_date - dt.timedelta(days=r.randint(1, 6))
    st_start = dt.date.fromisoformat(slips[0]["pay_period_start"])
    acct_addr = p["address"]
    bs = gen_bank_statement(fk, p, r.choice(BANKS), st_start, st_end, cur, salary=None, employer=emp["name"])
    # put the salary credits in
    for s_ in slips:
        if sc == "salary_not_in_statement" and s_ is slips[-1]:
            continue
        bs["transactions"].append({"date": s_["pay_date"], "description": f"SALARY {emp['name'].upper()[:22]}", "debit": None,
                                   "credit": s_["net_pay"], "balance": None})
    bs["transactions"].sort(key=lambda t: t["date"])
    bal = bs["opening_balance"]
    for t in bs["transactions"]:
        bal = R2(bal + (t["credit"] or 0) - (t["debit"] or 0))
        t["balance"] = bal
    bs["closing_balance"] = bal
    bs["total_credits"] = R2(sum(t["credit"] or 0 for t in bs["transactions"]))
    bs["total_debits"] = R2(sum(t["debit"] or 0 for t in bs["transactions"]))
    if sc == "salary_not_in_statement":
        cb.note("salary_not_in_statement", "rule_fail", rule="net_pay_credited")
    tags = ["table"] + (["multi_page"] if len(bs["transactions"]) > 22 else [])
    cb.add("bank_statement", "bank_statement", bs, style_for(fk, country, layouts), tags)
    letter_start = start
    if sc == "start_date_mismatch":
        letter_start = start.replace(year=start.year - 1)
        cb.note("start_date_mismatch", "mismatch", concept="employment_start_date", slot="employment_letter")
    signer = fk.person(country)
    hw = r.random() < 0.5
    letter = {"employer_name": emp["name"], "employer_address": addr_text(emp["address"]),
              "letter_date": iso(case_date - dt.timedelta(days=r.randint(3, 20))), "employee_name": p["full_name"], "job_title": title,
              "employment_start_date": iso(letter_start), "employment_type": r.choice(["permanent full-time", "permanent part-time", "fixed-term"]),
              "annual_salary": annual, "currency": cur, "signatory_name": signer["full_name"],
              "signatory_title": r.choice(["HR Manager", "Head of People", "Payroll Officer"])}
    cb.add("employment_letter", "employment_letter", letter, style_for(fk, country, layouts, handwriting=hw), ["prose"])
    app_income = monthly_gross
    if sc == "income_overstated":
        app_income = round(monthly_gross * r.uniform(1.25, 1.6), -1)
        cb.note("income_overstated", "mismatch", concept="monthly_income", slot="loan_application")
    app_acct = bs["account_number"]
    if sc == "account_mismatch":
        app_acct = fk.iban()
        cb.note("account_mismatch", "mismatch", concept="account_number", slot="loan_application")
    hw = r.random() < 0.5
    app = {"application_date": iso(case_date), "applicant_name": p["full_name"], "date_of_birth": p["date_of_birth"],
           "address": addr_text(acct_addr), "phone": p["phone"], "email": p["email"], "employer_name": emp["name"], "job_title": title,
           "employment_start_date": iso(start), "monthly_gross_income": app_income,
           "loan_amount": round(r.randint(2, 40) * 1000 * scale, -2), "loan_term_months": r.choice([12, 24, 36, 48, 60]),
           "loan_purpose": r.choice(["Car purchase", "Home improvements", "Debt consolidation", "Wedding", "Education"]),
           "bank_account_number": app_acct, "currency": cur}
    if sc == "missing_field":
        app["employer_name"] = None
        cb.note("missing_field", "missing", concept="employer_name", slot="loan_application")
    cb.add("loan_application", "loan_application", app, style_for(fk, country, layouts, handwriting=hw, _bank=bs["bank_name"]),
           ["form"] + (["handwriting"] if hw else []))
    if r.random() < 0.4:
        yr = case_date.year - 1
        gross_y = R2(annual * r.uniform(0.92, 1.0))
        cb.add("tax_summary", "tax_summary",
               {"tax_year": str(yr) if country != "GB" else f"{yr - 1}-{str(yr)[2:]}", "employer_name": emp["name"],
                "employer_tax_id": emp["tax_id"], "employee_name": p["full_name"],
                "employee_tax_reference": f"TR-{r.randint(1000000, 9999999)}", "total_gross_pay": gross_y,
                "total_tax_withheld": R2(gross_y * 0.17), "total_social_contributions": R2(gross_y * 0.06), "currency": cur},
               style_for(fk, country, layouts), [])
    if r.random() < 0.4:
        kind = r.choice(["id_card", "passport"])
        cb.add("identity", kind, gen_identity(fk, p, case_date, kind), style_for(fk, country, layouts), ["card"])
    if sc == "missing_slot":
        cb.drop_slot("employment_letter")
        cb.note("missing_slot", "incomplete", slot="employment_letter")
    if sc == "unknown_doc":
        cb.note("unknown_doc", "unknown_document")
    cb.scenario_name = sc
    cb.country = country
    return cb


GENERATORS = {"kyc_onboarding": gen_kyc, "supplier_payment": gen_supplier_payment, "medical_claim": gen_medical,
              "export_shipment": gen_export, "loan_application": gen_loan}


# =========================================================================== unknown documents
def gen_unknown(fk: Fake, kind: str, layouts):
    r = fk.r
    country = r.choice(["GB", "US", "DE", "IN", "SG"])
    cur = COUNTRIES[country]["cur"]
    st = style_for(fk, country, layouts)
    if kind == "quotation":
        sup, buy = fk.company("supply", country), fk.company("employer", country)
        lines = []
        for desc, (lo, hi), unit in r.sample(SUPPLY_ITEMS, r.randint(2, 6)):
            q = r.choice([5, 10, 20, 50])
            up = fk.money(lo, hi)
            lines.append({"description": desc, "quantity": q, "unit_price": up, "amount": R2(q * up)})
        sub = R2(sum(l["amount"] for l in lines))
        d = {"invoice_number": f"QT-{r.randint(1000, 9999)}", "invoice_date": iso(dt.date(2026, r.randint(1, 11), r.randint(1, 28))),
             "due_date": None, "po_reference": None, "supplier_name": sup["name"], "supplier_address": addr_text(sup["address"]),
             "supplier_tax_id": sup["tax_id"], "buyer_name": buy["name"], "buyer_address": addr_text(buy["address"]), "currency": cur,
             "line_items": lines, "subtotal": sub, "tax_amount": R2(sub * 0.1), "total": R2(sub * 1.1), "bank_iban": None,
             "payment_terms": "Quotation valid for 30 days"}
        return d, st
    if kind == "proforma_invoice":
        cb = gen_export(fk, "tmp", dt.date(2026, r.randint(2, 11), r.randint(1, 28)), layouts, scenario="clean")
        return cb.docs[0]["data"], st
    p = fk.person(country)
    co = fk.company(r.choice(["employer", "supply"]), country)
    date = fk.date_between(dt.date(2026, 1, 1), dt.date(2026, 11, 30)).strftime("%d %B %Y")
    filler = [
        "Thank you for the opportunity to work together this quarter. The team has reviewed the points raised at our last meeting "
        "and summarised the agreed next steps below.",
        "Planning for the next period will start in the first week of the month. Each team lead will share a short update on "
        "staffing, open risks and any help they need from other departments.",
        "Please treat this document as an internal working note. It contains no figures that need approval and is shared for "
        "information only.",
    ]
    if kind == "cover_letter":
        return {"company": co["name"], "date": date, "to": p["full_name"], "paras": r.sample(filler, 2) + ["Kind regards,", co["name"]]}, st
    if kind == "meeting_minutes":
        att = ", ".join(fk.person(country)["full_name"] for _ in range(4))
        return {"title": r.choice(["Operations weekly", "Quarterly planning", "Safety committee"]), "date": date, "attendees": att,
                "paras": ["1. Actions from last meeting were reviewed and closed.", *r.sample(filler, 2),
                          "2. Next meeting in two weeks."]}, st
    if kind == "internal_memo":
        return {"to": "All staff", "from": p["full_name"], "date": date,
                "subject": r.choice(["Office move", "Holiday rota", "New expense tool"]), "paras": r.sample(filler, 3)}, st
    dishes = [("Tomato and basil soup", "6.50"), ("Grilled halloumi salad", "9.00"), ("Mushroom risotto", "13.50"),
              ("Fish of the day", "17.00"), ("Lemon tart", "6.00"), ("Seasonal fruit", "5.00"), ("Spiced lentil stew", "11.00")]
    return {"name": f"The {r.choice(['Copper', 'Willow', 'Harbour', 'Lantern'])} Kitchen",
            "sections": [("Starters", dishes[:2]), ("Mains", dishes[2:4] + [dishes[6]]), ("Desserts", dishes[4:6])]}, st
