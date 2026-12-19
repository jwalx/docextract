"""Document type catalog and JSON Schemas for the five test workflows.

Schemas follow DocExtract's strict-JSON convention: every property is present
(required) and a value the document does not show is null.
"""
from __future__ import annotations


def S(desc, fmt=None):
    d = {"type": ["string", "null"], "description": desc}
    if fmt:
        d["format"] = fmt
    return d


def D(desc):
    return S(desc + " (ISO 8601 date, YYYY-MM-DD)", "date")


def N(desc):
    return {"type": ["number", "null"], "description": desc}


def I(desc):
    return {"type": ["integer", "null"], "description": desc}


def SL(desc):
    return {"type": "array", "items": {"type": "string"}, "description": desc}


def ARR(desc, **props):
    return {"type": "array", "description": desc, "items": obj(props)}


def obj(props):
    return {"type": "object", "properties": props, "required": list(props), "additionalProperties": False}


TYPES: dict[str, dict] = {}


def T(id, name, family, description, keywords, negative, confusable, key_fields, props):
    TYPES[id] = dict(id=id, name=name, family=family, description=description, keywords=keywords,
                     negative_keywords=negative, confusable_with=confusable, key_fields=key_fields,
                     schema={"$schema": "https://json-schema.org/draft/2020-12/schema",
                             "$id": f"https://docextract.local/schemas/{id}.json", "title": name, **obj(props)})


# ------------------------------------------------------------------ identity
T("id_card", "National identity card", "identity",
  "A government-style identity card showing the holder's name, date of birth, card number and validity dates. "
  "Card-sized, with a photo area. In this test set every card is a SPECIMEN of the fictional state of Utopia.",
  ["identity card", "ID card", "card no", "date of expiry", "nationality"], ["passport", "MRZ P<"],
  ["passport", "insurance_card"], ["document_number", "surname", "given_names", "date_of_birth", "date_of_expiry"],
  dict(document_number=S("Card number"), surname=S("Surname / family name"), given_names=S("Given names"),
       date_of_birth=D("Date of birth"), sex=S("Sex as printed: F, M or X"), nationality=S("Nationality as printed"),
       place_of_birth=S("Place of birth"), address=S("Holder's address as one line"),
       date_of_issue=D("Date of issue"), date_of_expiry=D("Date of expiry"), issuing_authority=S("Issuing authority")))

T("passport", "Passport data page", "identity",
  "The personal data page of a passport, with a machine readable zone (two lines starting P<). "
  "In this test set every passport is a SPECIMEN issued by the fictional state of Utopia (code UTO).",
  ["passport", "passport no", "P<UTO", "nationality", "authority"], ["identity card"], ["id_card"],
  ["passport_number", "surname", "given_names", "date_of_birth", "date_of_expiry"],
  dict(passport_number=S("Passport number"), surname=S("Surname"), given_names=S("Given names"),
       nationality=S("Nationality"), date_of_birth=D("Date of birth"), sex=S("F, M or X"),
       place_of_birth=S("Place of birth"), date_of_issue=D("Date of issue"), date_of_expiry=D("Date of expiry"),
       issuing_authority=S("Authority"), mrz_line1=S("First MRZ line, 44 characters"),
       mrz_line2=S("Second MRZ line, 44 characters")))

T("utility_bill", "Utility bill", "household",
  "A bill from an energy, water or broadband provider to a named customer at a service address, for a billing period. "
  "Used as proof of address.",
  ["account number", "billing period", "amount due", "meter", "kWh", "service address"], ["statement of account", "invoice to"],
  ["invoice", "bank_statement"], ["provider_name", "customer_name", "service_address", "bill_date", "amount_due"],
  dict(provider_name=S("Utility provider"), account_number=S("Customer account number"),
       customer_name=S("Customer name"), service_address=S("Service / supply address as one line"),
       bill_date=D("Bill date"), billing_period_start=D("Start of billing period"),
       billing_period_end=D("End of billing period"), due_date=D("Payment due date"),
       currency=S("ISO 4217 currency code"), amount_due=N("Total amount due"),
       charges=ARR("Itemised charges", description=S("Charge description"), amount=N("Amount"))))

