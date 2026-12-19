# Configuration and operations

Settings come from `docextract.toml` (optional) and `DX_*` environment variables (which win). Server-only settings
are command-line flags with environment equivalents.

## Engine settings

| Variable | Default | |
|---|---|---|
| `DX_MODE` | `accurate` | default mode; requests can override |
| `DX_MODEL_SET` | `open` | `ocria` uses OCRia as the vision model (licence: see models.md) |
| `DX_REVIEW_THRESHOLD` | `0.75` | below this a field is re-read (accurate) or sent to review |
| `DX_RENDER_DPI` | `200` | resolution for OCR, layout and crops |
| `DX_MAX_PAGES`, `DX_MAX_BYTES` | `200`, 50 MB | input limits |
| `DX_PAGE_TIMEOUT_SECS`, `DX_DOCUMENT_TIMEOUT_SECS` | `300`, `3600` | deadlines; a document past its deadline returns `partial` |
| `DX_CPU_WORKERS` | cores | threads for render, OCR and layout |
| `DX_LLM_URL`, `DX_LLM_MODEL`, `DX_LLM_SLOTS` | `http://127.0.0.1:8081`, …, `2` | text model server; slots = its `--parallel` |
| `DX_LLM_API_KEY` | | sent to model servers that need one |
| `DX_LLM_THINKING` | `false` | sent as `chat_template_kwargs.enable_thinking`; Qwen3.5 thinks unless told not to |
| `DX_LLM_VISION` | `true` | the text model (Qwen3.5, started with `--mmproj`) also does the second look |
| `DX_VLM_URL`, `DX_VLM_MODEL`, `DX_VLM_SLOTS` | unset, `paddleocr-vl-1.6`, `1` | separate reader for the second look; with neither this nor `DX_LLM_VISION` the second look is off |
| `DX_OCRIA_URL`, `DX_OCRIA_MODEL` | unset | with `DX_MODEL_SET=ocria` |
| `DX_EMBED_URL`, `DX_EMBED_MODEL`, `DX_EMBED_DIMS` | unset | embeddings; unset uses the built-in hashing embedder |
| `DX_OCR_MODEL_DIR` | unset | `det.onnx`, `rec.onnx`, `dict.txt` |
| `DX_OCR_BATCH`, `DX_OCR_WIDTH_BUCKETING`, `DX_OCR_THREADS`, `DX_OCR_DET_MAX_SIDE` | `16`, `true`, all cores, as rendered | OCR tuning; the defaults were the fastest at equal accuracy on the dataset's scans |
| `DX_CLASSIFIER_MODEL` | unset | fast first-pass classifier (see classification.md); confident pages skip the LLM |
| `DX_LAYOUT_MODEL` | unset | Heron ONNX file |
| `DX_PDFIUM_PATH` | system | `libpdfium.so` or its directory |
| `ORT_DYLIB_PATH` | | `libonnxruntime.so` (for OCR and layout) |
| `DX_CATALOG`, `DX_WORKFLOWS_DIR` | `catalog/types.yaml`, `workflows` | |
| `DX_CACHE_PAGES` | `10000` | page-result cache entries; 0 turns it off |
| `DX_CALIBRATION` | unset | calibration JSON from `docextract eval calibrate` |

## Server settings

| Flag / variable | Default | |
|---|---|---|
| `--bind` / `DX_BIND` | `0.0.0.0:8000` | |
| `--database-url` / `DX_DATABASE_URL` | `sqlite://docextract.db?mode=rwc` | `postgres://…` for several nodes |
| `--api-keys` / `DX_API_KEYS` | empty (auth off) | `tenant:key,…` or `tenant:sha256:<hex>` (keys are held only as hashes) |
| `--workers` / `DX_WORKERS` | `4` | documents processed at once |
| `--queue-pages` / `DX_QUEUE_PAGES` | `1000` | pages allowed to wait before `429` |
| `--requests-per-minute` / `DX_REQUESTS_PER_MINUTE` | `600` | per tenant |
| `DX_LOG` | `info` | e.g. `info,dx_orchestrator=debug`; `--json-logs` for JSON lines |

`docextract info` prints the effective configuration and which models are active or missing.

## Sizing on CPU

Estimates, not measurements (measure with `dataset/eval/bench_speed.py`):
- The text model dominates. Qwen3.5-4B Q4_K_M on 8 modern cores generates on the order of 10–20 tokens/s per slot; a
  page with 20–40 fields needs a few hundred output tokens, so roughly half a minute to a minute per page in
  accurate mode, more with second looks.
- Throughput scales with model slots and replicas, not API workers. Give the text model most cores
  (`--threads`), use 2 slots per server, and add replicas (Kubernetes) for more pages per minute.
- `quick` mode skips second looks; Qwen3.5-2B (`LLM_SIZE=2B`) trades accuracy for speed; Qwen3.5-9B does the opposite.
- The page cache makes resubmitted files and repeated pages (cover sheets, terms pages) free.

## Security
- API keys: give each client its own; rotate by adding the new key, then removing the old.
- Files are processed in memory; async jobs store the file (base64) and the result in the database until you
  delete them. Put the database on encrypted storage and set a retention job if documents are sensitive.
- The model servers should not be reachable from outside the deployment network.
- Run the container as the non-root user it ships with (the default).
