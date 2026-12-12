#!/usr/bin/env bash
# One-command demo (BUILD_PLAN week 5): synthetic data -> the whole stack -> dashboard.
#
#   bash scripts/demo.sh             # first run, or after --reset
#   bash scripts/demo.sh --reset     # delete the demo's database and start again
#   bash scripts/demo.sh --no-load   # stop after step 3's payables: import the statements,
#                                    # upload the invoices and reconcile in the dashboard
#
# The demo is its own compose project, `ledgerloop-demo`, with its own database volume, so
# it never touches a development database and --reset deletes only demo data. It uses the
# same ports (3000, 5432, 8080, 8090): stop a development stack first (`docker compose stop`).
#
# 1. generates orders + settlements + bank, supplier payables + a payments statement, and
#    GST invoices (tools/datagen, fixed seeds) into data/demo/;
# 2. starts db, api, 2 workers, the invoice extractor in FAKE mode (it answers from the
#    generator's answer key: no LLM call, no API key, no cost) and the dashboard;
# 3. imports the files and posts the payables to recon-engine (with --no-load, only the
#    payables: they come from the books as JSON, not as a file the dashboard takes);
# 4. uploads the invoices to the extractor and approves two clean ones, which its outbox
#    delivers to recon-engine as payables;
# 5. queues a reconciliation and waits for it;
# 6. prints the totals and the dashboard URL.
#
# Needs docker (compose v2), uv and curl. Works in Git Bash on Windows.
set -euo pipefail

cd "$(dirname "$0")/.."
# Git Bash rewrites anything that looks like a POSIX path (/data/...) into a Windows path,
# including environment variables handed to docker. Nothing here wants that.
export MSYS_NO_PATHCONV=1

export COMPOSE_PROJECT_NAME=ledgerloop-demo
RECON=http://localhost:8080
EXTRACTOR=http://localhost:8090
WEB=http://localhost:3000
OUT=data/demo

# The dashboard's one sign-in (decision 42): from the environment, else .env, else made up
# for this run and printed at the end. compose passes both to the web container.
env_file_value() { # env_file_value <name>: its value in .env, if any
  if [ -f .env ]; then sed -n "s/^$1=//p" .env | tail -n 1; fi
}
DASHBOARD_USER=${DASHBOARD_USER:-$(env_file_value DASHBOARD_USER)}
export DASHBOARD_USER=${DASHBOARD_USER:-reviewer}
DASHBOARD_PASSWORD=${DASHBOARD_PASSWORD:-$(env_file_value DASHBOARD_PASSWORD)}
password_made_up=
if [ -z "$DASHBOARD_PASSWORD" ]; then
  DASHBOARD_PASSWORD=$(od -An -tx1 -N9 /dev/urandom | tr -d ' \n')
  password_made_up=1
fi
export DASHBOARD_PASSWORD
SIGN_IN=(-u "$DASHBOARD_USER:$DASHBOARD_PASSWORD")

step_start=$SECONDS
step() { # step <title>: print the previous step's time, then the new title
  if [ -n "${current:-}" ]; then echo "   ($((SECONDS - step_start)) s)"; fi
  current=$1
  step_start=$SECONDS
  echo "== $1"
}

json() { # json <python expression over `d`>: evaluate on the JSON read from stdin
  uv run --no-sync python -c "import json, sys; d = json.load(sys.stdin); print($1)"
}

wait_for() { # wait_for <url> <name> [curl options]
  for _ in $(seq 1 120); do
    if curl -fsS "${@:3}" "$1" >/dev/null 2>&1; then return 0; fi
    sleep 1
  done
  echo "error: $2 did not become healthy at $1" >&2
  docker compose logs --tail 30 "$2" >&2 || true
  exit 1
}

psql_scalar() {
  docker compose exec -T db psql -U ledgerloop -d ledgerloop -tAc "$1"
}

sign_in_note() {
  if [ -n "$password_made_up" ]; then
    echo "Sign in as $DASHBOARD_USER, password $DASHBOARD_PASSWORD (made up for this run;"
    echo "  set DASHBOARD_PASSWORD in .env to keep one)"
  else
    echo "Sign in as $DASHBOARD_USER, with DASHBOARD_PASSWORD"
  fi
}

reset= no_load=
for arg in "$@"; do
  case "$arg" in
    --reset) reset=1 ;;
    --no-load) no_load=1 ;;
    *)
      echo "usage: bash scripts/demo.sh [--reset] [--no-load]" >&2
      exit 2
      ;;
  esac
done
if [ -n "$reset" ]; then
  step "resetting: deleting the $COMPOSE_PROJECT_NAME containers and database"
  docker compose down -v --remove-orphans
fi

for port in 3000 5432 8080 8090; do
  other=$(docker ps --filter "publish=$port"     --format '{{.Label "com.docker.compose.project"}}' | grep -v "^$COMPOSE_PROJECT_NAME\$" || true)
  if [ -n "$other" ]; then
    echo "error: port $port is held by compose project '$other'; stop it first:" >&2
    echo "       docker compose -p $other stop" >&2
    exit 1
  fi
done

step "generating synthetic data into $OUT"
rm -rf "$OUT"
uv sync -q
uv run --no-sync datagen --orders 5000 --days 30 --seed 42 --out "$OUT/recon" >/dev/null
uv run --no-sync datagen-payments --count 120 --per-anomaly 4 --seed 5 --out "$OUT/payments" >/dev/null
uv run --no-sync datagen-invoices --count 30 --per-problem 2 --seed 7 --out "$OUT/invoices" >/dev/null

