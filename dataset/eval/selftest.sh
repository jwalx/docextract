#!/usr/bin/env bash
# Self-test: the scorers must give 1.0 on gold, sensible numbers on noisy predictions,
# and the prediction client and speed benchmark must run against the mock API.
set -euo pipefail
cd "$(dirname "$0")/.."
T=$(mktemp -d)
python3 eval/make_fake_predictions.py --out "$T/gold" --noise 0 >/dev/null
python3 eval/score_extraction.py --pred "$T/gold" --split dev,test | head -2
python3 eval/score_classification.py --pred "$T/gold" --split dev,test --include-bundles | head -1
python3 eval/score_cases.py --pred "$T/gold/cases" --split dev,test | head -1
echo "--- noisy oracle (5%)"
python3 eval/make_fake_predictions.py --out "$T/noisy" --noise 0.05 >/dev/null
python3 eval/score_extraction.py --pred "$T/noisy" --split test | head -2
echo "--- mock API"
python3 eval/mock_server.py --port 8077 --ms-per-page 100 --workers 2 > "$T/mock.log" 2>&1 &
PID=$!
trap 'kill $PID 2>/dev/null; rm -rf "$T"' EXIT
sleep 2
python3 eval/predict.py extract --api http://127.0.0.1:8077 --out "$T/api" --split dev --variant clean_scan --concurrency 4
python3 eval/score_extraction.py --pred "$T/api" --split dev --variant clean_scan | head -2
python3 eval/bench_speed.py --api http://127.0.0.1:8077 --concurrency 1,4 --limit 8 --warmup 1
echo "selftest ok"
