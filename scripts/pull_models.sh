#!/usr/bin/env bash
# Downloads the open model set into ./models (or $1). All Apache-2.0.
#
#   models/llm/model.gguf        Qwen3-4B-Instruct-2507, Q4_K_M      (extraction, classification)
#   models/vlm/model.gguf        Qwen3-VL-4B-Instruct, Q4_K_M        (second look at weak fields)
#   models/vlm/mmproj.gguf       its vision projector
#   models/embed/model.gguf      Qwen3-Embedding-0.6B, Q8_0          (classification retrieval)
#   models/ocr/{det,rec}.onnx    PP-OCRv6 small, dict.txt            (OCR, via oar-ocr's mirror)
#   models/layout/heron.onnx     Docling Heron layout model          (exported by tools/export/export_heron.py)
#
# Repositories and file patterns can be overridden with the variables below.
# Needs: huggingface-cli (pip install -U "huggingface_hub[cli]"), curl, sha256sum.
set -euo pipefail
OUT="${1:-./models}"
LLM_REPO="${LLM_REPO:-unsloth/Qwen3-4B-Instruct-2507-GGUF}"
LLM_FILE="${LLM_FILE:-*Q4_K_M.gguf}"
VLM_REPO="${VLM_REPO:-Qwen/Qwen3-VL-4B-Instruct-GGUF}"
VLM_FILE="${VLM_FILE:-*Q4_K_M.gguf}"
VLM_MMPROJ="${VLM_MMPROJ:-mmproj*F16.gguf}"
EMBED_REPO="${EMBED_REPO:-Qwen/Qwen3-Embedding-0.6B-GGUF}"
EMBED_FILE="${EMBED_FILE:-*Q8_0.gguf}"
OCR_MIRROR="https://www.modelscope.cn/api/v1/models/greatv/oar-ocr/repo?Revision=master&FilePath="

mkdir -p "$OUT"/{llm,vlm,embed,ocr,layout}

fetch_hf() { # repo pattern dest
  local tmp f; tmp="$(mktemp -d)"
  huggingface-cli download "$1" --include "$2" --local-dir "$tmp" >/dev/null
  f="$(find "$tmp" -type f -name "$2" | sort | head -1)"
  [[ -n "$f" ]] || { echo "no file matching $2 in $1" >&2; exit 1; }
  mv "$f" "$3"; rm -rf "$tmp"; echo "  $3"
}

fetch_checked() { # name sha256 dest
  curl -fsSL "${OCR_MIRROR}$1" -o "$3"
  echo "$2  $3" | sha256sum -c --quiet - || { echo "checksum mismatch for $1" >&2; exit 1; }
  echo "  $3"
}

echo "text model";       fetch_hf "$LLM_REPO" "$LLM_FILE" "$OUT/llm/model.gguf"
echo "vision model";     fetch_hf "$VLM_REPO" "$VLM_FILE" "$OUT/vlm/model.gguf"
                         fetch_hf "$VLM_REPO" "$VLM_MMPROJ" "$OUT/vlm/mmproj.gguf"
echo "embedding model";  fetch_hf "$EMBED_REPO" "$EMBED_FILE" "$OUT/embed/model.gguf"
echo "OCR models (checksums from oar-ocr's registry)"
fetch_checked pp-ocrv6_small_det.onnx d73e0058b7a8086bbd57f3d10b8bcd4ff95363f67e06e2762b5e814fe9c9410e "$OUT/ocr/det.onnx"
fetch_checked pp-ocrv6_small_rec.onnx 5435fd747c9e0efe15a96d0b378d5bd157e9492ed8fd80edf08f30d02fa24634 "$OUT/ocr/rec.onnx"
fetch_checked ppocrv6_dict.txt b5f2bfe2bdd9448429e3e82b51c789775d9b42f2403d082b00662eb77e401c5d "$OUT/ocr/dict.txt"
if [[ ! -f "$OUT/layout/heron.onnx" ]]; then
  echo "layout model: export it with  python tools/export/export_heron.py --out $OUT/layout/heron.onnx"
  echo "(without it DocExtract builds blocks from text geometry, which works well on clean pages)"
fi
echo "done: $OUT"
