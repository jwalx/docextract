# DocExtract test dataset

> **In the DocExtract repository** this folder carries the gold data, cases, index, generator, scorers and download
> scripts. The rendered documents are not committed: run `bash get_documents.sh` to regenerate them (same seed, same
> content; see `docs/evaluation.md`). Use the workflows in the repository's `workflows/` folder with DocExtract:
> they are these workflows with the rules written in DocExtract's rule language.

A labelled test set for DocExtract (CPU, page-by-page document to strict JSON) covering five workflows: KYC onboarding,
logistics (supplier three-way match), medical insurance claims, freight forwarding (export shipments) and financial
(personal loan applications). It measures field extraction, classification (including "unknown"), document splitting,
cross-document checks and speed.

Two parts:

- **Synthetic set (in this folder).** 130 workflow cases, 587 documents, 1,234 files, 1,514 pages, 20,945 labelled
  field values with boxes. Every document is generated with its exact ground truth, then rendered as a clean digital
  PDF and as one degraded copy (scan, skew, noise, low resolution, fax or phone photo).
- **Public real-world sets (download scripts only).** Receipts, invoices, forms, financial tables, layout pages, mock
  IDs and classification scans from 10 public datasets, fetched on your machine by `public/download.py` with a
  checksum manifest, and converted to the same gold format where a converter exists.

Everything in the synthetic set is fictional: see *Safety of the synthetic data* below.

## Quick start

```bash
cp -r docextract-dataset ~/dx && cd ~/dx   # work on a local copy
tar -xf data/image_variants.tar            # puts the 162 JPEG and TIFF variants in place (see note below)
python eval/verify_manifest.py             # every file against its SHA-256
pip install -r requirements.txt            # plus poppler-utils (pdftoppm, pdfunite) for the generator
bash eval/selftest.sh                      # scorers must give 1.0 on gold, then run the mock API end to end

# run DocExtract, write predictions, score
python eval/predict.py extract  --api http://localhost:8000 --out preds/ --split test
python eval/predict.py process  --api http://localhost:8000 --out preds/ --split test --include-bundles
python eval/predict.py cases    --api http://localhost:8000 --out preds/cases/ --split test
python eval/score_extraction.py     --pred preds/ --split test --out reports/extraction.json
python eval/score_classification.py --pred preds/ --split test --include-bundles --confusion-csv reports/confusion.csv
python eval/score_cases.py          --pred preds/cases/ --split test --out reports/cases.json

# speed: per-page latency percentiles and throughput at several concurrency levels
python eval/bench_speed.py --api http://localhost:8000 --endpoint extract --concurrency 1,2,4,8 \
    --variant clean_digital,clean_scan,noisy,photo --limit 60 --out reports/speed.json
python eval/bench_speed.py --cmd "docextract extract {file} --schema {schema} -o {out}" --concurrency 1,2 --limit 20
```

Before DocExtract exists, `eval/mock_server.py` stands in for the API (noisy-oracle answers with a configurable
delay per page and a worker limit, so queueing shows up), and `eval/make_fake_predictions.py --noise 0.05` writes
plausible imperfect predictions. Their numbers say nothing about DocExtract; they only prove the scripts work.

## Layout

```
catalog/types.yaml               23 document types in DocExtract catalog format (description, keywords, confusable_with, key_fields)
catalog/out_of_catalogue.yaml    6 look-alike types that must come back as "unknown"
schemas/<type>.json              JSON Schema 2020-12 per type (every key required, null when not on the page)
workflows/<id>.yaml              slots, shared-field links (concept, kind, fields, tolerance) and rules per workflow
data/documents/<workflow>/       <doc_id>.pdf (clean digital) and <doc_id>__<variant>.{pdf,tif,jpg}
data/gold/<doc_id>.gold.json     ground truth per document
data/cases/<case_id>.json        one workflow case: documents, slots, scenario, expected case result
data/bundles/                    multi-document PDFs (+ scanned copies) with segment gold
data/index/files.jsonl           one row per file: doc_id, variant, workflow, split, label, pages, tags, gold path
data/index/page_labels.jsonl     page-level classification labels for every file
data/index/cases_{dev,test}.txt  case split
data/stats.json                  all counts
generator/                       the generator (python generator/build.py regenerates everything)
eval/                            scorers, speed benchmark, prediction client, mock server, reference case checker
public/                          sources.yaml, download.py, converters, manifest.lock.json (written on download)
data/image_variants.tar          the JPEG (photo) and TIFF (fax) variants, packed; extract before use
manifest.json                    SHA-256 of every file in this folder (eval/verify_manifest.py checks it)
```

