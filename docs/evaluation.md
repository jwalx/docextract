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
| Field F1 (precision / recall) | 0.964 (0.970 / 0.958) |
| By scan quality (F1) | clean digital 0.978, clean scan 0.965, skew 0.966, low resolution 0.962, noisy 0.938, fax 0.927, phone photo 0.923 |
| Layout family never seen in training (C) | 0.958, against 0.967 for A/B |
| Schema-valid outputs | 97.1% |
| Value box overlaps the labelled box (IoU at least 0.5) | 46.9% |
| Weakest types | passport 0.84 (MRZ lines), lab report 0.91 (values printed rounded), employment letter 0.92 |

The first run scored 0.913. It found two pipeline bugs, now fixed: numbers like `1,003` on pages written with a
decimal comma were read as 1003 (the page's own numbers now settle the decimal mark), and a value's box covered its
whole line rather than its words. Grounding went from 3% to 47% overlap. The oracle was also allowed to read a
value down a column across lines, as a model does, which lifted addresses.

Speed without the language model, 37 to 39 pages per run, per-page latency from start of page to result:

| Concurrent documents | Scanned: pages/s | Scanned: p50 / p95 ms | Digital: pages/s | Digital: p50 / p95 ms |
|---|---|---|---|---|
| 1 | 1.04 | 835 / 1,843 | 27.7 | 33 / 50 |
| 2 | 0.99 | 1,762 / 3,795 | 37.1 | 49 / 81 |
| 4 | 0.93 | 3,520 / 8,793 | 34.6 | 97 / 138 |
| 8 | 0.94 | 6,680 / 13,525 | 34.4 | 169 / 251 |

OCR already uses every core for one page, so on 4 cores more concurrent documents raise latency and not throughput.
Peak memory of the DocExtract process was 0.83 GB at concurrency 1 and 0.99 GB at concurrency 4. The language
model runs in its own process: Qwen3.5-4B Q4_K_M is a 2.7 GB file, so plan for about 4 to 5 GB with its vision
projector and context (estimate, not measured). Nothing in the pipeline needs a GPU.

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
