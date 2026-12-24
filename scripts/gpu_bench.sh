#!/usr/bin/env bash
# Measures DocExtract's accuracy and speed on this machine's GPU, in one run.
#
#   export DX_API_KEYS=me:a-long-random-key
#   scripts/gpu_bench.sh                       # synthetic test split: accuracy + speed
#   scripts/gpu_bench.sh --public              # also CORD v2 receipts (real photos, CC BY 4.0)
#   scripts/gpu_bench.sh --own ~/samples       # also your own documents: speed + results to check
#   scripts/gpu_bench.sh --api http://host:8000 --no-synthetic --own ~/samples   # server already running
#
# It starts docker-compose.gpu.yml (downloading the models first if ./models is
# empty), waits for the API, records the card's memory every second, and
# writes everything to bench-report/ (or --out), with summary.md on top.
# Nothing leaves this machine except the model and dataset downloads.
set -euo pipefail
cd "$(dirname "$0")/.."

OUT=bench-report API="" OWN="" PUBLIC=0 SYNTH=1 CONC=8
while [ $# -gt 0 ]; do
  case "$1" in
    --out) OUT="$2"; shift 2 ;;
    --api) API="$2"; shift 2 ;;
    --own) OWN="$2"; shift 2 ;;
    --public) PUBLIC=1; shift ;;
    --no-synthetic) SYNTH=0; shift ;;
    --concurrency) CONC="$2"; shift 2 ;;
    -h|--help) sed -n '2,13p' "$0"; exit 0 ;;
    *) echo "unknown option $1" >&2; exit 2 ;;
  esac
done
: "${DX_API_KEYS:?set DX_API_KEYS, e.g. export DX_API_KEYS=me:a-long-random-key}"
KEY="${DX_API_KEYS#*:}"; KEY="${KEY%%,*}"
mkdir -p "$OUT"
log() { echo "[$(date +%H:%M:%S)] $*" | tee -a "$OUT/run.log"; }
EV=dataset/eval

# 1. The card and the server.
if command -v nvidia-smi >/dev/null; then
  nvidia-smi --query-gpu=name,memory.total,driver_version --format=csv,noheader > "$OUT/gpu.txt"
  log "GPU: $(cat "$OUT/gpu.txt")"
else
  log "no nvidia-smi: the numbers below are not GPU numbers"; echo "none" > "$OUT/gpu.txt"
fi
if [ -z "$API" ]; then
  API=http://localhost:8000
  if [ ! -s models/llm/model.gguf ]; then
    log "models missing: downloading (about 6 GB)"
    OCR_SIZE=medium scripts/pull_models.sh ./models
  fi
  log "starting docker-compose.gpu.yml"
  docker compose -f docker-compose.gpu.yml up -d --build
fi
log "waiting for $API"
for i in $(seq 1 180); do
  curl -fsS -H "X-API-Key: $KEY" "$API/v1/info" -o "$OUT/info.json" 2>/dev/null && break
  [ "$i" = 180 ] && { log "the API did not come up in 15 minutes"; exit 1; }
  sleep 5
done
log "server: $(tr -d '\n' < "$OUT/info.json" | cut -c1-200)"
SAMPLER=""
if command -v nvidia-smi >/dev/null; then
  nvidia-smi --query-gpu=timestamp,memory.used,utilization.gpu --format=csv,noheader,nounits -l 1 > "$OUT/gpu_memory.csv" &
  SAMPLER=$!
  trap '[ -n "$SAMPLER" ] && kill $SAMPLER 2>/dev/null || true' EXIT
fi

# 2. Synthetic test split: 828 documents, 80 look-alikes, 48 merged PDFs.
if [ "$SYNTH" = 1 ]; then
  if [ ! -d dataset/data/documents ]; then
    log "rendering the dataset's documents (needs: pip install -r dataset/requirements.txt, poppler-utils)"
    bash dataset/get_documents.sh
  fi
  log "extraction accuracy (known type, $CONC at once)"
  python3 $EV/predict.py extract --api "$API" --api-key "$KEY" --out "$OUT/extract" --split test --concurrency "$CONC" --skip-existing
  python3 $EV/score_extraction.py --pred "$OUT/extract" --split test --out "$OUT/extract_score.json" | tee "$OUT/extract_score.txt"
  log "classification and splitting accuracy"
  python3 $EV/predict.py classify --api "$API" --api-key "$KEY" --out "$OUT/classify" --split test --include-bundles --concurrency "$CONC" --skip-existing
  python3 $EV/score_classification.py --pred "$OUT/classify" --split test --include-bundles --out "$OUT/classify_score.json" | tee "$OUT/classify_score.txt"
  log "speed at 1, 4 and 8 requests at once"
  python3 $EV/bench_speed.py --api "$API" --api-key "$KEY" --endpoint extract --concurrency 1,4,8 --limit 60 --out "$OUT/speed.json" | tee "$OUT/speed.txt"