T("bank_statement", "Bank statement", "banking",
  "A bank's statement of one account for a period: holder, account number, opening and closing balance and a table of "
  "dated transactions. Often several pages.",
  ["statement", "opening balance", "closing balance", "IBAN", "sort code", "transactions"], ["invoice", "amount due"],
  ["utility_bill", "payslip"], ["bank_name", "account_holder_name", "account_number", "statement_period_end", "closing_balance"],
  dict(bank_name=S("Bank"), account_holder_name=S("Account holder"), account_holder_address=S("Holder's address as one line"),
       account_number=S("Account number or IBAN"), currency=S("ISO 4217 currency code"),
       statement_period_start=D("Period start"), statement_period_end=D("Period end"),
       opening_balance=N("Opening balance"), closing_balance=N("Closing balance"),
       total_credits=N("Sum of money in"), total_debits=N("Sum of money out"),
       transactions=ARR("Transactions in printed order", date=D("Transaction date"), description=S("Description"),
                        debit=N("Money out, null if none"), credit=N("Money in, null if none"),
                        balance=N("Running balance, null if not printed"))))

# ------------------------------------------------------------------ procurement / logistics
_LI_PO = ARR("Order lines", line_no=I("Line number"), item_code=S("Item / SKU code"), description=S("Description"),
             quantity=N("Quantity ordered"), unit=S("Unit of measure"), unit_price=N("Unit price"), amount=N("Line total"))
T("purchase_order", "Purchase order", "procurement",
  "A buyer's request to a supplier to deliver goods at agreed prices. Issued by the buyer before an invoice. "
  "Not a quotation (from the supplier) and not an invoice (asks for payment).",
  ["purchase order", "PO number", "P.O.", "order date", "ship to", "deliver to"], ["tax invoice", "amount due", "quotation"],
  ["invoice", "delivery_note", "quotation"], ["po_number", "buyer_name", "supplier_name", "order_date", "line_items", "total"],
  dict(po_number=S("Purchase order number"), order_date=D("Order date"), buyer_name=S("Buyer"),
       buyer_address=S("Buyer address as one line"), supplier_name=S("Supplier"), supplier_address=S("Supplier address"),
       supplier_tax_id=S("Supplier VAT / tax id"), ship_to_address=S("Delivery address"), delivery_date=D("Requested delivery date"),
       payment_terms=S("Payment terms"), currency=S("ISO 4217 currency code"), line_items=_LI_PO,
       subtotal=N("Subtotal before tax"), tax_amount=N("Tax"), total=N("Order total")))

T("invoice", "Supplier invoice", "procurement",
  "A supplier's request for payment for goods or services delivered, with an invoice number, amounts, tax and payment details. "
  "Not a purchase order and not a quotation or pro forma.",
  ["invoice", "tax invoice", "invoice number", "amount due", "due date", "bank details"], ["purchase order", "quotation", "pro forma"],
  ["purchase_order", "quotation", "commercial_invoice", "medical_invoice"],
  ["invoice_number", "invoice_date", "supplier_name", "total"],
  dict(invoice_number=S("Invoice number"), invoice_date=D("Invoice date"), due_date=D("Due date"),
       po_reference=S("Customer purchase order reference"), supplier_name=S("Supplier"), supplier_address=S("Supplier address"),
       supplier_tax_id=S("Supplier VAT / tax id"), buyer_name=S("Customer"), buyer_address=S("Customer address"),
       currency=S("ISO 4217 currency code"),
       line_items=ARR("Invoice lines", description=S("Description"), quantity=N("Quantity"), unit_price=N("Unit price"),
                      amount=N("Line total")),
       subtotal=N("Subtotal"), tax_amount=N("Tax"), total=N("Invoice total"), bank_iban=S("IBAN for payment"),
       payment_terms=S("Payment terms")))

T("delivery_note", "Delivery note", "procurement",
  "A note that travels with goods from the supplier, listing what was shipped against an order; signed on receipt. "
  "Shows quantities, not prices.",
  ["delivery note", "dispatch note", "packing slip", "delivered", "received by"], ["invoice", "unit price"],
  ["purchase_order", "goods_received_note", "packing_list"], ["delivery_note_number", "delivery_date", "po_reference", "line_items"],
  dict(delivery_note_number=S("Delivery note number"), delivery_date=D("Delivery / dispatch date"), po_reference=S("PO reference"),
       supplier_name=S("Supplier"), recipient_name=S("Deliver-to company"), delivery_address=S("Delivery address"),
       carrier=S("Carrier"),
       line_items=ARR("Lines", item_code=S("Item code"), description=S("Description"), quantity_ordered=N("Ordered"),
                      quantity_delivered=N("Delivered"), unit=S("Unit")),
       total_packages=I("Number of packages"), received_by=S("Name of the person who signed for receipt")))

