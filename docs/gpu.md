# Running on one 12 GB GPU

This is the deployment plan for a client with a single 12 GB NVIDIA card
(RTX 3060 12 GB, RTX 4070, RTX 5070, A2000 12 GB and similar). Everything that
benefits from the GPU runs on it; embeddings stay on the CPU.

```
OCR_SIZE=medium scripts/pull_models.sh ./models
DX_API_KEYS=me:change-me docker compose -f docker-compose.gpu.yml up -d
```

`Dockerfile.gpu` builds DocExtract against the CUDA build of ONNX Runtime and
sets `DX_DEVICE=cuda:0`, so the layout model and PP-OCRv6 run on the card.
`docker-compose.gpu.yml` starts Qwen3.5-4B in llama.cpp with every layer on the
card.

## Measure it on your card

One command starts the stack, then measures accuracy and speed and writes
`bench-report/summary.md`:

```bash
export DX_API_KEYS=me:a-long-random-key
scripts/gpu_bench.sh                        # test split: accuracy, speed at 1, 4 and 8 at once, card memory
scripts/gpu_bench.sh --public --own ~/samples
```

| Part | What it measures | Needs |
|---|---|---|
| always | extraction accuracy (field F1 by scan quality), classification and splitting accuracy on the 956 test files, speed at 1, 4 and 8 requests at once, peak card memory | `pip install -r dataset/requirements.txt` and poppler-utils, to render the test documents the first time |
| `--public` | field F1 on CORD v2 receipts, real phone photos (CC BY 4.0) | `pip install pyarrow` |
| `--own DIR` | your files through `/v1/process`: pages a minute, how many came back unknown or with fields for review, and every result to check by eye | nothing; no answers are needed |

`--api URL` uses a server that is already running, and `--no-synthetic` skips
the test split. Nothing is sent anywhere except the model and dataset
downloads. Without a trained fast classifier (`DX_CLASSIFIER_MODEL`) the
language model classifies every document; on this project's CPU that path got
94 of 96 test files right.

## What runs where

| Step | Model | Device | Why |
|---|---|---|---|
| Layout | PP-DocLayoutV4 (ONNX, ~137 MB) | GPU | finds regions and reading order; regions are cropped and read one by one |
| OCR | PP-OCRv6 small or medium (ONNX) | GPU | each layout region is cropped at 300 dpi and read on its own |
| Extraction, classification | Qwen3.5-4B, Q8_0 GGUF | GPU (llama.cpp) | strict JSON through a grammar built from the schema |
| Second look at weak fields | Qwen3.5-4B vision projector (F16) | GPU (same server) | sees the crop of the layout region that holds the field |
| Embeddings | small embedding GGUF | CPU | tiny, keeps the card free |

## Why Q8_0

Q8_0 is the 8-bit build of Qwen3.5-4B. It stays within measurement noise of
the full 16-bit model on published benchmarks, while Q4_K_M loses a little on
exact copying of numbers and names, which is what extraction depends on. At
4.5 GB it still leaves room on a 12 GB card for eight parallel requests, so
there is no reason to give up accuracy. `LLM_QUANT=Q4_K_M` is the option for
8 GB cards.

## Memory budget (estimate, not measured: no GPU was available while writing)

| Item | GB |
|---|---|
| Qwen3.5-4B Q8_0 weights | 4.5 |
| Vision projector, F16 | 0.7 |
| KV cache, 98,304 tokens shared by 8 sequences (12,288 each, so a 30-row bank statement fits), q8_0 (only 8 of the 32 layers keep a KV cache; the rest are linear-attention layers with a small fixed state) | ~1.6 |
| llama.cpp compute buffers (batch 2048, ubatch 512) | ~1.0 |
| CUDA context, two processes | ~0.8 |
| PP-DocLayoutV4 + PP-OCRv6 medium, weights and activations at batch 64 | ~1.5 |
| **Total** | **~10.1** |

