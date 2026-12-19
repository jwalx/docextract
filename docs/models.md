# Models and licences

## Default: the open set

| Role | Model | Licence | Runs in |
|---|---|---|---|
| Extraction, classification decisions | Qwen3-4B-Instruct-2507 (GGUF Q4_K_M) | Apache-2.0 | llama.cpp server |
| Second look at weak fields | Qwen3-VL-4B-Instruct (GGUF Q4_K_M + mmproj) | Apache-2.0 | llama.cpp server |
| Classification retrieval | Qwen3-Embedding-0.6B (GGUF) | Apache-2.0 | llama.cpp server (`--embedding`) |
| OCR | PP-OCRv6 small (PaddleOCR) | Apache-2.0 | in-process, ONNX Runtime via oar-ocr |
| Layout (optional) | Docling Heron, RT-DETRv2 | Apache-2.0 | in-process, ONNX Runtime |
| PDF | PDFium | BSD-3-Clause / Apache-2.0 | in-process |

`scripts/pull_models.sh` fetches them (the layout model is exported with `tools/export/export_heron.py`, which also
checks the ONNX outputs against PyTorch). Any OpenAI-compatible server works for the three llama.cpp roles (vLLM,
another llama.cpp build, a hosted endpoint): set `DX_LLM_URL` and friends. The client uses `response_format` with a
JSON Schema for constrained decoding and `logprobs` for the confidence signal; servers without log-probabilities still
work (a neutral value is used).

## Optional: OCRia
`DX_MODEL_SET=ocria` with `DX_OCRIA_URL` uses LlamaIndex's OCRia as the vision model (`docker-compose.ocria.yml`).
Its licence allows free use only below a revenue or funding threshold and requires a commercial licence for products
that compete with LlamaIndex's document extraction, whatever the company's size. DocExtract is such a product, so
using OCRia needs an agreement with LlamaIndex. The server logs this when OCRia is selected.

## Changing models
- A bigger text model raises accuracy most; a smaller one speeds things up. Re-run the evaluation and the
  calibration after any change: confidences are model-specific.
- The grammar-safe schema works with any llama.cpp model; chat templates come from the GGUF (`--jinja`).
