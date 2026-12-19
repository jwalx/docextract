"""Deterministic fake data for the DocExtract synthetic test set.

Everything here is invented. People, companies, banks, insurers, hospitals and
carriers are fictional; identity documents use ICAO's specimen state "UTO"
(Utopia); phone numbers use ranges reserved for fiction; e-mail domains are the
reserved example.* domains. No value is taken from a real person's record.
"""
from __future__ import annotations

import datetime as dt
import random
import string

FIRST = [
    "Amara", "Bilal", "Chen", "Daniela", "Emeka", "Farah", "Goran", "Hana", "Ishaan", "Jana",
    "Kofi", "Leila", "Mateo", "Nadia", "Oskar", "Priya", "Quentin", "Rosa", "Samir", "Tamsin",
    "Ugo", "Vera", "Wei", "Ximena", "Yusuf", "Zofia", "Aditya", "Beatriz", "Callum", "Dalia",
    "Elif", "Felix", "Grace", "Hugo", "Ines", "Jonas", "Kavya", "Liam", "Mei", "Nikhil",
    "Olivia", "Pavel", "Rania", "Sven", "Tariq", "Uma", "Viktor", "Wanjiru", "Yara", "Zain",
]
MIDDLE = ["Anne", "James", "Kumar", "Maria", "Lee", "Rose", "Ali", "Jean", "Paul", "Devi", ""]
LAST = [
    "Abernathy", "Bergström", "Castellano", "Dubois", "Eze", "Fernandes", "Gallagher", "Hosseini",
    "Iyer", "Jovanović", "Kowalczyk", "Lindqvist", "Moreau", "Nakamura", "Okafor", "Petrov",
    "Quinlan", "Rahman", "Santos", "Thorne", "Underwood", "Varga", "Whitfield", "Xu", "Yamada",
    "Zielinski", "Agarwal", "Brennan", "Coulibaly", "Deshpande", "Eriksen", "Fitzgerald",
    "Garibaldi", "Halvorsen", "Ivanova", "Jaramillo", "Kapoor", "Lambert", "Mensah", "Novak",
    "Oyelaran", "Pellegrini", "Rossi", "Sandoval", "Tanaka", "Ueda", "Valdivia", "Wojcik",
]
ASCII_FOLD = str.maketrans("öäåøéèëçćčšžńñóúíý", "oaaoeeecccsznnouiy")

STREETS = [
    "Juniper Lane", "Harbour View Road", "Old Mill Street", "Cedar Crescent", "Orchard Way",
    "Kingfisher Drive", "Station Approach", "Maple Avenue", "Riverside Walk", "Granary Row",
    "Lighthouse Close", "Willow Terrace", "Foundry Street", "Meadowbank Road", "Copperfield Place",
    "Lantern Court", "Quarry Hill", "Thistle Gardens", "Sycamore Grove", "Beacon Parade",
]
STREET_ABBR = {"Road": "Rd", "Street": "St", "Avenue": "Ave", "Drive": "Dr", "Lane": "Ln",
               "Place": "Pl", "Terrace": "Tce", "Crescent": "Cres", "Court": "Ct"}

# (country code, country name, city list, postcode maker, currency, date style, phone maker)
def _uk_pc(r):
    return f"{r.choice(['ZX', 'QX', 'XY'])}{r.randint(1, 9)} {r.randint(1, 9)}{r.choice('ABDEFGHJLNPQRSTUWXYZ')}{r.choice('ABDEFGHJLNPQRSTUWXYZ')}"
def _us_pc(r):
    return f"{r.randint(10000, 99999)}"
def _de_pc(r):
    return f"{r.randint(10000, 99999)}"
def _in_pc(r):
    return f"{r.randint(110000, 859999)}"
def _sg_pc(r):
    return f"{r.randint(100000, 829999)}"
def _ae_pc(r):
    return f"PO Box {r.randint(1000, 99999)}"

