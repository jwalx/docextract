# Evaluation

The test dataset is in `dataset/` (its card is `dataset/README.md`): 130 workflow cases, 587 documents, 1,514
pages, 20,945 labelled values with boxes, in clean digital form and degraded copies (scan, skew, noise, low
resolution, fax, phone photo), plus 30 multi-document bundles and out-of-catalogue look-alikes that must come back
`unknown`. Everything in it is synthetic and fictional.

The repository carries the gold data, cases, index, generator and scorers; the rendered documents (~250 MB) are
regenerated with `bash dataset/get_documents.sh` (same seed: same text, layouts and degradations; gold files come out
identical; PDF bytes differ by timestamps).

## Run it

```bash
bash dataset/get_documents.sh
docker compose up -d                                          # or run the model servers yourself

# 1. Predictions, directly through the engine (no HTTP)...
docextract eval predict --dataset dataset --out preds --task extract --split test
docextract eval predict --dataset dataset --out preds --task process --split test --include-bundles
# ...or through the API, with the dataset's client:
python dataset/eval/predict.py extract --api http://localhost:8000 --api-key <key> --out preds --split test
python dataset/eval/predict.py cases   --api http://localhost:8000 --api-key <key> --out preds/cases --split test

# 2. Scores
python dataset/eval/score_extraction.py     --pred preds --split test --out reports/extraction.json
python dataset/eval/score_classification.py --pred preds --split test --include-bundles --out reports/classification.json
python dataset/eval/score_cases.py          --pred preds/cases --split test --out reports/cases.json
python dataset/eval/bench_speed.py --api http://localhost:8000 --concurrency 1,2,4 --limit 60 --out reports/speed.json
python tools/report/report.py reports/*.json > reports/summary.md

# 3. Calibrate confidence on the dev split, then use it
docextract eval predict --dataset dataset --out preds-dev --task extract --split dev
docextract eval calibrate --dataset dataset --pred preds-dev --out calibration.json
export DX_CALIBRATION=$PWD/calibration.json
```

`score_extraction.py` breaks results down by type, workflow, variant (clean vs scan vs photo), layout (layout C is
seen only in test), content (tables, handwriting, multi-page) and field.

## Checks that need no models
- `docextract eval cases --dataset dataset --workflows workflows`: the case logic against the dataset's reference on
  gold data. Currently 130/130 statuses, 958/958 flags, 312/312 rules (run in CI).
- `cargo test -p dx-eval --test schemas_and_gold`: every catalog schema compiles and all gold data validates.
- `DX_DATASET_DOCS=dataset DX_PDFIUM_PATH=… cargo test -p dx-eval --test oracle_pipeline`: one clean PDF per type
  through the real pipeline with the language model replaced by an oracle that answers with the printed text. This
  measures everything except the language model (PDF text, line ids, citations, normalisation, grounding, merge):
  currently 755/762 values right (99.1%) across 23 types. The 7 misses are values not printed on the page (a currency
  implied by a symbol, a lab value printed rounded) and an empty list given as null.

## Classification with the real model (23 December 2026)

The test split's 1,186 pages (828 single documents, 80 look-alikes that must
come back `unknown`, 48 merged PDFs holding 230 documents), read with the
current flow (PP-DocLayoutV4, region OCR), then classified by the deployed
path: split, fast first pass (trained on the dev split), and Qwen3.5-4B Q8_0
for whatever the fast pass is unsure of. The catalog now holds 44 types,
including the 21 added in 7cec9ee that the dataset has no documents for.
`docextract eval classify-saved` runs that path on saved page text.

| | Fast pass alone | Real path, before | Real path, after |
|---|---|---|---|
| Pages right | 99.1% | 95.9% | 100% (1,186 of 1,186) |
| Look-alikes caught (precision / recall) | 0.94 / 0.96 | 1.00 / 0.65 | 1.00 / 1.00 |
| Merged documents split exactly | 95.7% | 85.2% | 100% |
| Lowest scan quality | 98.4% (photo) | 91.4% (noisy) | 100% on all seven |

Before, the model gave look-alikes the nearest listed type (20 pages of goods
quotations called freight quotations, 16 pro formas called commercial
invoices), and splitting by text similarity joined neighbours that look
alike (an invoice and the goods received note after it). Now a type whose
catalog negative keyword is in the page's title area, or with none of its
keywords and no sure answer that points to a line, becomes `unknown`; the
note carried over from the previous page is not read as the title; and the
split also starts a document wherever the fast pass is sure the type
changes. The model decided 150 of the 1,139 documents (110 of them
`unknown`).