That leaves about 2 GB of headroom. On the host side, llama.cpp keeps a prompt cache
in RAM of up to 8 GB by default; the compose file caps it at 2 GB (`--cache-ram 2048`),
and sets `MALLOC_ARENA_MAX=2`: in our CPU test the server's memory grew past 12 GB
and it was killed; with both settings it stayed flat at about 7.6 GB. If the card runs out, lower
`DX_OCR_BATCH` first (64 → 32), then `--parallel` and `--ctx-size` together
(8 → 6 and 98304 → 73728).

## Concurrency

- llama.cpp runs 8 sequences with continuous batching. DocExtract uses 6 for
  extraction (`DX_LLM_SLOTS`) and 2 for second looks (`DX_VLM_SLOTS`), so a
  burst of weak fields never starves extraction.
- Each page prompt is about 1,500 to 3,000 tokens and the JSON answer 300 to
  800 for an ordinary page, but about 5,250 for a group of 25 statement rows
  (about 210 tokens a row, because every value carries its citation), so 8
  sequences of 12,288 tokens each cover the largest pages. A page may write up to 6,144 tokens, and a reply cut there is asked again with 8,192: a 29-row bank statement needed more than 6,144 in our test.
- `DX_WORKERS=8` pages are prepared at once; layout and OCR batch regions
  across them on the card.
- Long documents: pages are prepared in order (each needs the previous page's
  table columns), but up to `DX_PAGE_PARALLELISM=6` pages of one document are
  read by the model at once. A table of more than 25 rows is read in groups of
  25 rows (`max_rows_per_call`), so no reply runs past its output limit.
  Values that an early group cites only from the table's rows (a running
  balance read as the closing balance) are dropped; totals come from the
  summary lines or the last group.
- A 50-page statement of about 45 rows a page is about 90 groups of rows and
  roughly 470,000 output tokens. At the 250 to 400 tokens a second estimated
  below, that is about 20 to 30 minutes on a 12 GB card, inside the one-hour
  document limit. This is an estimate from the CPU run in
  [evaluation.md](evaluation.md#long-bank-statement-22-december-2026), not a
  measurement on a GPU.
- 500 to 1000 pages: see [long-documents.md](long-documents.md). Today such a
  document is refused (200-page and 50 MB limits) and would run past the
  one-hour limit.

## Expected speed (estimate)

Measured on this project's CPU-only machine (4 cores, no GPU): layout plus
region OCR takes about 1.5 to 7 s per scanned page, and Qwen3.5-4B generates
about 7 tokens a second, so a page in accurate mode takes 2 to 3 minutes. That
is too slow for production and is only used for testing.

On a 12 GB card, from published llama.cpp numbers for 4B models at 8 bits,
one sequence generates roughly 60 to 90 tokens a second and 8 sequences
together roughly 250 to 400. With layout and OCR on the card (tens of
milliseconds per page), a page should take about 5 to 10 s on its own and the
server should sustain roughly 1 to 2 pages a second. Measure on the client's
card with `scripts/gpu_bench.sh` (above)
before promising numbers.

## Settings

| Variable | GPU default | Meaning |
|---|---|---|
| `DX_DEVICE` | `cuda:0` | `cpu`, `cuda` or `cuda:N` for layout and OCR |
| `DX_LAYOUT_MODEL` | `/models/layout/pp-doclayoutv4.onnx` | PP-DocLayoutV2/V3/V4 or Docling Heron ONNX |
| `DX_LAYOUT_MODEL_NAME` | `auto` | picks the family from the file name; set `PP-DocLayoutV4`, `PP-DocLayoutV2` or `heron` to force it |
| `DX_OCR_BY_REGION` | `true` | crop each text region and read it on its own |
| `DX_OCR_BATCH` | `64` | text lines recognised per batch |
| `DX_LLM_SLOTS` / `DX_VLM_SLOTS` | `6` / `2` | parallel requests to llama.cpp |
| `DX_PAGE_PARALLELISM` | `6` | pages of one document read by the model at once |