COUNTRIES = {
    "GB": dict(name="United Kingdom", cities=["Leeds", "Bristol", "Glasgow", "Norwich", "Cardiff"], pc=_uk_pc,
               cur="GBP", date="dmy", phone=lambda r: f"+44 7700 900{r.randint(100, 999)}"),
    "US": dict(name="United States", cities=["Columbus, OH", "Tucson, AZ", "Raleigh, NC", "Boise, ID", "Omaha, NE"],
               pc=_us_pc, cur="USD", date="mdy", phone=lambda r: f"+1 {r.choice(['202', '312', '614', '919'])}-555-01{r.randint(10, 99)}"),
    "DE": dict(name="Germany", cities=["Bremen", "Leipzig", "Kassel", "Freiburg", "Mainz"], pc=_de_pc,
               cur="EUR", date="dmy_dot", phone=lambda r: f"+49 30 {r.randint(1000, 9999)} 0{r.randint(100, 999)}"),
    "IN": dict(name="India", cities=["Pune", "Kochi", "Jaipur", "Indore", "Coimbatore"], pc=_in_pc,
               cur="INR", date="dmy", phone=lambda r: f"+91 98{r.randint(10, 99)} 0{r.randint(10000, 99999)}"),
    "SG": dict(name="Singapore", cities=["Singapore"], pc=_sg_pc, cur="SGD", date="dmy",
               phone=lambda r: f"+65 6{r.randint(100, 999)} {r.randint(1000, 9999)}"),
    "AE": dict(name="United Arab Emirates", cities=["Dubai", "Sharjah", "Abu Dhabi"], pc=_ae_pc,
               cur="AED", date="dmy", phone=lambda r: f"+971 4 {r.randint(100, 999)} {r.randint(1000, 9999)}"),
}

COMPANY_A = ["Northwind", "Bluecrest", "Silverline", "Ironbark", "Meridian", "Copperleaf", "Harborview",
             "Lumen", "Redwood", "Starling", "Ashgrove", "Kestrel", "Oakmont", "Pinecone", "Quayside",
             "Riverstone", "Saffron", "Tidewater", "Umber", "Vantage", "Windmill", "Zephyr"]
COMPANY_B = {
    "supply": ["Industrial Supplies", "Office Solutions", "Components", "Packaging", "Electrical Wholesale",
               "Hardware", "Lab Supplies", "Textiles"],
    "freight": ["Freight Services", "Logistics", "Shipping", "Cargo", "Global Forwarding", "Express Lines"],
    "trade": ["Trading", "Exports", "Imports", "Manufacturing", "Apparel", "Electronics", "Foods"],
    "employer": ["Analytics", "Engineering", "Retail Group", "Consulting", "Software", "Healthcare Services",
                 "Construction", "Hospitality"],
    "utility": ["Energy", "Power & Gas", "Water", "Broadband"],
}
SUFFIX = {"GB": ["Ltd", "Limited", "PLC"], "US": ["LLC", "Inc.", "Corp."], "DE": ["GmbH", "AG"],
          "IN": ["Pvt Ltd", "Private Limited"], "SG": ["Pte Ltd"], "AE": ["LLC", "FZE"]}
BANKS = ["Bank of Utopia", "Meridian Savings Bank", "First Specimen Bank", "Harbourline Bank",
         "Northgate Mutual Bank"]
INSURERS = ["Utopia Mutual Health", "Specimen Health Assurance", "Meridian Care Insurance", "Bluecrest Health Plan"]
HOSPITALS = ["St. Aurelia General Hospital", "Riverside Specimen Medical Centre", "Northgate Community Hospital",
             "Harbourview Clinic"]
CARRIERS_SEA = ["Utopia Ocean Lines", "Specimen Container Line", "Meridian Maritime"]
CARRIERS_AIR = [("Veridian Air Cargo", "999"), ("Specimen Airways Cargo", "998")]