T("goods_received_note", "Goods received note", "procurement",
  "The buyer's own internal record of goods received into its warehouse against a purchase order, with accepted and rejected quantities.",
  ["goods received note", "GRN", "received into", "rejected", "warehouse"], ["invoice"], ["delivery_note"],
  ["grn_number", "received_date", "po_reference", "line_items"],
  dict(grn_number=S("GRN number"), received_date=D("Date received"), po_reference=S("PO reference"),
       delivery_note_reference=S("Supplier delivery note number"), supplier_name=S("Supplier"), warehouse=S("Warehouse / site"),
       line_items=ARR("Lines", item_code=S("Item code"), description=S("Description"), quantity_received=N("Received"),
                      quantity_rejected=N("Rejected")),
       inspected_by=S("Inspector name")))

# ------------------------------------------------------------------ medical
T("insurance_card", "Health insurance member card", "medical",
  "A health insurer's member card with member name, member id, group number and plan. Card-sized; SPECIMEN in this set.",
  ["member ID", "group", "plan", "health", "insurance card", "Rx"], ["passport"], ["id_card"],
  ["insurer_name", "member_name", "member_id"],
  dict(insurer_name=S("Insurer"), member_name=S("Member name"), member_id=S("Member id"), group_number=S("Group number"),
       plan_name=S("Plan name"), date_of_birth=D("Member date of birth"), effective_date=D("Coverage effective date")))

_SVC = ARR("Services billed", service_date=D("Date of service"), service_code=S("Provider service code"),
           description=S("Description"), charge=N("Charge"))
T("claim_form", "Health insurance claim form", "medical",
  "A claim form submitted to a health insurer for treatment, with patient and insured details, diagnosis codes (ICD-10) and "
  "itemised services. Often filled in by hand.",
  ["claim form", "insured", "member id", "diagnosis", "ICD", "patient signature"], ["invoice number"],
  ["medical_invoice", "loan_application"], ["patient_name", "member_id", "diagnosis_codes", "total_charges"],
  dict(patient_name=S("Patient name"), patient_date_of_birth=D("Patient date of birth"), patient_address=S("Patient address"),
       member_id=S("Member id"), group_number=S("Group number"), insured_name=S("Policy holder name"),
       relationship_to_insured=S("self, spouse, child or other"), provider_name=S("Hospital / provider"),
       provider_id=S("Provider id"), admission_date=D("Admission date"), discharge_date=D("Discharge date"),
       diagnosis_codes=SL("ICD-10 diagnosis codes in printed order"), services=_SVC, total_charges=N("Total charges"),
       currency=S("ISO 4217 currency code"), signature_date=D("Date signed")))

T("medical_invoice", "Hospital itemised bill", "medical",
  "A hospital or clinic's itemised bill for a patient's stay or visit, with service codes, charges and amount due.",
  ["itemised bill", "statement of charges", "patient account", "service code", "amount due"], ["claim form"],
  ["claim_form", "invoice"], ["provider_name", "patient_name", "total_charges"],
  dict(invoice_number=S("Bill / account number"), invoice_date=D("Bill date"), provider_name=S("Hospital"),
       provider_address=S("Hospital address"), provider_id=S("Provider id"), patient_name=S("Patient"),
       patient_date_of_birth=D("Patient DOB"), member_id=S("Insurance member id"), admission_date=D("Admitted"),
       discharge_date=D("Discharged"),
       line_items=ARR("Charges", service_date=D("Date"), service_code=S("Code"), description=S("Description"),
                      quantity=N("Quantity"), amount=N("Amount")),
       total_charges=N("Total charges"), amount_due=N("Patient amount due"), currency=S("ISO 4217 currency code")))