fi

# 3. Real receipts: CORD v2 test split (CC BY 4.0).
if [ "$PUBLIC" = 1 ]; then
  log "CORD v2 receipts (needs: pip install pyarrow)"
  python3 dataset/public/download.py cord_v2 --dest "$OUT/public"
  python3 dataset/public/convert_cord.py --src "$OUT/public/cord_v2" --out "$OUT/public/cord_eval"
  python3 $EV/predict.py extract --api "$API" --api-key "$KEY" --root "$OUT/public/cord_eval" --out "$OUT/cord" --split test --concurrency "$CONC" --send-schema --skip-existing
  python3 $EV/score_extraction.py --root "$OUT/public/cord_eval" --pred "$OUT/cord" --split test --out "$OUT/cord_score.json" | tee "$OUT/cord_score.txt"
fi

# 4. Your own documents: speed and results to check by eye.
if [ -n "$OWN" ]; then
  log "your documents in $OWN"
  python3 $EV/own_docs.py --api "$API" --api-key "$KEY" --src "$OWN" --out "$OUT/own" --concurrency "$CONC" | tee "$OUT/own.txt"
fi

# 5. Summary.
[ -n "$SAMPLER" ] && kill "$SAMPLER" 2>/dev/null || true
python3 - "$OUT" <<'PY'
import json, os, sys
out = sys.argv[1]
def load(n):
    p = os.path.join(out, n)
    return json.load(open(p)) if os.path.exists(p) else None
L = ["# DocExtract benchmark", "", f"GPU: {open(os.path.join(out, 'gpu.txt')).read().strip()}"]
mem = os.path.join(out, "gpu_memory.csv")
if os.path.exists(mem):
    used = [int(l.split(",")[1]) for l in open(mem) if l.count(",") >= 2 and l.split(",")[1].strip().isdigit()]
    if used:
        L.append(f"Card memory used: peak {max(used)} MiB")
e = load("extract_score.json")
if e:
    o = e["overall"]
    L += ["", "## Extraction (synthetic test split, known type)",
          f"Field precision {o['precision']:.3f}, recall {o['recall']:.3f}, F1 {o['f1']:.3f}; "
          f"schema-valid {e.get('schema_validity_rate')}; {e.get('predictions_missing')} missing",
          "By scan quality: " + ", ".join(f"{k} {v['f1']:.3f}" for k, v in e["by"]["variant"].items())]
c = load("classify_score.json")
if c:
    L += ["", "## Classification and splitting (synthetic test split)",
          f"Pages right {c['accuracy']:.4f}, macro F1 {c['macro_f1']:.4f}; look-alikes (unknown) "
          f"precision {c['unknown'].get('precision')} recall {c['unknown'].get('recall')}",
          f"Splitting: {json.dumps(c.get('splitting'))}"]
s = load("speed.json")
if s:
    L += ["", "## Speed (POST /v1/extract)", "```", json.dumps(s, indent=1)[:3000], "```"]
r = load("cord_score.json")
if r:
    o = r["overall"]
    L += ["", "## CORD v2 receipts (real photos)", f"Field precision {o['precision']:.3f}, recall {o['recall']:.3f}, F1 {o['f1']:.3f}"]
w = load("own/summary.json")
if w:
    L += ["", "## Your documents",
          f"{w['ok']} of {w['files']} files, {w['pages']} pages in {w['wall_seconds']} s "
          f"({w['pages_per_minute']} pages a minute at {w['concurrency']} at once); "
          f"{w['documents_unknown']} documents unknown, {w['fields_for_review']} fields marked for review",
          "Check the results in own/ by eye: there are no answers to score them against."]
open(os.path.join(out, "summary.md"), "w").write("\n".join(L) + "\n")
print("\n".join(L))
PY
log "done: $OUT/summary.md"