PORTS = [("CNSHA", "Shanghai", "CN"), ("SGSIN", "Singapore", "SG"), ("NLRTM", "Rotterdam", "NL"),
         ("DEHAM", "Hamburg", "DE"), ("USLAX", "Los Angeles", "US"), ("INNSA", "Nhava Sheva", "IN"),
         ("AEJEA", "Jebel Ali", "AE"), ("GBFXT", "Felixstowe", "GB"), ("USNYC", "New York", "US")]
AIRPORTS = [("HKG", "Hong Kong"), ("FRA", "Frankfurt"), ("DXB", "Dubai"), ("LHR", "London Heathrow"),
            ("ORD", "Chicago O'Hare"), ("BOM", "Mumbai"), ("SIN", "Singapore Changi")]
INCOTERMS = ["EXW", "FCA", "FOB", "CFR", "CIF", "CPT", "CIP", "DAP", "DDP"]

# HS 6-digit headings (public WCO nomenclature) with a plausible goods description and unit price range
GOODS = [
    ("847130", "Laptop computers, 14 inch", (350, 900), 2.1),
    ("610910", "Cotton T-shirts, knitted", (2.5, 7), 0.2),
    ("940360", "Wooden office desks", (80, 260), 32.0),
    ("851713", "Smartphones, 128 GB", (120, 420), 0.3),
    ("392690", "Plastic storage crates", (3, 12), 1.1),
    ("870899", "Brake pad sets for vehicles", (14, 45), 1.8),
    ("090121", "Roasted coffee beans, 1 kg bag", (9, 22), 1.05),
    ("640399", "Leather ankle boots", (25, 70), 1.4),
    ("850440", "Power supply units, 650 W", (30, 95), 1.6),
    ("830140", "Steel padlocks", (2, 9), 0.25),
    ("690912", "Ceramic lab crucibles", (1.5, 6), 0.15),
    ("481920", "Folding cartons, corrugated", (0.3, 1.2), 0.12),
]
SUPPLY_ITEMS = [
    ("A4 copier paper, 80 gsm (box of 5 reams)", (18, 32), "box"), ("Nitrile gloves, size M (100)", (6, 14), "box"),
    ("Cable ties 300 mm (pack of 100)", (3, 8), "pack"), ("LED panel light 600x600", (22, 48), "each"),
    ("Safety helmet, white", (9, 21), "each"), ("Pallet wrap film 500 mm", (11, 19), "roll"),
    ("Hex bolts M10x50 (bag of 50)", (7, 15), "bag"), ("Printer toner, black", (35, 85), "each"),
    ("Hand sanitiser 5 L", (14, 29), "each"), ("Extension lead, 4-way", (8, 19), "each"),
    ("Hi-vis vest, size L", (3, 7), "each"), ("Label rolls 100x150 mm", (9, 17), "roll"),
]

ICD10 = [("J18.9", "Pneumonia, unspecified organism"), ("E11.9", "Type 2 diabetes mellitus without complications"),
         ("I10", "Essential (primary) hypertension"), ("K35.80", "Unspecified acute appendicitis"),
         ("N39.0", "Urinary tract infection, site not specified"), ("J45.909", "Unspecified asthma, uncomplicated"),
         ("S52.501A", "Unspecified fracture of the lower end of right radius, initial encounter"),
         ("R07.9", "Chest pain, unspecified"), ("A09", "Infectious gastroenteritis and colitis, unspecified")]
SERVICES = [("SVC-1001", "Emergency department visit", (180, 650)), ("SVC-1104", "Inpatient room and board, per day", (400, 1200)),
            ("SVC-2010", "Complete blood count", (25, 60)), ("SVC-2045", "Chest X-ray, two views", (90, 240)),
            ("SVC-3002", "Intravenous fluids administration", (60, 150)), ("SVC-3310", "Physician consultation", (120, 300)),
            ("SVC-4120", "CT scan, abdomen", (450, 1400)), ("SVC-5005", "Pharmacy dispensed medication", (15, 140)),
            ("SVC-6001", "Wrist cast application", (110, 260)), ("SVC-2201", "Urinalysis", (15, 45))]