T("discharge_summary", "Discharge summary", "medical",
  "A clinical letter written when a patient leaves hospital: dates, diagnoses, procedures, medicines on discharge and follow-up.",
  ["discharge summary", "admitted", "discharged", "diagnosis", "follow-up", "medications on discharge"], ["amount due"],
  ["lab_report", "prescription"], ["patient_name", "admission_date", "discharge_date", "primary_diagnosis_code"],
  dict(hospital_name=S("Hospital"), patient_name=S("Patient"), patient_date_of_birth=D("DOB"),
       medical_record_number=S("MRN"), admission_date=D("Admitted"), discharge_date=D("Discharged"),
       attending_physician=S("Consultant / attending"), primary_diagnosis_code=S("ICD-10 code"),
       primary_diagnosis=S("Primary diagnosis text"), secondary_diagnosis_codes=SL("Other ICD-10 codes"),
       procedures=SL("Procedures performed"),
       discharge_medications=ARR("Medicines on discharge", name=S("Drug"), strength=S("Strength / form"),
                                 instructions=S("Directions")),
       follow_up=S("Follow-up instructions")))

T("lab_report", "Laboratory report", "medical",
  "A laboratory's result report for a patient sample: tests, values, units and reference ranges.",
  ["laboratory", "specimen", "reference range", "result", "collected"], ["invoice"], ["discharge_summary"],
  ["lab_name", "patient_name", "collection_date", "results"],
  dict(lab_name=S("Laboratory"), patient_name=S("Patient"), patient_date_of_birth=D("DOB"), medical_record_number=S("MRN"),
       collection_date=D("Sample collected"), report_date=D("Reported"), ordering_physician=S("Requested by"),
       results=ARR("Results", test_name=S("Test"), value=N("Result value"), unit=S("Unit"),
                   reference_range=S("Reference range as printed"), flag=S("H, L or null"))))

T("prescription", "Prescription", "medical",
  "A prescriber's order for medicines for a named patient, with drug, strength, directions and quantity. Often handwritten.",
  ["Rx", "prescription", "sig", "dispense", "refills", "prescriber"], ["invoice"], ["discharge_summary"],
  ["prescriber_name", "patient_name", "medications"],
  dict(clinic_name=S("Clinic"), prescriber_name=S("Prescriber"), prescriber_id=S("Prescriber id"), patient_name=S("Patient"),
       patient_date_of_birth=D("DOB"), prescription_date=D("Date"),
       medications=ARR("Medicines", name=S("Drug"), strength=S("Strength / form"), instructions=S("Directions"),
                       quantity=I("Quantity to dispense")),
       refills=I("Number of refills")))

# ------------------------------------------------------------------ freight forwarding
T("commercial_invoice", "Commercial invoice (export)", "trade",
  "An exporter's invoice for international shipment: exporter, consignee, Incoterm, ports, HS codes, origin, weights. "
  "Used for customs. Not a domestic supplier invoice and not a pro forma.",
  ["commercial invoice", "HS code", "Incoterms", "country of origin", "port of loading", "consignee"], ["pro forma", "quotation"],
  ["invoice", "packing_list", "proforma_invoice"], ["invoice_number", "exporter_name", "consignee_name", "line_items", "total_amount"],
  dict(invoice_number=S("Invoice number"), invoice_date=D("Invoice date"), exporter_name=S("Exporter / seller"),
       exporter_address=S("Exporter address"), exporter_tax_id=S("Exporter tax / EORI / IEC"), consignee_name=S("Consignee / buyer"),
       consignee_address=S("Consignee address"), country_of_origin=S("Country of origin"), incoterm=S("Incoterm code, e.g. FOB"),
       port_of_loading=S("Port or airport of loading"), port_of_discharge=S("Port or airport of discharge"),
       currency=S("ISO 4217 currency code"),
       line_items=ARR("Goods", description=S("Description"), hs_code=S("HS code, digits only"), quantity=N("Quantity"),
                      unit=S("Unit"), unit_price=N("Unit price"), amount=N("Line total")),
       total_amount=N("Invoice total"), total_packages=I("Number of packages"), net_weight_kg=N("Total net weight kg"),
       gross_weight_kg=N("Total gross weight kg")))

