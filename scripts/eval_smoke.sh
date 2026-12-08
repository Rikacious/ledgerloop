#!/usr/bin/env bash
# End-to-end accuracy check (BUILD_PLAN weeks 2-3):
#   generate a small synthetic dataset -> import its 3 files -> queue a reconciliation job
#   (POST /reconciliations) and wait for it -> score the run's exceptions against
#   ground_truth.csv.
#
# Needs a running recon-engine API and at least one worker (ROLE=all runs both in one
# process) on an EMPTY database (other data would be reconciled too and distort the scores;
# the script checks this), plus uv, curl and python.
#
#   API=http://localhost:8080 bash scripts/eval_smoke.sh
#
# Settings (environment variables): API, OUT, ORDERS, DAYS, SEED, and DATAGEN_ARGS for extra
# generator flags, e.g. DATAGEN_ARGS="--utr-missing-rate 0.5".
set -euo pipefail

API="${API:-http://localhost:8080}"
OUT="${OUT:-data/eval-small}"
ORDERS="${ORDERS:-5000}"
DAYS="${DAYS:-60}"
SEED="${SEED:-11}"
DATAGEN_ARGS="${DATAGEN_ARGS:-}"

json_field() { # json_field <path>: read JSON on stdin, print a field (dots for nesting)
  uv run --no-sync python -c "
import json, sys
value = json.load(sys.stdin)
for key in '$1'.split('.'):
    value = value[key]
print(value)"
}

echo "== waiting for $API/health"
for _ in $(seq 1 60); do
  if curl -fsS "$API/health" >/dev/null 2>&1; then break; fi
  sleep 1
done
curl -fsS "$API/health" >/dev/null

echo "== generating $ORDERS orders over $DAYS days (seed $SEED) into $OUT"
# shellcheck disable=SC2086 # DATAGEN_ARGS is deliberately split into words
uv run --no-sync datagen --orders "$ORDERS" --days "$DAYS" --seed "$SEED" --out "$OUT" $DATAGEN_ARGS

echo "== importing"
curl -fsS -F kind=orders -F "file=@$OUT/orders.csv" "$API/imports" >/dev/null
curl -fsS -F kind=settlements -F "file=@$OUT/settlements.csv" "$API/imports" >/dev/null
curl -fsS -F kind=bank -F account_ref=ACC-EVAL -F "file=@$OUT/bank.csv" "$API/imports" >/dev/null

echo "== reconciling (background job)"
job_id=$(curl -fsS -X POST "$API/reconciliations" | json_field job_id)
status=queued
for _ in $(seq 1 300); do
  job=$(curl -fsS "$API/jobs/$job_id")
  status=$(json_field status <<<"$job")
  case "$status" in succeeded|failed) break ;; esac
  sleep 1
done
if [ "$status" != succeeded ]; then
  echo "error: job $job_id ended as '$status': $job" >&2
  exit 1
fi
run_id=$(json_field result.run_id <<<"$job")
run=$(curl -fsS "$API/recon-runs/$run_id")
orders_seen=$(( $(json_field orders_matched <<<"$run") + $(json_field orders_unmatched <<<"$run") ))
if [ "$orders_seen" -ne "$ORDERS" ]; then
  echo "error: the run saw $orders_seen orders, expected $ORDERS: is the database empty?" >&2
  exit 1
fi
echo "job $job_id -> run $run_id: $(json_field elapsed_ms <<<"$run") ms, $(json_field exceptions_total <<<"$run") exceptions"

echo "== scoring"
uv run --no-sync recon-eval --truth "$OUT/ground_truth.csv" --api "$API" --run-id "$run_id" \
  --json "$OUT/scores.json"