The fast pass learned from documents made by the same generator, so the
model was also run alone (no fast pass) on 4 files of every label, 96 in
all: 94 right, every look-alike `unknown`. Both misses are invoices from an
Indian supplier with a GSTIN-shaped tax ID, called GST invoices (a type the
dataset's labels do not have). On this CPU a classification call takes about
75 s with four at once; the fast pass takes under 1 ms a page.

## Three 50-page statements at once (23 December 2026)

Three 50-page statements were made with the dataset's generator, 2,320
transactions each: layout A clean scan, layout B fax (TIFF) and layout A
noisy scan. Everything ran on the 4-core CPU.

**Layout, OCR and tables, all 150 pages, three documents at once.** 18
minutes (1,052 to 1,095 s each), 4.7 GB peak memory for the three processes,
steady from first page to last. Every transaction row was found on every page.
On 47 of the 150 pages the money-in column ran into the balance column (money
in is on fewer than a fifth of the rows, so its column counted as a gap). The
table builder now keeps such a column: afterwards the clean and noisy scans
had all five columns on all 50 pages, and the fax on 39 of 50 (the other 11
only join date and description). The 154-page sample's tables did not change.

**Real Qwen3.5-4B, 3 pages of each document, all three at once.** Writing all
150 pages would take about 37 hours on this CPU, so pages 1 (with the
summary), one middle page (one whose columns had run together, where
possible) and 50 of each were read as one 3-page document each, 111 rows per
document.

| Document | Rows found | Rows exactly right | Field F1 | Time |
|---|---|---|---|---|
| Clean scan, layout A | 111 of 111 | 111 | 0.996 | 137 min |
| Fax, layout B | 111 of 111 | 111 | 0.998 | 58 min |
| Noisy scan, layout A | 111 of 111 | 64 (109 after the fix below) | 0.886 (0.991) | 92 min |

All three together took 8,194 s (2 h 17 min). The clean scan's only real miss
was money in (the address differs only in commas). The noisy scan's misses
were descriptions cut to their first words: the ruled-table reader added in
commit 7cec9ee took the rules between rows as cell borders and read these
pages as 2 or 3 columns. The table step now falls back to word gaps when
lined cells run across the gap columns. Noisy sample run again with real
Qwen:

| Noisy scan | Before | After |
|---|---|---|
| Columns on the 3 pages | 3, 3, 2 | 5, 5, 5 |
| Rows exactly right | 64 of 111 | 109 of 111 |
| Field F1 | 0.886 | 0.991 |
| Time (alone) | 92 min (with the other two) | 52 min |

The remaining misses are money in, one balance sign and one month. On the
154-page sample this changes 6 tables, all on noisy scans, each back to the
columns it had before 7cec9ee; lined forms keep their lines.

## Long bank statement (22 December 2026)

The dataset's statements have 1 or 2 pages, so a long one was made with the
dataset's own generator: 10 pages, 440 transactions, layout A, scanned
(`clean_scan`). It ran through the full flow (PP-DocLayoutV4, region OCR,
Qwen3.5-4B Q8_0 in llama.cpp) on the 4-core CPU, with 4 model slots and
`DX_PAGE_PARALLELISM=4`.

| | Result |
|---|---|
| Transactions found | 440 of 440 (row recall 1.0, row precision 1.0) |
| Field P / R / F1 | 0.9989 / 0.9983 / 0.9986 (1,771 values) |
| Rows exactly right | 439 of 440 (one description left empty, flagged for review) |
| Schema-valid | yes |
| Replies cut at the token limit | 0 of 21 calls |
| Time | 10,638 s (2 h 57 min), 4 pages read at once at about 2.5 tokens/s each |

Each group of 25 rows needed about 5,250 output tokens (about 210 a row) and
2,500 prompt tokens. Layout, OCR and the rest took under 2.5 minutes of the
total; the model's writing took the rest.

Two single values were wrong: the closing balance and the money-in total.
The first group of page 1 took the running balance on the last row it was
shown (row 25) as the closing balance, and its answer won because the first
group's value is kept. Values that a group other than the last cites only
from the split table's rows are now dropped, and the bank statement schema
now says that the four totals come from the printed summary and are not to be
added up from the rows. Page 1 alone, run again with real Qwen: closing
balance right (it had been row 25's balance, then row 39's), money in still
wrong, cited from a transaction row and flagged for review. The full 10-page
run was not repeated.

The same wording, run on the 7 bank statements of the 154-page sample:

| | Before | After |
|---|---|---|
| Statement totals right (opening, closing, in, out) | 20 of 28 | 25 of 28 |
| Money in right | 2 of 7 | 6 of 7 |
| Field F1, bank statements | 0.985 | 0.992 |
| Whole document exactly right | 1 of 7 | 3 of 7 |

The rows of a dense page's groups are now asked at the same time. On this
CPU that does not save time (page 1 took 1,597 s either way, because the
cores are already busy); on a GPU, llama.cpp batches the groups.

Not covered: one layout, scanned only, synthetic data, and no GPU. The GPU
time for 50 pages in [gpu.md](gpu.md) is an estimate from these token counts.

## Qwen3.5-4B, real model, layout-first flow (21 December 2026)

Same 154-page sample and machine as above (4 CPU cores, no GPU). Every step ran for real: PDFium, deskew,
PP-DocLayoutV4, region crops read by PP-OCRv6, table rebuild, Qwen3.5-4B Q8_0 in llama.cpp (thinking off, JSON
schema grammar, 4 pages at once), verification and the vision second look. Accurate mode, document type given.
Scored with `dataset/eval/score_extraction.py`; raw scores in `docs/results/qwen35-4b-q8-layout-sample.json`.

| Measure | Result |
|---|---|
| Field F1 (precision / recall) | **0.969** (0.972 / 0.966), 4,670 labelled values |
| Exact string match | 84.5% of values match the label character for character |
| Schema-valid outputs | 99.4% (153 of 154) |

| Scan quality | F1 |
|---|---|
| Clean scan | 0.978 |
| Clean digital | 0.977 |
| Fax | 0.976 |
| Noisy | 0.976 |
| Low resolution | 0.974 |
| Tilted | 0.972 |
| Phone photo | 0.922 |

Weakest types: lab report 0.88 (results tables), bill of lading 0.90, prescription 0.90, ID card 0.91, certificate of origin 0.91. Strongest: passport 1.00, medical invoice 0.99, invoice 0.99.

How it got there. The first real-model run scored 0.92 on its first 97 pages and showed five problems, now fixed:

- **Tilted scans** mixed values from neighbouring table rows: pages are now deskewed before layout and OCR (tilted
  pages 0.81 → 0.97 on the pages run).
- **Photos**: table rows slope across a photographed page, shifting amounts by one row. The table rebuild now levels
  rows by their own slope (the 21 photos went from 0.89 to 0.92 once the 9 read before the fix ran again). UVDoc page flattening made photos worse
  (95.9% → 90.2% of values in the text) and is off by default (`DX_UNWARP_MODEL`).
- **Long lists ended early**: asked for one-line JSON, Qwen3.5-4B often closed a list after its first item (a
  delivery note gave 1 of 12). That instruction is gone, and a list that stops well before the end of its table is
  asked for again.
- **Long replies were cut**: a 29-row bank statement needs over 6,000 output tokens. Pages now get 6,144 and a cut
  reply is asked again with 8,192 (the old retry repeated the same greedy reply).
- **Dates** like 07/01/1976 are read in the order the page's other dates show.

There is no Qwen3.5-4B run of the old flow (no layout, no crops) on this sample, so the earlier oracle figures are
not a before/after for the model: they measure how much of each value survives OCR, not what the model extracts.

**Speed on this CPU** (4 pages at once): layout 1.5 s and region OCR 5.4 s per scanned page (median), extraction
5.5 minutes per page (median, 18 at the 90th percentile, longest for 25 to 30-row statements): about 0.4 pages a
minute in all. Generation runs at about 13 tokens a second across the 4 pages. This is a test setup; a 12 GB GPU
is the target (docs/gpu.md), not measured here.

## Layout models and region crops (20 December 2026)

Same machine (4 cores, CPU only). Sample: 154 single-page test documents, every one of the 23 types in each of the
7 scan qualities where the dataset has it (`clean_digital` 23, `skew` 23, `clean_scan` 23, `noisy` 23, `low_res` 21,
`photo` 21, `fax` 20). Multi-page documents are not in the sample.

**Measure.** Share of the labelled values (4,636 strings, dates and numbers) whose text is present in the page text a
configuration produces: what the language model *can* read, independent of how a reader parses tables
(`tools/eval/coverage.py`). The rule-based stand-in reader used before cannot read the table blocks a layout model
produces (it scored 0.31 with any layout model and 0.95 without), so it is not used to compare layouts.

| Layout | Values in the text | Photo | Fax | Noisy | Clean scan | Pages/s (2 at once) |
|---|---|---|---|---|---|---|
| None (text geometry only) | 96.4% | 94.1% | 94.8% | 94.7% | 97.9% | 1.25 |
| PP-DocLayoutV4, no crops | 96.2% | 94.1% | 94.7% | 94.6% | 97.6% | 0.72 |
| **PP-DocLayoutV4 + region crops (default)** | 96.4% | **95.9%** | 94.4% | 95.1% | 97.5% | 0.39 |
| PP-DocLayoutV3 + region crops | **96.6%** | 95.6% | 94.8% | 95.3% | 97.9% | 0.35 |
| PP-DocLayoutV2 + region crops | 96.5% | 94.7% | 94.8% | 95.0% | 97.8% | 0.39 |
| Docling Heron + region crops | 96.2% | 95.9% | 93.5% | 94.2% | 97.6% | 0.28 |

What this shows:

- **Every model finds the same text** (within 0.4 points, about 18 of 4,636 values). Layout does not add text; it adds
  structure: regions, reading order and table cells, which the language model uses to pair labels with values.
- **Region crops help most on phone photos** (94.1% to 95.9%), where text is small and uneven across the page.
- **PP-DocLayoutV4 is the default**: tied on text, best on photos with Heron, and the newest PaddleOCR layout model
  (deformation-aware, reading order built in, Apache-2.0). PP-DocLayoutV2 scores higher on the public OmniDocBench
  layout benchmark (83.9 against 82.1, vendor figures); V2 and V3 stay one setting away
  (`DX_LAYOUT_MODEL=.../pp-doclayoutv2.onnx`).
- Not tested: DocLayout-YOLO (AGPL-3.0 code, unsuitable for a closed commercial product), Surya (non-commercial
  weights), RT-DocLayout (no weights published).

Three pipeline bugs found by this run, now fixed: the page header (often the sender's name and address on business
documents) was dropped as page furniture; a table found twice (one region inside another) was written twice; and on
photos and faxes the crops were cut at the wrong scale (images are never upscaled, so the crop scale now comes from
the render). A crop now replaces the full-page reading of its region only when it reads at least 90% as many
characters and is at least as sure, so crops can only add.

## Measured results (19 December 2026)

Machine: 4-core Intel Xeon at 2.1 GHz, 15 GB RAM, CPU only. Raw reports are in `docs/results/`.

**What ran for real:** PDFium rendering and text layer, PP-OCRv6 small OCR (ONNX Runtime 1.31), page model, table
grids, normalisation, grounding, schema validation and merge. **What did not:** the language model. Qwen3.5-4B,
the vision reader, the embedding model and the layout model could not be downloaded in the build environment (its
network policy refused Hugging Face, ModelScope and the Ollama registry). In their place the extraction step used the
oracle reader (`crates/eval/src/oracle.rs`): for each labelled value it answers with the best matching span of the
page text as the pipeline produced it (so OCR and layout errors still count). Layout ran without a model (text
geometry only). **These are not Qwen3.5-4B accuracy figures**; they show how much of each value survives the
non-LLM stages, an upper bound for a model reading the same text.

```bash
docextract eval oracle --dataset dataset --out preds-oracle --split test --concurrency 4
python dataset/eval/score_extraction.py --pred preds-oracle --split test
```

Test split, 828 documents, 868 pages, 32,334 labelled values:

| Measure | Result |
|---|---|
| Field F1 (precision / recall) | 0.965 (0.971 / 0.959) |
| By scan quality (F1) | clean digital 0.978, clean scan 0.968, skew 0.968, low resolution 0.964, noisy 0.940, fax 0.927, phone photo 0.924 |
| Layout family never seen in training (C) | 0.958, against 0.968 for A/B |
| Schema-valid outputs | 97.1% |
| Value box overlaps the labelled box (IoU at least 0.5) | 46.9% |
| Weakest types | passport 0.91, lab report 0.91 (values printed rounded), employment letter 0.92 |

The first run scored 0.913. It found pipeline bugs, now fixed: numbers like `1,003` on pages written with a decimal
comma were read as 1003 (the page's own numbers now settle the decimal mark); a value's box covered its whole line
rather than its words (grounding went from 3% to 47% overlap); and passport machine-readable lines kept OCR's O/0 and
B/8 mix-ups (now repaired by position and ICAO check digits: passports went from 0.84 to 0.91, the two MRZ lines
from 0.50 to 0.92 and 0.96). The oracle was also allowed to read a value down a column across lines, as a model
does, which lifted addresses.

Speed without the language model, 37 to 39 pages per run. "Pages/s" leaves out the oracle's own time (exact with one
document at a time, approximate above that); latency is per page:

| Concurrent documents | Scanned: pages/s | Scanned: p50 / p95 ms | Digital: pages/s | Digital: p50 / p95 ms |
|---|---|---|---|---|
| 1 | 1.22 | 715 / 1,435 | 31.1 | 28 / 47 |
| 2 | 1.10 | 1,643 / 2,725 | 26.7 | 57 / 136 |
| 4 | 1.02 | 3,919 / 5,465 | 15.6 | 177 / 319 |
| 8 | 0.99 | 6,729 / 12,068 | 13.4 | 398 / 614 |

OCR uses every core for one page, so on 4 cores more concurrent documents raise latency, not throughput. OCR is about
0.9 s of a scanned page and rendering about 70 ms. Recognising 16 lines per batch with width bucketing (now the
default) was 8% faster than the library default at the same accuracy (clean and noisy scans, same harness: 1.00 to
1.08 pages/s, F1 0.950 both). One OCR thread per page with four pages at once was slower (0.63 pages/s), and a larger
detection size was slower (0.83 pages/s) for a small accuracy gain (0.958).

Peak memory of the DocExtract process was 0.83 GB at concurrency 1 and 0.99 GB at concurrency 4. The language model
runs in its own process: Qwen3.5-4B Q4_K_M is a 2.7 GB file, so plan for about 4 to 5 GB with its vision projector
and context (estimate, not measured). Nothing in the pipeline needs a GPU.

### Classification

Measured on the 1,186 test pages (828 single documents, 80 look-alike documents that must come back `unknown`, and
48 merged PDFs holding 230 documents), from the page text the pipeline produced (real PDFium and PP-OCRv6). No
language model, embedding model or image model ran:

| Method | Page accuracy | Macro F1 | Look-alikes caught (precision / recall) | Merged PDFs split exactly | Time per page |
|---|---|---|---|---|---|
| Fast first pass, trained on the dev split (`crates/classify/src/fast.rs`) | 99.1% | 0.993 | 0.98 / 0.92 | 98.3% of documents (boundary F1 0.997) | 0.4 ms |
| Retrieval only: hashing embeddings and BM25 over the catalog | 90.0% | 0.915 | never answers unknown | 80.0% | 0.3 ms |

By scan quality the fast pass is 98.3% on clean digital pages and 99.3 to 100% on every degraded kind. Its 11
errors: 8 look-alike pages called a commercial invoice, 2 goods received notes called unknown, 1 look-alike called an
employment letter. It is sure about 85% of pages (1,008 of 1,186), and 99.2% of those are right; the other 15%
would go to the LLM, which was not measured. The dev and test splits come from the same generator, so expect lower
figures on real documents until it is trained on your own labelled pages.

```bash
docextract eval page-text --dataset dataset --out pages.jsonl --split dev,test
docextract eval classify-fast --dataset dataset --pages pages.jsonl --out preds-cls --baseline-out preds-cls-base
python dataset/eval/score_classification.py --pred preds-cls --split test --include-bundles
```

The language model's time per page has not been measured here and will dominate on CPU. Measure it with the full set:

```bash
scripts/pull_models.sh ./models && docker compose up -d
docextract eval predict --dataset dataset --out preds --task extract --split test
python dataset/eval/score_extraction.py --pred preds --split test
python dataset/eval/bench_speed.py --api http://localhost:8000 --concurrency 1,2,4,8 --limit 60 --out reports/speed.json
```

## Public datasets
`python dataset/public/download.py --list` shows them. CORD, FATURA, FinTabNet.c, DocLayNet and SIDTD can be used
commercially (with attribution or share-alike). FUNSD and XFUND are non-commercial, and SROIE and RVL-CDIP have
unclear terms; they download only with `--accept-licence <id>` and should stay out of anything shipped commercially.
