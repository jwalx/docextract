# HTTP API

All `/v1` routes need an API key in `X-API-Key` (or `Authorization: Bearer`), unless the server runs without keys
(development only). Keys map to tenants; each tenant has its own rate limit and its own fair share of the queue.
Errors are `{"error": {"code", "message"}}` with a meaningful status.

## Documents

### `POST /v1/extract`
Multipart form:

| Field | |
|---|---|
| `file` | PDF, PNG, JPEG, TIFF, WebP or BMP |
| `type` | a catalog type id (`GET /v1/catalog`), or |
| `schema` | your JSON Schema (draft 2020-12) as text |
| `mode` | `accurate` (default) or `quick` |
| `pages` | `1,2,5` to extract only some pages |
| `async` | `true` to return `202 {"job_id"}` at once |

Header `Idempotency-Key`: a repeated async request with the same key returns the same job.

Returns an `ExtractionResult` (`data`, `fields`, `needs_review`, `validation`, `pages`, `timings_ms`, `partial`…).

### `POST /v1/classify`
`file`, optional `mode`. Splits the file into documents and classifies each:
`{"document_id", "segments": [{"pages", "label", "classification": {"label", "confidence", "method", "evidence",
"reason", "runner_up", "candidates", "needs_review"}}], "breaks": [...]}`.

### `POST /v1/process`
`file`, optional `mode`. Split, classify and extract every document:
`{"document_id", "segments": [{"pages", "label", "classification", "data", "result"}]}`.

### Jobs
- `GET /v1/jobs/{id}` → `{"job_id", "kind", "status": queued|running|succeeded|failed|cancelled, "result", "error"}`
- `DELETE /v1/jobs/{id}` cancels a queued or running job.

## Cases
- `POST /v1/cases` `{"workflow": "supplier_payment", "case_date": "2026-08-01"}` → `201 {"case_id"}`
- `POST /v1/cases/{id}/documents` multipart `file` (+ optional `slot`, `mode`): the file is split, classified and
  extracted; each document found joins the case. Returns the updated case result (add `?full=true` to include every
  document's extraction).
- `GET /v1/cases/{id}` → `CaseResult`:
  `{"status", "slots": {slot: filled|missing|not_provided|duplicate}, "completeness": {"missing_required",
  "unknown_documents", "extra_documents"}, "flags": [{"concept", "kind", "status", "severity", "confirmed",
  "warnings", "disagreeing_documents", "missing_in", "values": [{"document", "slot", "field", "value", "page",
  "bbox", "confidence"}]}], "rules": [{"rule", "passed", "error"}], "documents": [...]}`

## Other
- `GET /v1/catalog`, `GET /v1/workflows`, `GET /v1/info` (version and configured models)
- `POST /v1/feedback` `{"document_id", "kind", "payload"}` records a correction
- `GET /healthz` (liveness), `GET /readyz` (database and queue), `GET /metrics` (Prometheus:
  `dx_jobs_total{kind,status}`, `dx_job_seconds{kind}`, `dx_queue_pages`)

## Status codes
`400` bad request · `401` key missing or wrong · `415` unsupported file · `422` invalid document or schema ·
`429` queue full or rate limited (with `Retry-After`) · `503` a model is unavailable · `504` timed out.

Machine-readable schemas of every request and response: `docextract contracts out/`.
