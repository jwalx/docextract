# Development

## Build and test

```bash
cargo test --workspace                      # every stage, the pipeline and the API, with scripted models
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo fmt --all
```

Model features: `pdfium` (PDFs), `oar` (PP-OCR), `onnx` (Heron layout). They are on by default in the `docextract`
binary and off in library crates. They load native libraries at run time, so building needs no model files:

```bash
pip download --no-deps pypdfium2 onnxruntime && for f in *.whl; do python -m zipfile -e "$f" libs; done
export DX_PDFIUM_PATH=$PWD/libs/pypdfium2_raw/libpdfium.so
export ORT_DYLIB_PATH=$(ls $PWD/libs/onnxruntime/capi/libonnxruntime.so*)
```

## Working on one stage
Each crate is independent: its tests use small hand-built inputs and scripted models (`dx_llm::ScriptedModel`, which
records every request so prompts can be checked). Stages that implement `dx_contracts::Stage` also run alone:

```bash
docextract pages invoice.pdf --json > page.json             # a real page model
docextract stage pagemap --input pagemap_input.json
docextract stage verify  --input verify_input.json          # {"page", "schema", "drafts"}
docextract contracts out/                                   # JSON Schemas of every stage's input and output
```

## Adding a document type
1. Write its JSON Schema in `schemas/` (draft 2020-12; descriptions help the model; `x-format` for `amount`,
   `currency`, `iban`, `phone`; `x-rules` for checks).
2. Add a catalog entry in `catalog/types.yaml`: description (what it is and how to recognise it), key fields,
   keywords, negative keywords, look-alikes, schema path.
3. Add test documents and gold, and run the evaluation.

## Adding a workflow
A YAML file in `workflows/` (see [workflows.md](workflows.md)). `docextract eval cases` and the crossdoc tests show how
to check it on gold data.

## Conventions
- Coordinates are PDF points, origin top-left, `[x0, y0, x1, y1]`.
- Field paths are dotted with indices: `line_items[2].amount` (pointer style `line_items/2/amount` is accepted).
- Nothing panics on bad input: stages return `StageError` (`invalid_input`, `model_unavailable`, `timeout`,
  `invalid_output`, `cancelled`, `unsupported`, `internal`), and retryable errors are retried where it is safe.