T("packing_list", "Packing list", "trade",
  "A list of packages in an export shipment with contents, weights and dimensions; no prices.",
  ["packing list", "carton", "net weight", "gross weight", "dimensions", "CBM"], ["unit price", "amount due"],
  ["commercial_invoice", "delivery_note"], ["packing_list_number", "invoice_reference", "total_packages", "total_gross_weight_kg"],
  dict(packing_list_number=S("Packing list number"), date=D("Date"), invoice_reference=S("Commercial invoice number"),
       exporter_name=S("Exporter"), consignee_name=S("Consignee"),
       line_items=ARR("Goods", description=S("Description"), hs_code=S("HS code"), quantity=N("Quantity"), packages=I("Packages"),
                      net_weight_kg=N("Net kg"), gross_weight_kg=N("Gross kg")),
       total_packages=I("Total packages"), total_net_weight_kg=N("Total net kg"), total_gross_weight_kg=N("Total gross kg"),
       total_volume_cbm=N("Total volume m3"), container_numbers=SL("Container numbers")))

T("bill_of_lading", "Ocean bill of lading", "trade",
  "A sea carrier's receipt and contract of carriage for goods shipped on a vessel: shipper, consignee, notify party, vessel, "
  "voyage, ports, containers and seals.",
  ["bill of lading", "B/L", "shipper", "notify party", "vessel", "port of discharge", "shipped on board"], ["air waybill"],
  ["air_waybill", "commercial_invoice"], ["bl_number", "shipper_name", "consignee_name", "vessel_name", "port_of_loading"],
  dict(bl_number=S("B/L number"), shipper_name=S("Shipper"), shipper_address=S("Shipper address"),
       consignee_name=S("Consignee"), consignee_address=S("Consignee address"), notify_party=S("Notify party name"),
       carrier_name=S("Carrier"), vessel_name=S("Vessel"), voyage_number=S("Voyage"), port_of_loading=S("Port of loading"),
       port_of_discharge=S("Port of discharge"), container_numbers=SL("Container numbers"), seal_numbers=SL("Seal numbers"),
       description_of_goods=S("Description of goods"), total_packages=I("Number of packages"), gross_weight_kg=N("Gross kg"),
       measurement_cbm=N("Measurement m3"), freight_terms=S("PREPAID or COLLECT"), shipped_on_board_date=D("On board date"),
       date_of_issue=D("Date of issue"), number_of_originals=I("Number of original B/Ls")))

T("air_waybill", "Air waybill", "trade",
  "An air carrier's consignment note: 11-digit AWB number, shipper, consignee, airports, flight, pieces and weights.",
  ["air waybill", "AWB", "airport of departure", "chargeable weight", "flight"], ["bill of lading", "vessel"],
  ["bill_of_lading"], ["awb_number", "shipper_name", "consignee_name", "airport_of_departure", "gross_weight_kg"],
  dict(awb_number=S("AWB number"), shipper_name=S("Shipper"), shipper_address=S("Shipper address"),
       consignee_name=S("Consignee"), consignee_address=S("Consignee address"), issuing_carrier=S("Carrier"),
       airport_of_departure=S("Airport of departure"), airport_of_destination=S("Airport of destination"),
       flight_number=S("Flight"), flight_date=D("Flight date"), total_pieces=I("Pieces"), gross_weight_kg=N("Gross kg"),
       chargeable_weight_kg=N("Chargeable kg"), nature_of_goods=S("Nature and quantity of goods"), date_of_issue=D("Executed on")))

T("certificate_of_origin", "Certificate of origin", "trade",
  "A certificate, usually issued by a chamber of commerce, stating the country where exported goods were made.",
  ["certificate of origin", "chamber of commerce", "country of origin", "certify"], ["invoice"],
  ["commercial_invoice"], ["certificate_number", "exporter_name", "country_of_origin"],
  dict(certificate_number=S("Certificate number"), exporter_name=S("Exporter"), exporter_address=S("Exporter address"),
       consignee_name=S("Consignee"), consignee_address=S("Consignee address"), country_of_origin=S("Country of origin"),
       transport_details=S("Means of transport and route"), invoice_reference=S("Invoice number"),
       goods=ARR("Goods", description=S("Description"), hs_code=S("HS code"), quantity=N("Quantity")),
       issuing_body=S("Issuing chamber / body"), date_of_issue=D("Date of issue")))