The photo (`.jpg`) and fax (`.tif`) variants are kept inside `data/image_variants.tar` because the project file
store rewrites loose image files (it re-wrote their metadata, and three multi-page fax TIFFs lost their second page).
Extract the tar on a local disk, or into the repo, before running the scorers. PDFs are not affected.

## Workflows and document types

| Workflow | Documents (slots) | Shared fields checked across documents |
|---|---|---|
| `kyc_onboarding` | identity (ID card or passport), proof of address (utility bill), bank statement | holder name (person), address; rules: ID not expired, proof of address and statement under 90 days old |
| `supplier_payment` (logistics) | purchase order, invoice, delivery note, goods received note (optional) | supplier name, supplier tax id, PO number, delivery note number, delivery address, order total (0.5%), line items (quantity, unit price), received quantities; rules: invoice within PO total + 2%, invoice after order |
| `medical_claim` | claim form, insurance member card, hospital itemised bill, discharge summary, lab report (optional), prescription (optional) | patient name, date of birth, member id, group number, provider name and id, admission and discharge dates, primary ICD-10 code, total charges, MRN; rules: dates in order, coverage effective, services sum to total |
| `export_shipment` (freight forwarding) | commercial invoice, packing list, bill of lading or air waybill, certificate of origin (optional) | exporter, consignee, invoice number, packages, gross and net weight (0.5%), ports, container numbers, country of origin, goods lines (quantity, HS code); rules: lines sum to total, net under gross |
| `loan_application` (financial) | loan application form, payslips (1 to 3), bank statement, employment letter, annual earnings summary (optional), identity (optional) | applicant name, date of birth, employer, job title, start date, address, payout account, stated monthly income vs basic pay (2%); rules: each payslip's net pay is credited in the statement, letter salary matches payslips |

Link fields use `<slot>.<path>`; `{"join": [...]}` compares a value printed in parts (given names + surname). The
kinds and their normalisation follow the DocExtract design (look-alike characters O/0, I/1, S/5 folded for
identifiers, legal suffixes dropped for organisations, name parts sorted for people, and so on); the reference
implementation is `eval/normalize.py` and `eval/crosscheck.py`.

## Counts

| Workflow | Cases (dev/test) | Documents | Pages | clean_digital | clean_scan | skew | noisy | low_res | fax | photo | Handwriting | Multi-page | Tables |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| kyc_onboarding | 26 (6/20) | 79 | 91 | 79 | 18 | 19 | 12 | 12 | 8 | 10 | 0 | 12 | 50 |
| supplier_payment | 26 (6/20) | 94 | 94 | 94 | 19 | 18 | 15 | 15 | 14 | 13 | 11 | 0 | 92 |
| medical_claim | 26 (6/20) | 132 | 132 | 132 | 26 | 25 | 22 | 22 | 16 | 21 | 18 | 0 | 94 |
| export_shipment | 26 (6/20) | 94 | 94 | 94 | 18 | 18 | 16 | 15 | 14 | 13 | 0 | 0 | 66 |
| loan_application | 26 (6/20) | 148 | 163 | 148 | 29 | 30 | 25 | 23 | 21 | 20 | 9 | 15 | 78 |
| standalone out-of-catalogue | - | 40 | 40 | 40 | 10 | 6 | 6 | 6 | 6 | 6 | 0 | 0 | 0 |

Plus 30 bundles (143 pages; 3 to 8 documents each, half with an out-of-catalogue page inserted), each as a digital PDF
and one scanned copy. Document types: bank statement 52, payslip 52, the other 21 types 9 to 26 each, and 51
out-of-catalogue documents (quotation, pro forma invoice, cover letter, memo, minutes, menu).

