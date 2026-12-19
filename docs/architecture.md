# Architecture

DocExtract is a Rust workspace of independent stages. Each stage is a crate with its own tests; the orchestrator
combines them into the pipeline, and the server puts the pipeline behind an HTTP API.

```
                         ┌──────────────────────────── crates/server ────────────────────────────┐
 client ─HTTP─▶ handler ─▶ auth + rate limit ─▶ FairQueue (per-tenant round robin, bounded in pages)
                         │        │ async jobs ─▶ Store (SQLite / PostgreSQL) ─▶ poller (SKIP LOCKED)  │
                         │        ▼                                                               │
                         │   N workers ─▶ Engine (crates/orchestrator)                             │
                         └────────────────────────────────────────────────────────────────────────┘
 Engine, per document, page by page:
   ingest ─▶ render ─▶ (native text | ocr) ─▶ layout ─▶ tables ─▶ pagemap ─▶ extract ─▶ verify ─▶ reread
        └──────────── CPU pool (spawn_blocking, bounded) ──────────┘          └ llama.cpp servers (slot-limited) ┘
   ─▶ merge ─▶ result          classify/split for /process          crossdoc + cases for /cases
```

## Crates and what they own

| Crate | Input → output | Models |
|---|---|---|
| `contracts` | Shared types, `Stage` trait, `StageCtx` (cancellation, deadline), errors | |
| `ingest` | bytes → kind, hash, limits | |
| `render` | file → pages: native words, text-layer verdict, PNG | PDFium |
| `ocr` | PNG → words with boxes and confidence | PP-OCR (oar-ocr, ONNX Runtime) |
| `layout` | PNG → regions with kinds | Docling Heron (ONNX Runtime), optional |
| `tables` | words in a table region → rows, columns, cells | |
| `pagemap` | words + regions + tables → `PageModel` with ids, `PageText`, carry-over | |
| `llm` | chat requests → replies; grammar-forced JSON; log-probs; images | llama.cpp server |
| `embed` | text/image → vectors | llama.cpp embeddings, or built-in hashing |
| `schema` | JSON Schema → cited schema, leaves, field guide, rules, validator | |
| `extract` | page text + schema → draft values with citations | text LLM |
| `verify` | drafts → normalised, grounded, validated, scored fields | |
| `reread` | weak fields + page image → second reading, reconciled | vision LLM |
| `merge` | page results → document result | |
| `classify` | page text (+ image) → label, evidence, runner-up; fit check | text LLM, embeddings |
| `split` | pages → documents (segments) | embeddings, text LLM for unclear breaks |
| `crossdoc` | workflow + documents → flags, rules, case status | |
| `cases` | case assembly; job, blob, case and feedback storage | |
| `orchestrator` | the pipeline, CPU pool, page cache, fair queue, config | |
| `server` | HTTP API | |
| `eval` | dataset runner, calibration, case parity | |

Every stage that implements `Stage` has a JSON input and output with JSON Schemas
(`docextract contracts out/`), and `docextract stage <name>` runs one stage on JSON from stdin. So a stage can be
tested, replaced or run as its own service without touching the others.

## Concurrency

- **Handlers never compute.** They authenticate, count pages, enqueue and wait (sync) or return a job id (async).
- **FairQueue** holds jobs per tenant and serves tenants in turn. It is bounded in pages (`DX_QUEUE_PAGES`); a full
  queue answers `429` with `Retry-After` instead of letting latency grow without limit.
- **Workers** (`DX_WORKERS`) take jobs. Within a document, pages run in order, because each page passes carry-over
  (an open table's header, the last heading) to the next.
- **CPU stages** (render, OCR, layout) run on `spawn_blocking` behind a semaphore sized to the cores
  (`DX_CPU_WORKERS`), so they never block the async runtime or oversubscribe the CPU.
- **Model calls** go through `Limited`, a semaphore sized to the llama.cpp server's `--parallel` slots, so requests
  queue fairly and cancellably in DocExtract rather than inside the model server.
- **Cancellation and deadlines** travel in `StageCtx`: a client disconnect, `DELETE /v1/jobs/{id}`, a page timeout or
  the document timeout stops work at the next stage boundary or model call. A timed-out document returns the pages
  done so far with `partial: true`.
- **Page cache**: results are keyed by the page model's content hash, the schema hash, the mode and the model, so a
  re-sent file or a repeated page costs nothing.
- **Several nodes**: point them at one PostgreSQL. Async jobs are claimed with `FOR UPDATE SKIP LOCKED`; a janitor
  re-queues jobs a dead node left running.

## Why llama.cpp runs as separate servers

The models are large and CPU-bound. Running them as their own processes (one per model) keeps the API process
small and restartable, lets each model use its own thread count and batch slots, lets you scale the text model
independently (more replicas, a bigger machine), and lets you swap in any OpenAI-compatible server (vLLM, a hosted
endpoint) without code changes.
