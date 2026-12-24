# DocExtract

Layout-aware extraction of any document into **strict JSON**, on **CPU**, one page at a time, with document
classification that uses an LLM's knowledge instead of a trained image classifier, and cross-document checks for
workflows that need several documents to agree.

- **Accurate first.** Every value carries the ids of the lines it came from, is checked against the page text,
  normalised, validated against your JSON Schema and business rules, and scored. Weak fields get a second,
  independent look by a small vision model on a high-resolution crop.
- **Strict JSON.** The LLM is forced into your schema by grammar-constrained decoding, and everything is checked
  afterwards against the full schema. The output always has your schema's shape and types; a value that cannot be
  trusted is `null` with the reason, never a guess.
- **Any document, any workflow.** A document type is a catalog entry and a JSON Schema, not a training run.
  Workflows (KYC, three-way match, medical claim, export shipment, loan file) say which documents a case needs and
  which values they must share; DocExtract flags matches, mismatches and missing values across documents.
- **Rust, modular, production-ready.** 22 crates, each a stage you can build, test and run on its own; an HTTP API
  with API keys, rate limits, a bounded fair queue, async jobs that survive restarts, idempotency keys, cancellation,
  metrics, and multi-node operation on PostgreSQL.
- **Open models by default.** Everything in the default set is Apache-2.0 or MIT. OCRia is available as an optional
  setting (its licence needs a commercial agreement for extraction products).

> Design document: *DocExtract: design and build plan* (shared separately). This README covers how to run and work
> on the code; [`docs/`](docs) has the details.

## How it works

```
file ─▶ ingest ─▶ for each page, in order:
                    render (PDFium) ─▶ deskew scans ─▶ layout (PP-DocLayoutV4: regions, reading order)
                    ─▶ native text if trustworthy, else OCR (PP-OCRv6) of each region's crop
                    ─▶ tables ─▶ page model + page text with line ids
                    ─▶ extract (Qwen3.5-4B, grammar-forced cited JSON)
                    ─▶ verify (normalise, ground, schema, rules, confidence)
                    ─▶ second look at weak fields (Qwen3.5-4B on the region's crop) [accurate mode]
               ─▶ merge pages ─▶ document result ─▶ (cases) cross-document checks
```

Classification (`/v1/classify`, `/v1/process`): retrieval ranks the catalog with three independent signals (text
embeddings, keywords, page look) fused by reciprocal rank fusion; the LLM picks among the top 5 plus their known
look-alikes, or `unknown`, citing the lines that prove it; after extraction a fit check confirms the label or swaps to
the runner-up when its key fields fit far better. See [docs/classification.md](docs/classification.md).

## Quick start (Docker, CPU)

```bash
scripts/pull_models.sh ./models          # GGUF models + OCR models (see docs/models.md)
DX_API_KEYS=me:$(openssl rand -hex 24) docker compose up -d
curl -s localhost:8000/healthz
```

```bash
# Extract with a catalog type
curl -s -H "X-API-Key: <key>" -F file=@invoice.pdf -F type=invoice localhost:8000/v1/extract | jq .data

# ... or with your own schema
curl -s -H "X-API-Key: <key>" -F file=@form.png -F schema="$(cat my_schema.json)" localhost:8000/v1/extract

# Split, classify and extract everything in a file
curl -s -H "X-API-Key: <key>" -F file=@scanned_stack.pdf localhost:8000/v1/process | jq '.segments[] | {pages, label}'

# A workflow case
curl -s -H "X-API-Key: <key>" -H 'content-type: application/json' \
     -d '{"workflow":"supplier_payment","case_date":"2026-08-01"}' localhost:8000/v1/cases
curl -s -H "X-API-Key: <key>" -F file=@po.pdf      localhost:8000/v1/cases/<id>/documents
curl -s -H "X-API-Key: <key>" -F file=@invoice.pdf localhost:8000/v1/cases/<id>/documents
curl -s -H "X-API-Key: <key>" localhost:8000/v1/cases/<id> | jq '{status, flags: [.flags[] | {concept, status}]}'
```

The full API is in [docs/api.md](docs/api.md).

## A result (abridged example)

```json
{
  "document_id": "b3:9f2c…",
  "data": {"invoice_number": "INV-2026-12282", "invoice_date": "2026-07-28", "total": 5829.11, "po_reference": "PO-2026-3834"},
  "fields": {
    "total": {"value": 5829.11, "raw_text": "TOTAL | INR 5,829.11", "page": 1, "line_ids": ["B6.3"],
              "bbox": [312.0, 610.2, 512.4, 622.0], "confidence": 0.97, "method": "text",
              "signals": {"grounding": 1.0, "ocr": 1.0, "token_prob": 0.99, "layout": 1.0, "citation": 1.0}, "issues": []}
  },
  "needs_review": [],
  "validation": {"schema_valid": true, "schema_errors": [], "checks": []},
  "pages": [{"number": 1, "text_source": "native", "blocks": 9, "rereads": 0, "warnings": []}],
  "mode": "accurate", "model_set": "open", "partial": false
}
```

## Build from source

Rust 1.97 or later.