Expected case results: 44 complete, 75 needs review, 11 incomplete. Expected flags: 894 match, 48 mismatch,
12 missing, 2 partial match, 2 not comparable.

### Difficulty

| Variant | What it is |
|---|---|
| `clean_digital` | Vector PDF with a text layer, straight from the generator |
| `clean_scan` | Image-only PDF, 200 dpi grayscale, light sensor noise |
| `skew` | Rotated 1.5 to 6 degrees, light noise |
| `noisy` | Blur, Gaussian and salt-and-pepper noise, scanner streaks, JPEG quality 40, slight rotation |
| `low_res` | 96 dpi grayscale, JPEG quality 60 |
| `fax` | 1-bit, 200 dpi, multi-page TIFF (CCITT G4), slight rotation |
| `photo` | Single-page JPEG: perspective warp on a background, uneven light and shadow, blur (cards mostly come as photos) |

Content tags on each document: `table`, `multi_page` (cross-page tables in bank statements and long orders),
`handwriting` (form values in a handwriting font: claim forms, loan applications, prescriptions, delivery signatures),
`form` (boxed fields), `prose` (letters, discharge summaries), `card` (ID, passport, member card), `out_of_catalogue`.
Three header layouts (A, B, C) vary label wording ("Invoice no." / "Invoice #" / "Invoice number"), date formats
(ISO, 15/03/2026, 03/15/2026, 15.03.2026, 15 Mar 2026, 15-MAR-2026), number formats (1,234.56 / 1.234,56 / 1,23,456.00)
and fonts.

## How the splits were made

- **dev / test by case:** 6 of 26 cases per workflow (chosen with the seeded RNG) are `dev`, the rest `test`; all
  documents of a case share its split, so nothing leaks across. Use dev for prompts, thresholds and calibration, and
  report test.
- **Unseen layout:** layout C is used only in test cases, so `score_extraction.py` reports `unseen_layout` (C vs A/B).
- **Scenarios:** each workflow cycles through every scenario before repeating one, so all of them are in the set:
  clean cases, plus one deliberate fault per case, for example a one-letter name typo, missing middle name, house
  number changed, abbreviated street, expired ID, old proof of address, short delivery, price change, PO reference typo,
  supplier written "LIMITED" instead of "Ltd", tax id with a letter O for a zero, a total over tolerance, member id
  transposition, date of birth or discharge date off by a day, different primary diagnosis, weight or package count
  disagreement, wrong consignee, HS code change, container number change, origin mismatch, overstated income, salary
  missing from the statement, different payout account, employer in capitals, a payslip in another currency, a
  required document left out, a field left blank, or an out-of-catalogue document added to the case.
- The build checks that each scenario produces exactly the expected flag or rule failure and nothing else
  (`0 verification warnings` for this build).

## Ground truth format

`data/gold/<doc_id>.gold.json`:

```json
{"document_id": "FRT-0003-02-packing_list", "doc_type": "packing_list", "label": "packing_list",
 "workflow": "export_shipment", "case_id": "FRT-0003", "slot": "packing_list", "split": "dev", "layout": "B",
 "tags": ["table"], "handwriting": false, "pages": 1,
 "page_labels": [{"page": 1, "label": "packing_list"}],
 "data": {"packing_list_number": "PL-46754", "date": "2026-01-11", "...": "..."},
 "fields": {"packing_list_number": {"page": 1, "bbox": [460.3, 73.2, 495.2, 82.0], "raw_text": "PL-46754"},
            "line_items/0/gross_weight_kg": {"page": 1, "bbox": ["..."], "raw_text": "1,021.40"}},
 "files": {"clean_digital": "data/documents/export_shipment/FRT-0003-02-packing_list.pdf",
           "noisy": "data/documents/export_shipment/FRT-0003-02-packing_list__noisy.pdf"},
 "image_transforms": {"noisy": [{"width": 1670, "height": 2351, "dpi": 200, "pdf_points_to_pixels": [[...], [...], [...]]}]}}
```

- `data` is exactly what is printed, normalised: dates ISO, amounts and weights as numbers, everything else as
  printed. A field the document does not show is `null` (predicting a value there counts as a false positive).