DRUGS = [("Amoxicillin", "500 mg capsule", "1 capsule three times daily for 7 days", 21),
         ("Metformin", "500 mg tablet", "1 tablet twice daily with meals", 60),
         ("Amlodipine", "5 mg tablet", "1 tablet once daily", 30),
         ("Paracetamol", "500 mg tablet", "1-2 tablets every 6 hours as needed, max 8 per day", 32),
         ("Salbutamol", "100 mcg inhaler", "2 puffs as needed", 1),
         ("Nitrofurantoin", "100 mg capsule", "1 capsule twice daily for 5 days", 10),
         ("Ibuprofen", "400 mg tablet", "1 tablet three times daily after food", 21)]
LAB_PANEL = [("Haemoglobin", "g/dL", (11.5, 17.5), (13.0, 17.0)), ("White cell count", "x10^9/L", (3.0, 15.0), (4.0, 11.0)),
             ("Platelets", "x10^9/L", (120, 450), (150, 400)), ("Sodium", "mmol/L", (130, 148), (135, 145)),
             ("Potassium", "mmol/L", (3.2, 5.6), (3.5, 5.1)), ("Creatinine", "umol/L", (50, 140), (60, 110)),
             ("Glucose (fasting)", "mmol/L", (3.8, 11.0), (3.9, 5.6)), ("C-reactive protein", "mg/L", (0.5, 120), (0.0, 5.0)),
             ("HbA1c", "%", (4.8, 9.5), (4.0, 5.6))]
JOB_TITLES = ["Data Analyst", "Site Engineer", "Store Manager", "Senior Consultant", "Software Developer",
              "Nurse Practitioner", "Project Coordinator", "Chef de Partie", "Accounts Assistant"]