step "starting the stack (extractor in fake mode: no LLM calls)"
EXTRACTOR_FAKE_DIR=/$OUT/invoices docker compose up --build -d api worker extractor web
wait_for "$RECON/health" api
wait_for "$EXTRACTOR/health" extractor
wait_for "$WEB/" web "${SIGN_IN[@]}"
already=$(psql_scalar "SELECT (SELECT count(*) FROM imports) + (SELECT count(*) FROM payables)")
if [ "$already" != 0 ]; then
  echo "error: the demo database already holds data; run 'bash scripts/demo.sh --reset'" >&2
  exit 1
fi

if [ -z "$no_load" ]; then
  step "importing orders, settlements and two bank statements"
  curl -fsS -F kind=orders -F "file=@$OUT/recon/orders.csv" "$RECON/imports" >/dev/null
  curl -fsS -F kind=settlements -F "file=@$OUT/recon/settlements.csv" "$RECON/imports" >/dev/null
  curl -fsS -F kind=bank -F account_ref=ACC-0001 -F "file=@$OUT/recon/bank.csv" "$RECON/imports" >/dev/null
  curl -fsS -F kind=bank -F account_ref=ACC-PAY-01 -F "file=@$OUT/payments/bank_payments.csv" \
    "$RECON/imports" >/dev/null
fi

step "posting supplier payables"
posted=0
while IFS= read -r line; do
  [ -z "$line" ] && continue
  curl -fsS -H "Content-Type: application/json" -d "$line" "$RECON/payables" >/dev/null
  posted=$((posted + 1))
done <"$OUT/payments/payables.jsonl"
echo "   $posted payables"

if [ -n "$no_load" ]; then
  echo "   ($((SECONDS - step_start)) s)"
  echo
  echo "Ready to load in the dashboard: $WEB"
  sign_in_note
  echo "  1. Data > Import a file, one at a time:"
  echo "       Orders          $OUT/recon/orders.csv"
  echo "       Settlements     $OUT/recon/settlements.csv"
  echo "       Bank statement  $OUT/recon/bank.csv               account ACC-0001"
  echo "       Bank statement  $OUT/payments/bank_payments.csv   account ACC-PAY-01"
  echo "  2. Invoices > Upload invoices: every file in $OUT/invoices/ (PDF and JPEG)"
  echo "  3. Approve an invoice or two that is ready to approve"
  echo "  4. Data > Run reconciliation, then open the Overview"
  echo "Total: $SECONDS s. Stop it with: docker compose -p $COMPOSE_PROJECT_NAME down (add -v to delete its data)"
  exit 0
fi

step "uploading invoices to the extractor"
for f in "$OUT"/invoices/*.pdf "$OUT"/invoices/*.jpg; do
  [ -e "$f" ] || continue
  curl -fsS -F "file=@$f" "$EXTRACTOR/invoices" >/dev/null
done
review=$(curl -fsS "$EXTRACTOR/invoices?status=needs_review&limit=200" | json 'len(d["items"])')
ready=$(curl -fsS "$EXTRACTOR/invoices?status=extracted&limit=200" | json 'len(d["items"])')
echo "   $review sent to review, $ready ready to approve"

step "approving two clean invoices (delivered to recon-engine by the outbox)"
ids=$(curl -fsS "$EXTRACTOR/invoices?status=extracted&limit=2" | json '" ".join(str(i["id"]) for i in d["items"])')
for id in $ids; do
  curl -fsS -H "Content-Type: application/json" -d '{"reviewer":"demo"}' \
    "$EXTRACTOR/invoices/$id/approve" >/dev/null
done
want=$((posted + $(wc -w <<<"$ids")))
for _ in $(seq 1 60); do
  have=$(psql_scalar "SELECT count(*) FROM payables")
  [ "$have" -ge "$want" ] && break
  sleep 1
done
if [ "$have" -lt "$want" ]; then
  echo "error: the outbox delivered $((have - posted)) of $(wc -w <<<"$ids") approved invoices" >&2
  exit 1
fi
echo "   recon-engine now holds $have payables"

step "reconciling (background job on a worker)"
job_id=$(curl -fsS -X POST "$RECON/reconciliations" | json 'd["job_id"]')
status=queued
for _ in $(seq 1 300); do
  job=$(curl -fsS "$RECON/jobs/$job_id")
  status=$(json 'd["status"]' <<<"$job")
  case "$status" in succeeded | failed) break ;; esac
  sleep 1
done
if [ "$status" != succeeded ]; then
  echo "error: job $job_id ended as '$status': $job" >&2
  exit 1
fi
echo "   ($((SECONDS - step_start)) s)"

echo
SUMMARY=$(curl -fsS "${SIGN_IN[@]}" "$WEB/api/recon/summary") uv run --no-sync python - <<'PY'
import json, os

s = json.loads(os.environ["SUMMARY"])
r = s["match_rate"]
rate = lambda m: f"{m['matched']}/{m['eligible']}"
print(f"Run {s['run']['id']} (data up to {s['run']['as_of']}):")
print(f"  matched: orders {rate(r['orders'])}, batches {rate(r['batches'])}, payables {rate(r['payables'])}")
rupees, paise = divmod(s["at_risk"]["delta_paise"], 100)
print(f"  open exceptions: {s['at_risk']['count']}, Rs {rupees:,}.{paise:02d} at stake")
PY
echo
echo "Dashboard: $WEB"
sign_in_note
echo "Total: $SECONDS s. Stop it with: docker compose -p $COMPOSE_PROJECT_NAME down (add -v to delete its data)"
