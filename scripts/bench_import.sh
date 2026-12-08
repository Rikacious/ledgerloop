#!/usr/bin/env bash
# Import throughput benchmark (DOCUMENTATION §13): import a dataset's three files RUNS times,
# each time into empty tables, and print curl's end-to-end time per file.
#
#   API=http://localhost:8082 DB=ledgerloop_bench DIR=data/bench-100k RUNS=3 \
#     bash scripts/bench_import.sh
#
# DB is emptied before every run (TRUNCATE ... CASCADE through `docker exec` into the compose
# Postgres container), so never point it at a database whose data you want to keep.
set -euo pipefail

API="${API:-http://localhost:8082}"
DB="${DB:-ledgerloop_bench}"
DIR="${DIR:-data/bench-100k}"
RUNS="${RUNS:-3}"
PG="${PG:-ledgerloop-db-1}"

if [ "$DB" = ledgerloop ]; then
  echo "refusing to truncate the main database" >&2
  exit 1
fi

psql() {
  docker exec -e PGOPTIONS="-c client_min_messages=warning" "$PG" psql -U ledgerloop -d "$DB" -qAt -c "$1"
}

echo "file,run,seconds,rows_total"
for run in $(seq 1 "$RUNS"); do
  # order_settlement_matches is listed by name: it has no foreign keys (decision 23), so
  # CASCADE from the tables it points to no longer reaches it.
  psql "TRUNCATE imports, orders, settlement_lines, bank_transactions, order_settlement_matches RESTART IDENTITY CASCADE"
  for kind in orders settlements bank; do
    extra=()
    if [ "$kind" = bank ]; then extra=(-F account_ref=ACC-0001); fi
    out=$(curl -fsS -o /tmp/bench_import_body.json -w '%{time_total}' \
      -F "kind=$kind" "${extra[@]}" -F "file=@$DIR/$kind.csv" "$API/imports")
    rows=$(sed -E 's/.*"rows_total":([0-9]+).*/\1/' /tmp/bench_import_body.json)
    echo "$kind,$run,$out,$rows"
  done
done