```bash
cargo test --workspace                       # 76 tests; scripted models, no model files needed
cargo build --release -p docextract          # default features: pdfium, oar (OCR), onnx (layout)
```

Runtime libraries: PDFium (`DX_PDFIUM_PATH`) and ONNX Runtime (`ORT_DYLIB_PATH`). The Docker image takes both
from their official PyPI wheels; locally, `pip download pypdfium2 onnxruntime` and unzip, or see
[docs/development.md](docs/development.md).

```bash
docextract pages invoice.pdf                 # what the LLM will read, with line ids (no LLM needed)
docextract extract invoice.pdf --type invoice -o out.json
docextract process stack.pdf
docextract case --workflow kyc_onboarding --date 2026-09-01 id.jpg bill.pdf statement.pdf
docextract serve
docextract info                              # which models are configured, what is missing
```

## Repository layout

| Path | What |
|---|---|
| `crates/contracts` | Shared types (page model, fields, results, cases), the `Stage` trait, errors |
| `crates/ingest`, `render`, `ocr`, `layout`, `tables`, `pagemap` | From a file to a page model and page text with line ids |
| `crates/llm`, `embed` | llama.cpp client (grammar-forced JSON, log-probs, vision), embeddings |
| `crates/schema` | Your JSON Schema compiled to the cited, grammar-safe schema, field guide, rules |
| `crates/extract`, `verify`, `reread`, `merge` | Extraction, checking and scoring, the second look, page merge |
| `crates/classify`, `split` | Catalog, retrieval, LLM decision, fit check; splitting multi-document files |
| `crates/crossdoc`, `cases` | Workflows, cross-document comparison, case status; job and case storage |
| `crates/orchestrator` | The pipeline, CPU pool, page cache, fair queue, configuration |
| `crates/server` | The HTTP API |
| `crates/eval`, `testkit` | Evaluation runner and calibration; test helpers |
| `bin/docextract` | The command line |
| `catalog/`, `schemas/`, `workflows/` | 44 document types (26 with their own schema; the others are recognised and get the generic fields), 5 workflows |
| `dataset/` | Test dataset: gold data, cases, generator, scorers, public-dataset download scripts |
| `deploy/`, `Dockerfile`, `docker-compose*.yml` | Deployment |
| `tools/export`, `tools/report`, `scripts/` | Model export, report formatting, model download |

## Status

What is verified, and what is not yet:

| | |
|---|---|
| Unit, property and integration tests for every stage (scripted models) | passing |
| Pipeline end to end on an image with scripted models, API end to end (sync, async, idempotency, cases) | passing |
| Real dataset PDFs through the full pipeline, language model replaced by an oracle | 755/762 gold values (99.1%) across 23 types; the misses are values not printed on the page |
| Fax TIFF (CCITT G4) and image inputs decode and reach OCR | checked on dataset samples |
| Case logic against the dataset's reference implementation, on gold data | 130/130 case statuses, 958/958 flags, 312/312 rules |
| Test split (828 documents, all scan qualities) with real PDFium and PP-OCRv6 OCR, language model replaced by an oracle | field F1 0.965; 1.2 scanned and 31 digital pages/s on 4 CPU cores; under 1 GB RAM. Classification without an LLM: 99.1% of pages ([details](docs/evaluation.md#measured-results-19-december-2026)) |
| Real Qwen3.5-4B (8-bit) with PP-DocLayoutV4, region crops and the vision second look, 154-page sample of all 23 types and 7 scan qualities | field F1 0.969 (precision 0.972, recall 0.966); photos 0.92, every other scan quality 0.97 to 0.98 ([details](docs/evaluation.md#qwen35-4b-real-model-layout-first-flow-21-december-2026)). On 4 CPU cores about 0.4 pages a minute; GPU not measured |
| Layout models (PP-DocLayoutV4, V3, V2, Heron) and region crops, 154-page sample of every type and scan quality | all find the same text (96.2 to 96.6% of labelled values); crops lift phone photos from 94.1% to 95.9% ([details](docs/evaluation.md#layout-models-and-region-crops-20-december-2026)) |
| One 12 GB GPU | memory plan and compose file ready ([docs/gpu.md](docs/gpu.md)); not run on a GPU yet: `scripts/gpu_bench.sh` measures accuracy and speed on the card in one run |

## Documentation

- [Architecture](docs/architecture.md): modules, data flow, concurrency
- [Extraction pipeline](docs/pipeline.md): every step in detail, confidence, strict JSON
- [Classification](docs/classification.md): how it works and why it beats a CNN classifier
- [Workflows and cases](docs/workflows.md): workflow format, comparison kinds, rule language
- [API](docs/api.md) · [Configuration and operations](docs/operations.md) · [Models and licences](docs/models.md)
- [Evaluation](docs/evaluation.md) · [Development](docs/development.md)

## Licence

MIT for the code (see [LICENSE](LICENSE)). Models keep their own licences: see [docs/models.md](docs/models.md).
The test dataset's handwriting fonts are under the SIL Open Font Licence (`dataset/generator/fonts`); public
datasets are downloaded by script, each under its own terms, and the non-commercial ones are opt-in.
