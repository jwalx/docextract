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

## Public datasets
`python dataset/public/download.py --list` shows them. CORD, FATURA, FinTabNet.c, DocLayNet and SIDTD can be used
commercially (with attribution or share-alike). FUNSD and XFUND are non-commercial, and SROIE and RVL-CDIP have
unclear terms; they download only with `--accept-licence <id>` and should stay out of anything shipped commercially.
