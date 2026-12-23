#!/usr/bin/env bash
# Downloads the open model set into ./models (or $1). All Apache-2.0 unless noted.
#
#   models/llm/model.gguf        Qwen3.5-4B, Q8_0 (LLM_QUANT)        (extraction, classification, second look)
#   models/llm/mmproj.gguf       its vision projector (Qwen3.5 is natively multimodal)
#   models/embed/model.gguf      Qwen3-Embedding-0.6B, Q8_0          (classification retrieval)
#   models/ocr/{det,rec}.onnx    PP-OCRv6 small (OCR_SIZE=medium for the accurate tier), dict.txt
#   models/layout/pp-doclayoutv4.onnx  PP-DocLayoutV4 layout model (Apache-2.0)
#   models/vlm/...               only with VLM=paddleocr-vl: PaddleOCR-VL-1.6 as a separate second-look reader
#
# Model sizes: LLM_SIZE=2B (faster) | 4B (default) | 9B (more accurate).
# Repositories and file patterns can be overridden with the variables below.
# Needs: huggingface-cli (pip install -U "huggingface_hub[cli]"), curl, sha256sum.
set -euo pipefail
OUT="${1:-./models}"
LLM_SIZE="${LLM_SIZE:-4B}"
LLM_REPO="${LLM_REPO:-unsloth/Qwen3.5-${LLM_SIZE}-GGUF}"
LLM_QUANT="${LLM_QUANT:-Q8_0}"   # Q8_0: near the full model's accuracy, 4.5 GB; Q4_K_M: 2.7 GB, faster
LLM_FILE="${LLM_FILE:-*-${LLM_QUANT}.gguf}"
LLM_MMPROJ="${LLM_MMPROJ:-mmproj-F16.gguf}"
EMBED_REPO="${EMBED_REPO:-Qwen/Qwen3-Embedding-0.6B-GGUF}"
EMBED_FILE="${EMBED_FILE:-*Q8_0.gguf}"
VLM="${VLM:-}"
VLM_REPO="${VLM_REPO:-PaddlePaddle/PaddleOCR-VL-1.6-GGUF}"
VLM_FILE="${VLM_FILE:-*Q8_0.gguf}"
VLM_MMPROJ="${VLM_MMPROJ:-mmproj*.gguf}"
OCR_SIZE="${OCR_SIZE:-small}"
OAR_MIRROR="https://www.modelscope.cn/api/v1/models/greatv/oar-ocr/repo?Revision=master&FilePath="
RAPID_MIRROR="https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0"

mkdir -p "$OUT"/{llm,embed,ocr,layout}

fetch_hf() { # repo pattern dest
  local tmp f; tmp="$(mktemp -d)"
  huggingface-cli download "$1" --include "$2" --local-dir "$tmp" >/dev/null
  f="$(find "$tmp" -type f -name "$2" | sort | head -1)"
  [[ -n "$f" ]] || { echo "no file matching $2 in $1" >&2; exit 1; }
  mv "$f" "$3"; rm -rf "$tmp"; echo "  $3"
}

fetch_checked() { # url sha256 dest
  curl -fsSL "$1" -o "$3"
  echo "$2  $3" | sha256sum -c --quiet - || { echo "checksum mismatch for $1" >&2; exit 1; }
  echo "  $3"
}

echo "text and vision model (Qwen3.5-${LLM_SIZE})"
fetch_hf "$LLM_REPO" "$LLM_FILE" "$OUT/llm/model.gguf"
fetch_hf "$LLM_REPO" "$LLM_MMPROJ" "$OUT/llm/mmproj.gguf"
echo "embedding model";  fetch_hf "$EMBED_REPO" "$EMBED_FILE" "$OUT/embed/model.gguf"

echo "OCR models (PP-OCRv6 ${OCR_SIZE})"
case "$OCR_SIZE" in
  small) # checksums from oar-ocr's registry
    fetch_checked "${OAR_MIRROR}pp-ocrv6_small_det.onnx" d73e0058b7a8086bbd57f3d10b8bcd4ff95363f67e06e2762b5e814fe9c9410e "$OUT/ocr/det.onnx"
    fetch_checked "${OAR_MIRROR}pp-ocrv6_small_rec.onnx" 5435fd747c9e0efe15a96d0b378d5bd157e9492ed8fd80edf08f30d02fa24634 "$OUT/ocr/rec.onnx"
    ;;
  medium) # checksums from RapidOCR's model registry (v3.10.0)
    fetch_checked "${RAPID_MIRROR}/onnx/PP-OCRv6/det/PP-OCRv6_det_medium.onnx" 92078b7355007ccfffcd4c8cd441a3afd4538904d06881b29a155e1e679907c2 "$OUT/ocr/det.onnx"
    fetch_checked "${RAPID_MIRROR}/onnx/PP-OCRv6/rec/PP-OCRv6_rec_medium.onnx" eef444829dbbe18d7fea59a3f6eb75647518d2b3a9568d27c92e42940204894b "$OUT/ocr/rec.onnx"
    ;;
  *) echo "OCR_SIZE must be small or medium" >&2; exit 1 ;;
esac
fetch_checked "${OAR_MIRROR}pp-lcnet_x1_0_doc_ori.onnx" bbcd6c2b43ab15d2e605455aef2cd280ab87b570824522d24a69e9298875a1ac "$OUT/ocr/doc_ori.onnx"  # turns sideways pages
fetch_checked "${OAR_MIRROR}ppocrv6_dict.txt" b5f2bfe2bdd9448429e3e82b51c789775d9b42f2403d082b00662eb77e401c5d "$OUT/ocr/dict.txt"

if [[ "$VLM" == "paddleocr-vl" ]]; then
  mkdir -p "$OUT/vlm"
  echo "separate second-look reader (PaddleOCR-VL-1.6)"
  fetch_hf "$VLM_REPO" "$VLM_FILE" "$OUT/vlm/model.gguf"
  fetch_hf "$VLM_REPO" "$VLM_MMPROJ" "$OUT/vlm/mmproj.gguf"
fi
echo "layout model (PP-DocLayoutV4, checksum from oar-ocr's registry)"
fetch_checked "${OAR_MIRROR}pp-doclayoutv4.onnx" 88729081d05408c7435a0c8766dc62f03d655767cca220bae00742e7a0cdf49a "$OUT/layout/pp-doclayoutv4.onnx"
if [[ "$LLM_REPO" == "unsloth/Qwen3.5-4B-GGUF" && "$LLM_QUANT" == "Q8_0" ]]; then
  echo "10cc391b403021dd11c614679d2fd92f611c3681d29e29651b717316965d61e1  $OUT/llm/model.gguf" | sha256sum -c --quiet - || { echo "checksum mismatch: model.gguf" >&2; exit 1; }
  echo "cd88edcf8d031894960bb0c9c5b9b7e1fea6ebee02b9f7ce925a00d12891f864  $OUT/llm/mmproj.gguf" | sha256sum -c --quiet - || { echo "checksum mismatch: mmproj.gguf" >&2; exit 1; }
fi
echo "done: $OUT"