class Fake:
    def __init__(self, seed: int):
        self.r = random.Random(seed)

    # ---------- people ----------
    def person(self, country: str | None = None) -> dict:
        r = self.r
        c = country or r.choice(list(COUNTRIES))
        first, last = r.choice(FIRST), r.choice(LAST)
        middle = r.choice(MIDDLE)
        dob = dt.date(1958, 1, 1) + dt.timedelta(days=r.randint(0, 365 * 44))
        return {
            "given_names": f"{first} {middle}".strip(), "first_name": first, "middle_name": middle or None,
            "surname": last, "full_name": f"{first} {middle + ' ' if middle else ''}{last}",
            "date_of_birth": dob.isoformat(), "sex": r.choice(["F", "M", "X"]),
            "address": self.address(c), "country": c, "phone": COUNTRIES[c]["phone"](r),
            "email": f"{first.lower().translate(ASCII_FOLD)}.{last.lower().translate(ASCII_FOLD)}{r.randint(1, 99)}@example.{r.choice(['com', 'org', 'net'])}",
        }

    def address(self, country: str) -> dict:
        r = self.r
        c = COUNTRIES[country]
        line2 = r.choice(["", "", "", f"Flat {r.randint(1, 40)}", f"Unit {r.randint(1, 20)}{r.choice('ABC')}"])
        return {"line1": f"{r.randint(1, 240)} {r.choice(STREETS)}", "line2": line2 or None,
                "city": r.choice(c["cities"]), "postcode": c["pc"](r), "country": c["name"]}

    def company(self, kind: str, country: str | None = None) -> dict:
        r = self.r
        c = country or r.choice(list(COUNTRIES))
        name = f"{r.choice(COMPANY_A)} {r.choice(COMPANY_B[kind])} {r.choice(SUFFIX[c])}"
        return {"name": name, "address": self.address(c), "country": c, "tax_id": self.tax_id(c),
                "phone": COUNTRIES[c]["phone"](r),
                "email": f"{r.choice(['accounts', 'sales', 'ops', 'info', 'billing'])}@{name.split()[0].lower()}.example.com"}

    def tax_id(self, country: str) -> str:
        r = self.r
        if country == "GB":
            return f"GB{r.randint(100, 999)} {r.randint(1000, 9999)} {r.randint(10, 99)}"
        if country == "US":
            return f"{r.randint(10, 99)}-{r.randint(1000000, 9999999)}"
        if country == "DE":
            return f"DE{r.randint(100000000, 999999999)}"
        if country == "IN":
            st = f"{r.randint(1, 37):02d}"
            pan = "".join(r.choice(string.ascii_uppercase) for _ in range(5)) + f"{r.randint(1000, 9999)}" + r.choice(string.ascii_uppercase)
            return f"{st}{pan}1Z{r.choice('0123456789')}"
        if country == "SG":
            return f"{r.randint(199000000, 202599999)}{r.choice(string.ascii_uppercase)}"
        return f"TRN {r.randint(100000000000000, 999999999999999)}"

    # ---------- identifiers ----------
    def doc_no(self, prefix: str, digits: int = 6) -> str:
        return f"{prefix}{self.r.randint(10 ** (digits - 1), 10 ** digits - 1)}"

    def iban(self) -> str:
        """IBAN with valid mod-97 check digits and a fictional bank code ('SPEC')."""
        r = self.r
        bban = "SPEC" + f"{r.randint(100000, 999999)}" + f"{r.randint(10000000, 99999999)}"
        rearr = bban + "GB00"
        num = "".join(str(int(ch, 36)) for ch in rearr)
        check = 98 - int(num) % 97
        return f"GB{check:02d}{bban}"

    def container_no(self) -> str:
        """ISO 6346 container number with a correct check digit; owner codes are fictional."""
        r = self.r
        owner = r.choice(["SPCU", "DXTU", "UTOU", "MRDU"])
        serial = f"{r.randint(0, 999999):06d}"
        vals = {}
        v = 10
        for ch in string.ascii_uppercase:
            if v % 11 == 0:
                v += 1
            vals[ch] = v
            v += 1
        total = sum((vals[ch] if ch.isalpha() else int(ch)) * (2 ** i) for i, ch in enumerate(owner + serial))
        cd = total % 11 % 10
        return f"{owner}{serial}{cd}"

    def awb_no(self, prefix: str) -> str:
        serial = self.r.randint(1000000, 9999999)
        return f"{prefix}-{serial}{serial % 7}"

    # ---------- dates and money ----------
    def date_between(self, a: dt.date, b: dt.date) -> dt.date:
        return a + dt.timedelta(days=self.r.randint(0, max(0, (b - a).days)))

    def money(self, lo: float, hi: float) -> float:
        return round(self.r.uniform(lo, hi), 2)


def mrz_check(s: str) -> str:
    w = [7, 3, 1]
    def val(ch):
        if ch.isdigit():
            return int(ch)
        if ch == "<":
            return 0
        return ord(ch) - 55
    return str(sum(val(ch) * w[i % 3] for i, ch in enumerate(s)) % 10)


def mrz_td3(doc_no: str, surname: str, given: str, nationality: str, dob: dt.date, sex: str, expiry: dt.date,
            personal_no: str = "") -> list[str]:
    """ICAO 9303 TD3 (passport) machine readable zone with correct check digits."""
    def clean(s):
        s = s.upper().translate(ASCII_FOLD).replace("-", "<").replace("'", "")
        return "".join(ch if ch.isalnum() else "<" for ch in s)
    name = (clean(surname) + "<<" + clean(given).replace(" ", "<"))[:39]
    l1 = ("P<UTO" + name).ljust(44, "<")[:44]
    dn = doc_no.ljust(9, "<")[:9]
    d1 = dob.strftime("%y%m%d")
    e1 = expiry.strftime("%y%m%d")
    pn = personal_no.ljust(14, "<")[:14]
    sx = sex if sex in "MF" else "<"
    body = dn + mrz_check(dn) + nationality + d1 + mrz_check(d1) + sx + e1 + mrz_check(e1) + pn + mrz_check(pn)
    composite = dn + mrz_check(dn) + d1 + mrz_check(d1) + e1 + mrz_check(e1) + pn + mrz_check(pn)
    l2 = body + mrz_check(composite)
    return [l1, l2]