- `fields` boxes are `[x0, y0, x1, y1]` in PDF points, top-left origin (DocExtract's convention); array items use
  JSON-Pointer-style paths. `raw_text` is the printed string, so normalisation can be tested separately.
- `image_transforms` holds, per page of each degraded file, the 3x3 matrix from PDF points to that image's pixels
  (scale, rotation or perspective), so grounding is scored on every variant.
- Out-of-catalogue documents have `"label": "unknown"`, `"true_type"` and no `data`.
- Bundles: `data/bundles/<id>.gold.json` lists `segments` (`pages`, `label`, `doc_id`, `true_type`).
- Cases: `data/cases/<case_id>.json` holds `case_date`, the documents with their slot and files, the `scenario`, and
  `expected` (slots, completeness, flags with every source value, rule results and status) as produced by
  `eval/crosscheck.py`. Case status convention: `incomplete` if a required slot is empty; otherwise `needs_review`
  if any flag is mismatch, missing or not comparable, a rule fails, or an unknown document is present; otherwise
  `complete` (a partial match alone keeps a case complete).

## Scoring

| Script | Measures |
|---|---|
| `score_extraction.py` | Field precision, recall, F1 (identifiers exact after normalising, dates same day, numbers within 0.01, text similarity 0.9), exact-string rate, whole-document exact rate, JSON Schema validity rate, table row recall/precision and exact-row rate, grounding (IoU 0.5), and all of it by type, workflow, variant, layout, content tag and per field |
| `score_classification.py` | Page accuracy, macro F1, per-label P/R/F1 (including `unknown`), confusion matrix (JSON and CSV), accuracy by variant; with `--include-bundles`, split boundary P/R/F1 and the share of documents with exactly the right pages and label |
| `score_cases.py` | Case status accuracy and confusion, flag status accuracy and confusion, issue detection P/R/F1 (mismatch, missing, not comparable as positives) overall and by kind, rule accuracy, completeness accuracy, unknown-document detection, accuracy by workflow and by scenario |
| `bench_speed.py` | Request and per-page latency p50/p90/p95/p99 and mean, pages/s and documents/s at each concurrency level, errors, server stage timings (`timings_ms`) per page, per-page latency by variant |

Predictions are one JSON per input file named `<file stem>.json` (the DocExtract envelope or the bare data object),
and one JSON per case named `<case_id>.json`. `eval/predict.py` writes them from a running server; endpoint and
form-field names follow the design doc and sit in two constants at the top of the file if the built API differs.
For image inputs, predicted boxes are assumed to be in points of the image page (pixels x 72 / dpi).

To compare DocExtract's case logic with the reference independently of extraction, feed it gold data: the expected
results in `data/cases` are what `crosscheck.py` gives on gold.

## Public datasets (download scripts, nothing copied here)

| Source | Use | Licence | Copy into repo? | Commercial evaluation | Converter |
|---|---|---|---|---|---|
| [CORD v2](https://github.com/clovaai/cord) | Real receipt photos, line items and totals | CC BY 4.0 | yes, with attribution | yes | `convert_cord.py` |
| [FATURA](https://zenodo.org/records/10371464) | 10,000 invoice images, 50 layouts | CC BY 4.0 | yes, with attribution | yes | not yet |
| [FinTabNet.c](https://huggingface.co/datasets/bsmock/FinTabNet.c) | Tables from real annual reports | CDLA-Permissive-2.0 | yes | yes | not yet |
| [DocLayNet](https://huggingface.co/datasets/ds4sd/DocLayNet) | Layout on real pages incl. financial reports | CDLA-Permissive-1.0 | yes | yes | not needed (layout harness) |
| [FUNSD](https://github.com/crcresearch/FUNSD) | Noisy scanned forms, key-value pairs | non-commercial research and education only | no | no | `convert_funsd.py` |
| [XFUND](https://github.com/doc-analysis/XFUND) | Forms in 7 languages | CC BY-NC-SA 4.0 | no | no | `convert_funsd.py --xfund` |
| [SROIE](https://github.com/zzzDavid/ICDAR-2019-SROIE) | Scanned receipts, 4 key fields | unclear (competition data) | no | unclear | `convert_sroie.py` |
| [RVL-CDIP](https://huggingface.co/datasets/aharley/rvl_cdip) | Real old scans, 16 classes; tests "unknown" | unclear ("other", Legacy Tobacco Document Library) | no | unclear | `convert_rvl.py` |
| [MIDV-2020](https://l3i-share.univ-lr.fr/MIDV2020/midv2020.html) | Mock IDs and passports, photos and scans | own licence on request, citation | no | per the licence you receive | not yet |
| [SIDTD](https://arxiv.org/abs/2401.01858) | Synthetic genuine and forged IDs | CC BY-SA 2.5 | yes, share-alike | yes, share-alike | not yet |

`python public/download.py --list` shows the same. Sources that are non-commercial or unclear only download with
`--accept-licence <id>`, which records that you read their terms. Every file is written to
`public/manifest.lock.json` with its SHA-256; FATURA's published MD5 and Hugging Face's LFS SHA-256 are checked
first, and `--verify` re-checks everything. Converters write the same folder layout as this set, so the scorers run
on them with `--root <converted folder>`.

## Regenerating and scaling

```bash
python generator/build.py --out . --cases-per-workflow 26 --unknown-docs 40 --bundles-per-workflow 6 --seed 20261219 --clean
python generator/build.py --out /data/dx-large --cases-per-workflow 500 --jobs 16   # a larger set for throughput tests
```

The same seed and counts give the same documents. This build took 84 s on 8 cores. Adding a type means a schema
and catalog entry in `generator/doctypes.py`, a renderer in `generator/templates.py` and a place in a case
generator in `generator/cases.py`.

## Safety of the synthetic data

- All people, companies, banks, insurers, hospitals, carriers and chambers of commerce are invented; names are random
  combinations of first and last names.
- Identity documents are issued by the fictional state of Utopia (ICAO specimen code `UTO`), carry a diagonal
  "SPECIMEN" watermark and "not a valid document" text, use a plain silhouette instead of a face, and do not follow
  any real country's design. Insurance cards, claim forms, prescriptions, bills of lading and air waybills are marked
  as specimens of fictional issuers. The earnings summary is a generic layout, not a government form.
- Phone numbers use ranges reserved for fiction (+44 7700 900xxx, 555-01xx), e-mails use the reserved `example.*`
  domains, bank accounts use the fictional bank code `SPEC` (with valid IBAN check digits), provider ids use a
  `PRV-` format rather than a real registry's.
- Real public code lists are used where realism matters: HS codes, ICD-10 codes, UN/LOCODE ports and IATA airports.
  ISO 6346 container check digits, MRZ check digits and AWB check digits are computed correctly, so validators can
  be tested.
- Clinical text is synthetic and not medical advice.

## Known limits

- Synthetic pages are cleaner and more regular than real ones even after degradation: no stamps, signatures over
  text, folds, coffee stains, checkboxes, logos or mixed languages. The public sets cover real-world variety for
  receipts, invoices, forms and old scans, but there is no public, redistributable set of real medical claims,
  bills of lading or loan files, so those workflows are synthetic only.
- Handwriting is a handwriting font (Indie Flower, Reenie Beanie), not real handwriting.
- English and Latin script only.
- Each faulty case has one deliberate fault, so the set does not test cases with several problems at once.
- Expected flags come from the reference implementation of the design's matching rules. Borderline thresholds
  (organisation similarity 0.85 to 0.95, address partial matches) are DocExtract's to choose; if they differ, compare
  on the issue-detection score rather than exact flag status.
- No Word, Excel or PowerPoint inputs yet.
- The download scripts and converters were checked against small sample files in each dataset's format, but not
  against the real downloads: the machine that built this set could not reach Hugging Face, Zenodo or the dataset
  sites. Run them once on your machine and fix anything that differs.
- FATURA, FinTabNet.c, MIDV-2020 and SIDTD have download steps but no converter to this gold format yet.

## Licences of this folder

The synthetic documents, gold files and code were generated for DocExtract and contain no third-party data. The
PDFs embed DejaVu, Liberation and Carlito fonts (free licences) and two SIL Open Font Licence handwriting fonts,
whose licence files are in `generator/fonts/`. Choose a licence for the set when it goes into the DocExtract repo.