# ------------------------------------------------------------------ financial (lending)
T("payslip", "Payslip", "employment",
  "An employer's pay statement for one pay period: employee, gross pay, deductions and net pay.",
  ["payslip", "pay slip", "net pay", "gross pay", "deductions", "pay period", "YTD"], ["invoice"],
  ["tax_summary", "bank_statement"], ["employer_name", "employee_name", "pay_date", "gross_pay", "net_pay"],
  dict(employer_name=S("Employer"), employer_address=S("Employer address"), employee_name=S("Employee"),
       employee_id=S("Employee number"), pay_period_start=D("Period start"), pay_period_end=D("Period end"),
       pay_date=D("Pay date"), currency=S("ISO 4217 currency code"),
       earnings=ARR("Earnings lines", description=S("Description"), amount=N("Amount")),
       deductions=ARR("Deduction lines", description=S("Description"), amount=N("Amount")),
       gross_pay=N("Gross pay"), total_deductions=N("Total deductions"), net_pay=N("Net pay"), ytd_gross=N("Year-to-date gross")))

T("employment_letter", "Employment verification letter", "employment",
  "A letter from an employer confirming a person's job title, start date, employment type and salary.",
  ["to whom it may concern", "confirm", "employed", "annual salary", "position"], ["invoice"],
  ["loan_application"], ["employer_name", "employee_name", "job_title", "annual_salary"],
  dict(employer_name=S("Employer"), employer_address=S("Employer address"), letter_date=D("Letter date"),
       employee_name=S("Employee"), job_title=S("Job title"), employment_start_date=D("Start date"),
       employment_type=S("permanent full-time, part-time or fixed-term"), annual_salary=N("Annual gross salary"),
       currency=S("ISO 4217 currency code"), signatory_name=S("Signed by"), signatory_title=S("Signatory's title")))

T("loan_application", "Personal loan application form", "lending",
  "An application form for a personal loan: applicant details, employment, income, amount and term requested. Often handwritten.",
  ["loan application", "applicant", "loan amount", "term", "monthly income", "purpose"], ["claim"],
  ["claim_form", "employment_letter"], ["applicant_name", "date_of_birth", "loan_amount", "monthly_gross_income"],
  dict(application_date=D("Date of application"), applicant_name=S("Applicant"), date_of_birth=D("DOB"),
       address=S("Home address"), phone=S("Phone"), email=S("Email"), employer_name=S("Employer"), job_title=S("Job title"),
       employment_start_date=D("Employed since"), monthly_gross_income=N("Monthly gross income"),
       loan_amount=N("Loan amount requested"), loan_term_months=I("Term in months"), loan_purpose=S("Purpose"),
       bank_account_number=S("Account number / IBAN for payout"), currency=S("ISO 4217 currency code")))

T("tax_summary", "Annual earnings and tax summary", "employment",
  "An employer's end-of-year summary of an employee's pay and the tax withheld (a fictional, generic layout, not a real government form).",
  ["end of year", "tax year", "total pay", "tax deducted", "earnings summary"], ["payslip for period"],
  ["payslip"], ["tax_year", "employer_name", "employee_name", "total_gross_pay", "total_tax_withheld"],
  dict(tax_year=S("Tax year as printed, e.g. 2025 or 2025-26"), employer_name=S("Employer"), employer_tax_id=S("Employer tax ref"),
       employee_name=S("Employee"), employee_tax_reference=S("Employee tax reference"), total_gross_pay=N("Total gross pay"),
       total_tax_withheld=N("Income tax withheld"), total_social_contributions=N("Social / national insurance contributions"),
       currency=S("ISO 4217 currency code")))

# Out-of-catalogue types: rendered as hard negatives; expected label "unknown".
UNKNOWN_TYPES = {
    "quotation": "A supplier's price quotation (looks like an invoice).",
    "proforma_invoice": "A pro forma invoice (looks like a commercial invoice).",
    "cover_letter": "A short business cover letter.",
    "meeting_minutes": "Minutes of an internal meeting.",
    "restaurant_menu": "A one-page restaurant menu.",
    "internal_memo": "An internal company memo.",
}

WORKFLOW_TYPES = {
    "kyc_onboarding": ["id_card", "passport", "utility_bill", "bank_statement"],
    "supplier_payment": ["purchase_order", "invoice", "delivery_note", "goods_received_note"],
    "medical_claim": ["claim_form", "insurance_card", "medical_invoice", "discharge_summary", "lab_report", "prescription"],
    "export_shipment": ["commercial_invoice", "packing_list", "bill_of_lading", "air_waybill", "certificate_of_origin"],
    "loan_application": ["loan_application", "payslip", "bank_statement", "employment_letter", "tax_summary", "id_card", "passport"],
}
