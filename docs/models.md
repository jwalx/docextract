# Models and licences

## Default: the open set

| Role | Model | Licence | Runs in |
|---|---|---|---|
| Extraction, classification decisions, second look at weak fields | Qwen3.5-4B (GGUF Q4_K_M + mmproj), thinking off | Apache-2.0 | llama.cpp server |
| Classification retrieval | Qwen3-Embedding-0.6B (GGUF) | Apache-2.0 | llama.cpp server (`--embedding`) |
| OCR | PP-OCRv6 small (PaddleOCR 3.7) | Apache-2.0 | in-process, ONNX Runtime via oar-ocr |
| Layout (optional) | Docling Heron, RT-DETRv2 | Apache-2.0 | in-process, ONNX Runtime |
| PDF | PDFium | BSD-3-Clause / Apache-2.0 | in-process |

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
| Layout | Docling heron-101, egret medium/large/xlarge; PP-DocLayoutV4 | more accurate, slower; need an ONNX export | Apache-2.0 |

Which reader is best on crops, and at what CPU cost, is measured with `docextract eval predict` on the dataset;
choose the default from that run. Models not used: jina-embeddings-v5 (CC BY-NC, not for a commercial product).

`scripts/pull_models.sh` fetches them (the layout model is exported with `tools/export/export_heron.py`, which also
checks the ONNX outputs against PyTorch). Any OpenAI-compatible server works for the three llama.cpp roles (vLLM,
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
