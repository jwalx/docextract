# Models and licences

## Default: the open set

| Role | Model | Licence | Runs in |
|---|---|---|---|
| Extraction, classification decisions, second look at weak fields | Qwen3.5-4B (GGUF Q8_0 + mmproj F16), thinking off | Apache-2.0 | llama.cpp server |
| Classification retrieval | Qwen3-Embedding-0.6B (GGUF) | Apache-2.0 | llama.cpp server (`--embedding`) |
| OCR | PP-OCRv6 small (PaddleOCR 3.7) | Apache-2.0 | in-process, ONNX Runtime via oar-ocr |
| Layout | PP-DocLayoutV4 (PaddleOCR 3.7, December 2026): regions, reading order, warped pages | Apache-2.0 | in-process, ONNX Runtime via oar-ocr |
| PDF | PDFium | BSD-3-Clause / Apache-2.0 | in-process |

Each layout region with text is cropped from a 300 dpi render and read by OCR on its own; the crop replaces the
full-page reading of that region only when it reads as much text and is as sure. The second look crops the whole
layout region around a weak field, so the model sees the label next to the value.

Qwen3.5 (February and March 2026) is natively multimodal, so one 4B model reads both the page text and the crops
for the second look. That saves the RAM of a second model. Qwen3.5 answers with a thinking block unless
`enable_thinking` is false; DocExtract sends that flag (`DX_LLM_THINKING=false`) because grammar-forced extraction
wants the answer directly.

### Options, by the same interfaces

| Role | Option | Why | Licence |
|---|---|---|---|
| Text model | Qwen3.5-2B / Qwen3.5-9B (`LLM_SIZE`) | faster / more accurate | Apache-2.0 |
| OCR | PP-OCRv6 medium (`OCR_SIZE=medium`) | PaddleOCR reports +4.6 detection Hmean and +5.1 recognition accuracy over PP-OCRv5 server; about 3x slower than small on ONNX Runtime | Apache-2.0 |
| Second look | PaddleOCR-VL-1.6 (0.9B, May 2026, `VLM=paddleocr-vl`, compose profile `reader`) | dedicated document reader with an official GGUF for llama.cpp, OmniDocBench v1.6 96.33 (vendor figure). PaddleOCR-VL-1.8 (December 2026) reports 97.44; its own server needs an NVIDIA GPU, so use it only once a CPU build (GGUF) is available | Apache-2.0 |
| Second look | GLM-OCR (0.9B) | dedicated reader, OmniDocBench v1.5 94.62 (vendor figure); served by vLLM, SGLang or Ollama | MIT weights, Apache-2.0 code |
| Layout | PP-DocLayoutV2 / V3 (`DX_LAYOUT_MODEL`), Docling Heron (official ONNX, `DX_LAYOUT_MODEL_NAME=heron`) | measured side by side in docs/evaluation.md: same text found, V4 best on photos | Apache-2.0 |
| Photo flattening | UVDoc (`DX_UNWARP_MODEL`, from oar-ocr's model registry) | off by default: on our phone photos it lowered the share of values found in the text from 95.9% to 90.2% | check the model card before shipping |
| Text model size | Qwen3.5-4B Q4_K_M (`LLM_QUANT=Q4_K_M`) | 2.7 GB instead of 4.5 GB, for 8 GB cards; Q8_0 is the default because it stays closest to the full model on exact numbers and names | Apache-2.0 |

Which reader is best on crops, and at what CPU cost, is measured with `docextract eval predict` on the dataset;
choose the default from that run. Models not used: jina-embeddings-v5 (CC BY-NC, not for a commercial product).

`scripts/pull_models.sh` fetches them, checking SHA-256 sums for the layout and OCR models and for the default
Qwen3.5-4B files. Why Q8_0 and how the models share one 12 GB GPU: docs/gpu.md. Any OpenAI-compatible server works for the three llama.cpp roles (vLLM,
another llama.cpp build, a hosted endpoint): set `DX_LLM_URL` and friends. The client uses `response_format` with a
JSON Schema for constrained decoding and `logprobs` for the confidence signal; servers without log-probabilities still
work (a neutral value is used).

## Optional: OCRia
OCRia-nano (8.1M parameters in 1.0, 32M in 1.5, CPU only) uses the same modified OpenRAIL-M weights licence: free
below $2M revenue and $2M funding, but its competing-product clause bars rival document parsing, OCR or extraction
services whatever the size, so DocExtract can use it only under a commercial licence from LlamaIndex. It is not wired
in.

`DX_MODEL_SET=ocria` with `DX_OCRIA_URL` uses LlamaIndex's OCRia as the vision model (`docker-compose.ocria.yml`).
Its licence allows free use only below a revenue or funding threshold and requires a commercial licence for products
that compete with LlamaIndex's document extraction, whatever the company's size. DocExtract is such a product, so
using OCRia needs an agreement with LlamaIndex. The server logs this when OCRia is selected.

## Changing models
- A bigger text model raises accuracy most; a smaller one speeds things up. Re-run the evaluation and the
  calibration after any change: confidences are model-specific.
- The grammar-safe schema works with any llama.cpp model; chat templates come from the GGUF (`--jinja`).
