# LedgerLoop — Technical Documentation

> **Report 2 of 3.** Describes the system **as built**. Plans are in `BUILD_PLAN.md`, problems and fixes in `ENGINEERING_JOURNAL.md`, and per-session explainers with interview questions in `daily-reports/`.
>
> **Version:** 0.1 · **Last updated:** 2026-12-12

<!-- HOW TO MAINTAIN THIS FILE
- Update a section in the same change that alters the behaviour it describes.
- Each section starts with a TODO comment saying what belongs there. Delete the TODO once the section is filled; leave TODOs for parts not built yet.
- Results (section 13) contain measured numbers only, each with its command, dataset, machine and date.
-->

## Contents

1. [Overview](#1-overview)
2. [Business problem and value](#2-business-problem-and-value)
3. [Features](#3-features)
4. [Architecture](#4-architecture)
5. [Tech stack and why](#5-tech-stack-and-why)
6. [Data model](#6-data-model)
7. [Components](#7-components)
8. [API reference](#8-api-reference)
9. [Configuration](#9-configuration)
10. [Setup and running](#10-setup-and-running)
11. [Testing strategy](#11-testing-strategy)
12. [Evaluation methodology](#12-evaluation-methodology)
13. [Results](#13-results)
14. [Design decisions](#14-design-decisions)
15. [Security and privacy](#15-security-and-privacy)
16. [Limitations and future work](#16-limitations-and-future-work)
17. [Glossary](#17-glossary)

---

## 1. Overview

LedgerLoop is automated bookkeeping for Indian small businesses, D2C sellers, and the CA firms that keep their books. It has two services and a dashboard:
- **recon-engine** (Rust) imports order exports, payment-gateway settlement reports and bank statements. It matches orders to settlements to bank credits, and approved supplier invoices to bank debits. It raises an exception, with the ₹ at stake, for every missing or short settlement, fee overcharge, duplicate refund, unexplained credit, overdue or mis-paid supplier bill, and duplicate or unexplained payment.
- **invoice-extractor** (Python) reads GST purchase invoices (PDFs and scans) with an LLM, checks them against GST rules and against bills already received, and sends anything doubtful to a reviewer. Approved invoices become payables in recon-engine.
- **The dashboard** shows the match rate, the open exceptions by kind and ₹, and the invoice review queue.

All data in this repository is synthetic (§12).

## 2. Business problem and value

**How it's done today.** A small seller is paid through UPI, cards and wallets via a payment gateway. The gateway nets its fee and GST and pays out in batches, a day or more later, often several batches in one bank credit. To check that every order was paid in full, someone exports orders, the gateway's settlement report and the bank statement into a spreadsheet and matches them with lookups, usually monthly. On the other side, supplier invoices are typed into the accounting software by hand, and payments are ticked off against them from the bank statement.

**What goes wrong**, and what LedgerLoop does about each:

| Problem | What LedgerLoop does |
|---|---|
| An order is never settled, or settled short | `missing_settlement`, `partial_payment`, with the shortfall in ₹ (§7.2) |
| The gateway charges more than the contract rate | `excess_fee`, recomputing every fee from the contract (§7.4) |
| A refund is processed twice | `duplicate_refund` |
| A payout never reaches the bank, or arrives short | `missing_payout`, `batch_mismatch` (§7.3) |
| Money arrives that nobody can explain | `orphan_bank_credit` |
| A supplier bill is entered twice | the duplicate-bill check: the same supplier, financial year and invoice number (§7.8) |
| A bill is typed in wrong | LLM extraction plus GST rules; anything doubtful goes to review (§7.7, §7.8) |
| A supplier is paid twice, short, late or not at all | `duplicate_payment`, `payment_mismatch`, `overdue_payable`, `unexplained_debit` (§7.10) |
| Hours of manual matching | a run over 1M orders takes 11.9 s (§13) |

**What the measurements show** (§13; all on **simulated** data from `tools/datagen`, so they show the logic is right on known answers, not how messy real data is):
- reconciliation: every injected anomaly found, with the exact ₹ and no false positives, at 5,000, 100k and 1M orders (for example 17,109 / 17,109 at 1M);
- auto-match rate 99.5% at 1M orders; everything else is an exception for a person;
- payable matching: 2,297 of 2,301 expected matches on three 1,000-payable sets, and no payable matched to the wrong bank debit;
- invoice extraction accuracy on a real LLM: not yet measured (§12.5).

## 3. Features

Week 0 (infrastructure only; no business features yet):

- One-command local stack: `docker compose up --build` starts PostgreSQL 16 and the recon-engine API.
- `GET /health` reports process and database health (200 / 503).
- Database migrations are embedded in the API binary and applied at startup.
- CI on every push and PR: Rust fmt/clippy/tests against a real Postgres; Python ruff/pytest.

Week 1:

- Synthetic data generator (`tools/datagen`): orders, gateway settlement report and bank statement in realistic Indian formats. It injects 7 anomaly types at configurable rates, writes `ground_truth.csv` and adds malformed rows listed in `malformed.csv`. Seeded and reproducible ([§12.1](#121-synthetic-data-generator-toolsdatagen)).
- Idempotent import (`POST /imports`, `GET /imports`, `GET /imports/{id}`):
  - an exact re-upload creates nothing (file SHA-256);
  - overlapping files are deduplicated by natural key;
  - malformed rows are reported with line, raw text and reason, and never stop the import ([§7.1](#71-ingestion)).

Week 2:

- Reconciliation runs (`POST /recon-runs`, `GET /recon-runs`, `GET /recon-runs/{id}`, `GET /recon-runs/{id}/exceptions`): orders are matched to settlement lines and settlement batches to bank rows (by UTR, or by amount and date when the UTR is missing), and fees are checked against the contract. Every problem becomes an exception with a kind, a severity and the ₹ at stake ([§7.2](#72-matching-engine), [§7.5](#75-exceptions-workflow)).

Week 3:

- Generator: several payout cycles per day (`--cycles-per-day`) and multi-batch "sweep" credits without a UTR (`--sweep-rate`), with `payouts.csv` as the answer key for which batches each bank row pays ([§12.1](#121-synthetic-data-generator-toolsdatagen)).
- Many-to-one matching (Stage 4): a bank credit without a UTR that pays several settlement batches is matched by day totals, then by an exact subset-sum that must have exactly one solution ([§7.3](#73-many-to-one-settlement-matching)).
- Background jobs: `POST /reconciliations` queues a reconciliation that a worker process runs; `GET /jobs/{id}` reports its status and result. Workers claim jobs with `FOR UPDATE SKIP LOCKED`, hold leases renewed by heartbeats, retry with exponential backoff, and recover runs left behind by a crashed worker ([§7.6](#76-background-jobs)).
- Exception workflow: `GET /exceptions` (filter by run, kind and status), `PATCH /exceptions/{id}` (status, assignee, note) with an event history. A status belongs to the stable `exception_key`, so "resolved" carries over to later runs ([§7.5](#75-exceptions-workflow)).
- `GET /matches` (order, batch and payable matches of a run), `GET /reports/daily` (auto-match rate and ₹ at risk per IST day) and `GET /summary` (whole-run totals for the dashboard) ([§8](#8-api-reference)).
- Dashboard (`web/`, React): auto-match rate for orders, batches and payables; exceptions by kind with ₹ at stake (open + in review, or all statuses); and the invoice review queue with each invoice's reasons. Served by nginx on :3000, which proxies both APIs on the same origin ([§7.11](#711-dashboard)).
- Scale, measured at 1M orders (§13):
  - imports load with `COPY` through a staging table and skip duplicates with an anti-join under a per-kind lock: 39.0 s for 1,001,000 orders;
  - a full reconciliation takes 11.9 s (median of 3), with ~980 MB peak memory;
  - accuracy is 17,109 / 17,109 ([§7.1](#71-ingestion), decisions 23–26).

Week 4 (in progress):

- Invoice generator (`datagen-invoices`): synthetic GST purchase invoices in 5 layouts, some delivered as degraded JPEG scans, with 6 GST rule violations at exact counts and an answer key with every printed value ([§12.2](#122-synthetic-gst-invoice-generator-datagen-invoices)).
- GST rules, hand-written and property-tested: GSTIN check character, state codes, CGST+SGST vs IGST, lines vs totals, tax vs rate, grand total and round off, invoice-number format ([§7.8](#78-gst-validation-rules)).
- Invoice extractor service (`services/invoice-extractor`, FastAPI):
  - upload a PDF or photo; Claude reads it into a schema-checked JSON;
  - rules, an evidence check against the PDF text and per-field confidence decide whether a person reviews it;
  - a review queue with corrections;
  - approval writes a transactional outbox to recon-engine;
  - LLM cost and latency are logged per call ([§7.7](#77-invoice-extractor), [§7.9](#79-payables-integration)).
- Payable matching (reconciliation stage 5): approved payables are paired with bank debits by reference, exact amount, net of TDS or as a combined payment. Overdue payables, short or over payments, duplicate payments and unexplained supplier debits are flagged with the ₹ at stake ([§7.10](#710-payable-matching)).
- Payables in recon-engine: `POST /payables` receives approved invoices idempotently on the bill key (repeat → `200`, changed bill → `409`, never overwritten); `GET /payables` pages them ([§7.9](#79-payables-integration)).

## 4. Architecture

As built (week 5):

```mermaid
flowchart LR
    G["tools/datagen<br/>(synthetic CSVs + ground truth)"] -->|"curl POST /imports"| API
    C[Client] -->|HTTP :8080| API["recon-engine ROLE=api<br/>(Rust, axum)"]
    API -->|"import: parse, validate, COPY → staging → INSERT"| DB[(PostgreSQL 16)]
    API -->|"POST /reconciliations: INSERT INTO jobs"| DB
    W["recon-engine ROLE=worker × 2<br/>(same image)"] -->|"claim: FOR UPDATE SKIP LOCKED;<br/>heartbeat; load snapshot → reconcile() → write"| DB
    API -.->|startup: sqlx::migrate!| DB
    E["tools/eval<br/>(recon-eval)"] -->|"GET /jobs/{id}, GET /recon-runs/{id}/exceptions"| API
    G -.->|ground_truth.csv| E
    U[Reviewer / client] -->|"HTTP :8090 POST /invoices,<br/>PATCH, approve"| X["invoice-extractor<br/>(Python, FastAPI)"]
    X -->|"PDF / image → structured JSON"| L["Claude API<br/>(claude-opus-5-5)"]
    X -->|"schema extractor:<br/>invoices, extractions, outbox"| DB
    X -->|"outbox sender: POST /payables<br/>(idempotent on the bill key)"| API
    B[Browser] -->|":3000"| N["web: nginx<br/>(React build)"]
    N -->|"/api/recon/* (GET /summary, …)"| API
    N -->|"/api/extractor/* (review queue)"| X
```

**Data flows:**
- **Money in:** files upload (`POST /imports`) → parse and validate → stored idempotently → a run (`POST /reconciliations`, on a worker) → matches and exceptions → `/exceptions`, `/reports/daily`, `/summary` and the dashboard.
- **Money out:** invoice upload (`POST /invoices`) → LLM extraction → GST rules, evidence check and duplicate check → `extracted` or `needs_review` → a person approves → outbox → `POST /payables` → the next run matches it against bank debits (stage 5) → payable exceptions.

- **invoice-extractor** (Python, added in week 4): upload → LLM extraction (cached by file hash) → GST rules + evidence + confidence → `extracted` or `needs_review` → approve → outbox → recon-engine (§7.7–§7.9).

- **recon-engine** (Rust) has two flows.
  - **Import** (§7.1) parses and validates the three file types, and stores them idempotently.
  - **A reconciliation run** reads one consistent snapshot of the stored rows, runs the pure matcher (§7.2, §7.3) on a blocking thread, and writes that run's matches and exceptions. Runs are background jobs (§7.6): the API only queues them, and worker processes of the same binary (`ROLE=worker`) run them. `POST /recon-runs` still runs one synchronously, as a development shortcut.
- **tools/datagen** produces realistic synthetic files plus the answer key.
- **tools/eval** scores a run against that key (§12). CI runs this whole loop on every push.
- **web** (React, added in week 5) is a read-only dashboard served by nginx, which proxies both APIs on the same origin (§7.11).

The API waits for Postgres to be healthy (compose `service_healthy`), applies the embedded migrations, then serves requests. Nothing is listening until the migrations have finished.

## 5. Tech stack and why

| Layer | Choice | Why this over alternatives |
|---|---|---|
| Recon service | Rust (stable, currently 1.100) + axum 0.8 + tokio | Predictable performance and memory for the 1M-order matcher; the type system makes money and state bugs harder to write. axum is the tokio-native, tower-based default for Rust web services. |
| Database access | sqlx 0.9 (Postgres, rustls) | Plain SQL with optional compile-time checking, built-in migrations and `#[sqlx::test]`. An ORM (Diesel, SeaORM) would hide the SQL that matching depends on. |
| Database | PostgreSQL 16 (Docker) | `COPY` for bulk load, `FOR UPDATE SKIP LOCKED` for the job queue, transactional DDL for migrations. |
| Background jobs | A Postgres `jobs` table, claimed with `FOR UPDATE SKIP LOCKED`, leases and heartbeats (§7.6) | No extra infrastructure: the queue is transactional with the data it works on. Redis or a broker would add a service and a second source of truth for a few jobs a day. |
| Extractor service | Python 3.11, FastAPI, pydantic v2, psycopg 3, pypdf | The LLM SDKs and PDF tooling are best in Python; pydantic gives the structured-output schema and validation in one place. Its own schema in the same Postgres (decision 30). |
| LLM provider | Anthropic API, `claude-opus-5-5` by default, behind a `Provider` interface; JSON-schema structured output (§7.7) | Vision and structured output in one call. The interface keeps the pipeline testable offline (`FakeProvider`) and the model swappable; the default is to be revisited with measured accuracy and cost (decision 28). With no API budget, accuracy is measured with a local model through Ollama (decision 38, §13). |
| Dashboard | React 19 + TypeScript + Vite, plain CSS; nginx in the container (§7.11) | Small and standard; no UI or chart library to learn or explain for three panels. nginx gives one origin, so no CORS (decision 37). |
| Property testing | proptest (Rust) | Generates random inputs and shrinks failures to a minimal case; used for the money round trip and the matcher's invariants. |
| Python tooling | uv workspace (one `uv.lock`), ruff, pytest | One fast tool for environments, locking and running; one lockfile for all Python packages. |
| CI | GitHub Actions | Built into the GitHub repo; runs Postgres as a service container for integration tests. |

## 6. Data model

Migrations in `services/recon-engine/migrations/`:
- `20261207092929_ingestion.sql`: imported data;
- `20261207130140_matching.sql`: runs, matches, exceptions;
- `20261208100000_many_to_one.sql`: Stage 4 methods, partial unique index;
- `20261208120000_jobs.sql`: the job queue;
- `20261208140000_exception_workflow.sql`: exception states and events;
- `20261208160000_checkpoint.sql` and `20261208170000_order_matches_run_fk.sql`: drop the FKs on `order_settlement_matches` and switch id columns to `COLLATE "C"` (decisions 23–24).

**Conventions**
- **Money** is `BIGINT` paise everywhere. No floats, no `numeric`.
- **Instants** are `timestamptz`, stored as UTC. **Business days** are `DATE` in IST, stored explicitly (`orders.business_date`, `settled_on`, `value_date`), so SQL never converts time zones just to group by day.
- **Closed sets** (kind, method, status, txn_type) use `TEXT` + `CHECK`, not Postgres enums: adding a value later is a one-line constraint change instead of `ALTER TYPE`.
- **Blank references** (UTR, `ref_no`) are stored as `NULL`, never `''`.

```mermaid
erDiagram
    imports ||--o{ import_errors : "rejected rows"
    imports ||--o{ orders : loaded
    imports ||--o{ settlement_lines : loaded
    imports ||--o{ bank_transactions : loaded
    orders ||--o{ settlement_lines : "payment_id (logical)"
    recon_runs ||--o{ order_settlement_matches : produces
    recon_runs ||--o{ batch_bank_matches : produces
    recon_runs ||--o{ exceptions : raises
    orders ||--o{ order_settlement_matches : ""
    settlement_lines ||--o{ order_settlement_matches : ""
    bank_transactions ||--o{ batch_bank_matches : ""
    imports {
        bigint id PK
        text kind
        bytea file_sha256
        text account_ref
        int rows_total
        int rows_inserted
        int rows_duplicate
        int rows_rejected
    }
    orders {
        text order_id UK
        timestamptz created_at
        date business_date
        bigint amount_paise
        text payment_id
        text status
        bigint refunded_paise
    }
    settlement_lines {
        text txn_id UK
        text txn_type
        text payment_id
        text settlement_id
        text settlement_utr
        date settled_on
        bigint gross_paise
        bigint fee_paise
        bigint gst_paise
        bigint net_paise
    }
    bank_transactions {
        text account_ref
        bytea row_fingerprint
        date value_date
        text narration
        text ref_no
        bigint debit_paise
        bigint credit_paise
        bigint balance_paise
    }
    recon_runs {
        bigint id PK
        text status
        date as_of
        bigint elapsed_ms
        int exceptions_total
    }
    order_settlement_matches {
        bigint run_id "no FK (decision 23)"
        bigint order_id "no FK"
        bigint settlement_line_id "no FK"
        text method
    }
    batch_bank_matches {
        bigint run_id FK
        text settlement_id
        bigint bank_transaction_id FK
        text method
        bigint batch_net_paise
        bigint bank_amount_paise
    }
    exceptions {
        bigint id PK
        bigint run_id FK
        text kind
        text severity
        bigint delta_paise
        text exception_key
        text detail
    }
```

Orders and settlement lines are linked by `payment_id` logically, not by a foreign key. A settlement can arrive before its order export, or belong to no order at all, and that's exactly what reconciliation has to report, so the schema must allow it.

**`order_settlement_matches` has no foreign keys** (since week 3, decision 23). It holds about one row per order per run, and each FK ran a trigger per inserted row: at 1M orders the run-id FK alone took 27.0 s of a 30.7 s insert (J-006, J-011).
- The references hold by construction: the matcher writes the rows in one transaction from ids it has just read, and the run row exists before any result is written.
- Input rows and runs are never deleted.
- **Cost:** `TRUNCATE … CASCADE` and `ON DELETE CASCADE` no longer reach the table. A reset must name it explicitly, as `scripts/bench_import.sh` does; forgetting this left stale rows behind once (J-012).
- `batch_bank_matches` and `exceptions` keep their FKs, with only hundreds to thousands of rows per run.

**Machine identifiers use `COLLATE "C"`** (decision 24): `orders.order_id`, `settlement_lines.txn_id`, `bank_transactions.account_ref` and `exception_key` in all three exception tables. They compare as bytes, which is the right meaning for ids and the order Rust sorts them in, so keyset paging and in-memory sorting agree.

**Idempotency constraints**

| Level | Constraint | Catches |
|---|---|---|
| File | `imports_kind_file_sha256_key UNIQUE (kind, file_sha256)` | The same file uploaded again (also two simultaneous uploads of it) |
| Row | `orders_order_id_key UNIQUE (order_id)` | Orders repeated across exports |
| Row | `settlement_lines_txn_id_key UNIQUE (txn_id)` | Overlapping settlement reports |
| Row | `bank_transactions_account_fingerprint_key UNIQUE (account_ref, row_fingerprint)` | Overlapping statements; fingerprint = SHA-256 of (account, value date, narration, ref, debit, credit, balance), decision 7 |

**Correctness constraints** (the last line of defence behind the parsers; tested in `tests/schema.rs`)

| Constraint | Rule |
|---|---|
| `settlement_lines_net_arithmetic` | `net = gross − fee − gst` |
| `settlement_lines_sign_by_type` | payments positive, refunds negative |
| `orders_refund_within_amount` | `0 ≤ refunded ≤ amount` |
| `bank_transactions_one_side` | exactly one of debit and credit is > 0 |
| `imports_account_ref_only_for_bank` | bank imports have an account; others don't |
| `imports_counts_add_up` | inserted + duplicate + rejected = total |
| `order_settlement_matches_run_order_key`, `…_run_line_key` | within a run, each order and each settlement line is matched at most once |
| `batch_bank_matches_run_settlement_key` | within a run, each batch is matched at most once |
| `batch_bank_matches_run_bank_row_single_key` (partial unique index, `WHERE method IN ('utr','amount_window','amount_tolerance')`) | within a run, a bank row pays at most one batch through the one-to-one methods. Only the many-to-one methods (`day_total`, `subset_sum`, §7.3) may repeat a row: a sweep is one row paying several batches. Replaced the Week 2 `…_run_bank_row_key` constraint (migration `20261208100000_many_to_one.sql`). |
| `batch_bank_matches_method_check` | `method` is one of `utr`, `amount_window`, `amount_tolerance`, `day_total`, `subset_sum` |
| `exceptions_run_key` | `exception_key` is unique within a run |
| `exceptions_delta_paise_check` | `delta_paise ≥ 0` (the direction is in `detail`) |
| `recon_runs_finished_when_done`, `recon_runs_error_only_when_failed` | `finished_at` is set exactly when the run is no longer running; only failed runs carry an error |
| `jobs_lease_only_when_running` | a job has a lease exactly while it is `running` |
| `jobs_result_only_when_succeeded`, `jobs_attempts_within_max` | only a succeeded job has a result; `attempts ≤ max_attempts` |

**Exception workflow** (migration `20261208140000_exception_workflow.sql`, §7.5): `exception_states (exception_key PK, status open|in_review|resolved|ignored, assignee, updated_at)`. No row means `open`. `exception_events (id, exception_key FK, from_status, to_status, assignee, note, actor, created_at)` is append-only, indexed on `(exception_key, id)`. `actor` (migration `20261212120000_exception_event_actor.sql`) is who made the change; null for older events and for calls that name nobody. `exceptions.business_date` is the IST day an exception belongs to; it is null for runs made before the column existed.

**Jobs** (migration `20261208120000_jobs.sql`, §7.6): `jobs (id, kind, payload jsonb, status queued|running|succeeded|failed, attempts, max_attempts, run_after, lease_expires_at, locked_by, last_error, result jsonb, created_at, updated_at)`, indexed on `(status, run_after)` for the claim query. `recon_runs.job_id` (nullable FK) links a run to the job that produced it; it is null for `POST /recon-runs`.

**Payables** (migration `20261208180000_payables.sql`, §7.9): `payables (id, supplier_gstin, supplier_name, invoice_no, invoice_date, financial_year, total_paise, taxable_paise, source_invoice_id, received_at)`. `taxable_paise` (migration `20261209090000_payables_taxable.sql`) is the value before GST, which TDS is deducted on (§7.10). It is nullable, because payables sent before the extractor included it have none, and CHECKed `0 ≤ taxable ≤ total`. `payables_bill_key` is UNIQUE on `(supplier_gstin, financial_year, invoice_no)`, the same bill key as the extractor's `invoices_bill_key`. CHECKs: the GSTIN format, `invoice_no` normalised (`^[A-Z0-9/-]{1,16}$`), FY shaped `YYYY-YY`, `total_paise ≥ 0`. The three key columns use the byte collation (decision 24). `source_invoice_id` is `extractor.invoices.id` with no foreign key: the two services do not share tables. Ids can have gaps: an `INSERT … ON CONFLICT DO NOTHING` that finds the bill already present still uses up an identity value.

**Run model (decision 13):** each reconciliation run is a snapshot. It recomputes everything from the imported rows and writes its matches and exceptions under its own `run_id`, so runs are reproducible and comparable. `exception_key` (kind + entity, e.g. `excess_fee:pay_…`) is stable across runs, so a status or note carries from one run to the next (§7.5). Deleting a run cascades to its batch matches and exceptions, but not to its order matches, which have no foreign keys (decision 23).

**Payable matching** (migration `20261209100000_payable_matching.sql`, §7.10):
- `payable_matches (run_id, payable_id, bank_transaction_id, method reference|amount|tds|combined, paid_paise, tds_rate_bp)`:
  - unique on `(run_id, payable_id)`;
  - the partial unique index `payable_matches_run_bank_row_single_key` on `(run_id, bank_transaction_id) WHERE method <> 'combined'`, so only a combined payment may repeat a debit;
  - `tds_rate_bp` is one of 10, 100, 200 or 1000, required for `tds` and allowed for `reference` (a payment by reference made net of TDS);
  - foreign keys to the run (cascade), the payable and the bank row.
- `exceptions` gains `payable_id` (FK to `payables`) and the kinds `overdue_payable`, `payment_mismatch`, `duplicate_payment` and `unexplained_debit`.
- `recon_runs` gains `payables_matched` and `payables_unmatched`.

**Indexes:** the unique keys above, plus `import_errors (import_id, line_no)` for listing errors and `exceptions (run_id, id)` for paging a run's exceptions. The week 3 migrations add `jobs (status, run_after)`, `recon_runs (job_id)`, `exception_events (exception_key, id)` and the partial unique index on `batch_bank_matches`. The matcher reads whole tables into memory (decision 12), so it needs no lookup indexes. The list endpoints were measured at 1M orders; no further index was added, because none helped (§13).

**Invoice extractor: schema `extractor`** (decision 30; `services/invoice-extractor/migrations/0001_init.sql`). This is the same Postgres, a separate schema, owned by the Python service. recon-engine never reads it: approved invoices reach recon-engine only through the outbox and its API (§7.9).

| Table | Holds | Keys and constraints |
|---|---|---|
| `extractions` | One row per LLM outcome: sha256, model, prompt version, served model, stop reason, `output` jsonb (null if refused), `hops` jsonb, tokens, `cost_micro_usd`, `latency_ms`, `cache_hit` | Committed **before** the invoice row, so a paid answer survives a later failure. Partial index `(sha256, model, prompt_version) WHERE output IS NOT NULL` serves the extraction cache. |
| `invoices` | The file (`content` bytea, ≤ 10 MB, PDF/JPEG/PNG), status `needs_review / extracted / approved / rejected`, current `fields` jsonb (as extracted, then corrected), `corrected_fields`, `rule_results` jsonb, the parsed bill key (`supplier_gstin`, `financial_year`, `invoice_no_norm`), `invoice_date`, `grand_total_paise`, `duplicate_of` | `sha256` unique (the same file is one invoice). **`invoices_bill_key`**: a partial unique index on (supplier GSTIN, FY, normalised invoice number) `WHERE duplicate_of IS NULL AND status <> 'rejected'`, so one live invoice owns each bill. A later upload of the same bill is stored with `duplicate_of` set and goes to review; rejecting the owner releases the key. A CHECK rule: an approved invoice is not a duplicate and has a total. |
| `review_reasons` | `(invoice_id, code, field, detail)` | Replaced on every re-validation |
| `invoice_events` | Append-only history: `uploaded`, `corrected`, `approved`, `rejected`, `sent`, `send_failed`, with actor and detail | `(invoice_id, id)` index |
| `outbox` | One row per approved invoice: `payload` jsonb, status `pending / sent / failed`, `attempts`, `next_attempt_at`, `last_error`, `response_status` | `invoice_id` unique; partial index `(next_attempt_at, id) WHERE status = 'pending'` for the claim |
| `schema_migrations` | Applied file name and SHA-256 | A changed, already-applied file is an error |

Migrations are plain SQL, applied at startup by `db/migrate.py`:
- one transaction per file;
- under a session-level `pg_advisory_lock`, so two replicas starting together apply each file once (tested by racing two runners on an empty database).

## 7. Components

### 7.1 Ingestion


Code: `services/recon-engine/src/ingest/` (`orders.rs`, `settlements.rs`, `bank.rs`, the shared driver in `mod.rs`) and `src/money.rs`. All files are synthetic, in realistic Indian layouts (decision 6).

**Formats**

`orders.csv` (store export, one row per order, one payment per order):
```
order_id,created_at,customer_ref,amount,payment_method,payment_id,status,refunded_amount
ORD-0000123,2026-11-02T14:05:11+05:30,CUST-000042,1499.00,card,pay_8f3a1c2e000123,paid,0.00
```

`settlements.csv` (gateway "DemoPG" report, one row per transaction; the batch columns repeat on each row; refunds are negative):
```
settlement_id,settlement_utr,settled_on,txn_type,txn_id,payment_id,order_ref,txn_at,method,gross,fee,gst_on_fee,net
setl_20261104_01,DPGN261104000017,2026-11-04,payment,pay_8f3a1c2e000123,pay_8f3a1c2e000123,ORD-0000123,2026-11-02T14:05:11+05:30,card,1499.00,29.98,5.40,1463.62
```

`bank.csv` (Indian statement: DD/MM/YYYY, Indian digit grouping, separate debit and credit, running balance; `ref_no` may be blank):
```
txn_date,value_date,narration,ref_no,debit,credit,balance
03/11/2026,03/11/2026,NEFT CR-DEMOPG PAYMENTS PVT LTD,DPGN261103000009,,"1,46,362.40","10,53,884.10"
```

**File-level checks** (any failure rejects the whole file):
- the header must match the kind's columns exactly, in order. Matching is case-insensitive, and a UTF-8 byte order mark (common in Excel exports) is ignored.
- an empty file is rejected.

**Row-level validation** (a failing row is reported and skipped; the rest of the file is still imported):

| Rule | Applies to |
|---|---|
| Exact column count | all |
| Amounts: optional sign, Western or Indian grouping (commas checked strictly: `1,2,3` is rejected), at most 2 decimals, no exponent, no overflow | all money columns |
| Timestamps must be ISO-8601 **with an offset**. Without one the row is rejected: guessing the zone would shift business days. | `created_at`, `txn_at` |
| Real calendar dates (`31/02/2026` rejected) | all dates |
| Closed sets: method ∈ {upi, card, netbanking, wallet}; status; txn_type ∈ {payment, refund} | orders, settlements |
| `amount > 0`; status agrees with `refunded_amount` (paid → 0, refunded → amount, partially → in between) | orders |
| Payments positive, refunds negative; fee and GST ≥ 0; `net = gross − fee − gst` | settlements |
| Exactly one of debit and credit filled | bank |

The settlement check is only for **internal consistency**. Whether the fee itself is *correct* is the matcher's fee check (week 2), not a parse error.

**Normalisation**
- **Rupee strings → `i64` paise:** integer arithmetic only, no float at any point. A proptest checks the round trip in both groupings.
- **Timestamps → UTC**, plus an explicit IST `business_date`. Example: `00:30 +05:30` on 2 Nov is 1 Nov in UTC, but business day 2 Nov.
- **Blank UTR or `ref_no` → `NULL`.**
- **Bank rows** get a natural-key fingerprint: SHA-256 over length-prefixed (account, value date, narration, ref, debit, credit, balance). Length prefixes stop field boundaries from colliding (`"ab"+"c"` ≠ `"a"+"bc"`).

**Rejected-row report:** each `RowError` holds the 1-based line number (line 1 is the header), the raw line text and a reason that names the column, e.g. `amount: amount "433.005" has more than 2 decimal places`.

**Import flow** (`src/importer.rs`; no HTTP code, so a background job could call it directly):

```
SHA-256(file) → already imported? → return the original import (duplicate_file: true); nothing parsed or written
             → parse on a blocking thread (spawn_blocking: CPU work stays off the async workers)
             → BEGIN
                 INSERT INTO imports … ON CONFLICT (kind, file_sha256) DO NOTHING RETURNING id
                   (no id → a concurrent upload of the same file won: roll back, return that import)
                 SELECT pg_advisory_xact_lock(<imports>, <kind>)   -- one import per kind at a time
                 CREATE TEMP TABLE stage_<kind> (ord identity, <columns>) ON COMMIT DROP
                 COPY stage_<kind> (<columns>) FROM STDIN          -- text format, 1 MiB messages
                 INSERT INTO <table> SELECT …
                   FROM (SELECT DISTINCT ON (<key>) * FROM stage_<kind> ORDER BY <key>, ord) s
                   WHERE NOT EXISTS (SELECT 1 FROM <table> WHERE <key> = s.<key>)
                   ORDER BY ord;                                   rows_affected = inserted
                 INSERT the row errors (UNNEST batches of 5,000)
                 UPDATE imports SET counts, elapsed_ms
               COMMIT
```

Since week 3 the rows go in through `COPY` (decision 21; until then, batched `INSERT … SELECT FROM UNNEST(…)`, decision 9).
- The parsed, validated rows are serialised in memory to PostgreSQL's COPY **text** format: tab-separated, `\N` for NULL, and backslash escapes for `\`, tab and newlines. Text format keeps NULL and the empty string apart without per-column options, which CSV format doesn't.
- They are streamed into a temp staging table, and one `INSERT … SELECT` moves them into the real table.
- The staging table's `ord` column preserves file order. `DISTINCT ON (<key>) … ORDER BY <key>, ord` keeps the first occurrence of a key repeated inside one file, exactly as before.
- **Duplicates already stored are skipped with `NOT EXISTS`, not `ON CONFLICT DO NOTHING`** (decision 25). `ON CONFLICT` does a speculative insertion per row; at 1M orders the statement took 56–59 s with it and 32 s with the anti-join (J-011).
- **An anti-join is race-free only if nobody else inserts the same keys meanwhile.** So each import first takes a transaction-scoped advisory lock per kind (`pg_advisory_xact_lock`). Imports of the same kind run one after another; different kinds still run in parallel. `tests/imports.rs` uploads two overlapping files at once: without the lock the test failed 3 runs out of 5 (one import hit the unique index), and with it 5 out of 5 passed.
- Idempotency and the counts are unchanged; all week 1 import tests pass as they were.

The import log line now splits the time into `parse_ms` (hashing, duplicate lookup and parsing) and `write_ms` (the whole transaction). Measured at 100k rows with `ON CONFLICT`: parse 53–140 ms, write 5.8–6.7 s (§13, J-009). With the anti-join (decision 25): parse 48–180 ms, write 3.2–4.5 s.

- **Parsing happens before the transaction opens**, so the transaction only holds locks while writing.
- **One transaction per file:** a failure (e.g. the database restarting mid-import) leaves no partial import behind. Retrying is safe, because nothing was claimed.
- **Counts:** `rows_total = inserted + duplicate + rejected`, enforced by the `imports_counts_add_up` constraint. `rows_duplicate` counts valid rows already stored under their natural key, e.g. from an overlapping export.
- **Row errors still use `UNNEST` batches,** which bind one array per column, so a 5,000-row INSERT has about 10 parameters (Postgres allows at most 65,535 per statement).
- **Only the natural key is treated as a duplicate.** Any other constraint violation still raises an error instead of being silently dropped. The unique indexes remain the final guard: if an insert ever bypassed the lock, a clash would fail the import (and roll it back), not corrupt it.
- **Static SQL only:** sqlx 0.9 accepts only `&'static str` SQL, so queries can't be built from runtime strings. The shared column list is spliced in with `concat!`.
- **Rows containing a NUL byte are rejected:** Postgres `text` can't store NUL, so one such row would otherwise fail the whole import.

**Rejected rows** are stored in `import_errors` (line, raw text, reason). The import response includes the first 100; `GET /imports/{id}?limit=N` returns more.

**Cross-check with the generator** (`tests/parse_fixtures.rs`): on a committed fixture set (`tests/fixtures/small`, 600 orders, 3% malformed), the parsers reject exactly the lines listed in `malformed.csv` (18 orders, 18 settlements, 2 bank) and accept every other row. End to end (`tests/imports.rs`), the same fixtures go through `POST /imports`, and the reported line numbers match `malformed.csv` too.

### 7.2 Matching engine

Code: `services/recon-engine/src/recon/` (`matcher.rs`, `rules.rs`, `model.rs`, `subset.rs`).

`reconcile(input, tolerances) -> output` is a **pure function** (decision 12): rows in, matches and exceptions out. It does no I/O and reads no clock, and it never depends on HashMap iteration order, so the same input always gives the same output (tested by reversing the input). The database is read once per run, and the results are written in batches.

**Input:** all orders, all settlement lines, and the *gateway* bank rows (narration contains `DEMOPG`; rent, payroll and other noise are out of scope), plus `as_of`. `as_of` is the IST business day the run judges "overdue" against; by default it is the latest bank value date.

**Stage 1: orders ↔ payment lines.** First pass by `payment_id`; second pass by `order_ref` for orders still unmatched. Two passes mean a fallback can never take a line that another order matches exactly. Each line is used at most once; ties go to the earliest `txn_at`, then the lowest id. For each order:

| Check | Raises | Δ |
|---|---|---|
| no line, and `business_date + 3 days ≤ as_of` | `missing_settlement` | order amount |
| line gross < order amount | `partial_payment` | shortfall |
| `settled_on − business_date > 3` days | `delayed_settlement` | 0 (lag in `detail`) |
| payment line with no order | `unknown_settlement_line` | line gross |

An order that is unmatched but not yet past T+3 is counted (`orders_unmatched`) but raises nothing: it may still settle.

**Refunds.** Refund lines are grouped by `payment_id` and taken in time order. Once their running total passes the order's `refunded_amount`, each further line (or the part of it over the limit) is a `duplicate_refund`. *Limitation:* if the orders export is older than the gateway report, a genuine later refund looks like a duplicate.

**Fee check** (§7.4) on every payment line.

**Stage 2: settlement batches ↔ bank rows.** A batch is the lines sharing a `settlement_id`: signed net, `settled_on`, UTR. A bank row's amount is signed too (credit − debit), so a refund-only batch matches its recovery debit. A batch that nets to 0 moves no money and is skipped.

| Pass | Rule | Ties / ambiguity |
|---|---|---|
| A: UTR | `ref_no = settlement_utr`. The UTR is the gateway's own payout reference, so it decides on its own; a different amount raises `batch_mismatch`. | first unused row |
| B: exact amount | bank row has **no** UTR, `value_date` in `[settled_on, settled_on + 2]`, amount = batch net | nearest date, then lowest id |
| C: tolerance | no UTR, same window, \|amount − net\| ≤ max(1% of \|net\|, ₹1), same sign; raises `batch_mismatch` | accepted **only if** the batch has exactly one candidate *and* that row has exactly one candidate batch; otherwise both stay unmatched (decision 14) |

**Stage 4: many-to-one** (§7.3) runs **between passes B and C**, on the no-UTR rows still unmatched, for credits that pay several batches at once. The order is A → B → Stage 4 → C: all exact evidence (a UTR, an exact amount, an exact sum) is used before the one approximate pass. Until week 3 step 6, Stage 4 ran after pass C. A sweep member that happened to be within 1% of a short-paid single credit then made that credit ambiguous for pass C, so the `batch_mismatch` came out as a `missing_payout` plus an `orphan_bank_credit` (J-010, decision 22).

Leftovers: an unmatched gateway bank row is an `orphan_bank_credit` (Δ = amount), and an unmatched batch is a `missing_payout` (Δ = |net|). A row that *has* a UTR matching no batch is never used by passes B or C: a reference pointing nowhere is unexplained money, not a fallback candidate.

**Complexity** (n orders and lines, b batches, r gateway bank rows):
- stage 1, refunds and the fee check are O(n) hash lookups, plus O(n log n) to sort for determinism;
- pass A is O(b + r);
- passes B and C are O(b × r) scans. This is fine at a few batches per day (≈ 36 batches for 100k orders over 30 days at one a day); an interval index would replace it if batches per day grew a lot;
- Stage 4 is O(r × b) to find candidates, plus O(2^(k/2) · k) per row for the subset search over its k ≤ 30 candidates (§7.3).
- Memory: the whole run's input is in memory (decision 12).

**Tests:**
- `matcher.rs` unit tests: one or more per exception kind and per pass, including an ambiguous no-UTR case that must stay unmatched;
- `tests/matcher_props.rs` (proptest): consistent random data raises nothing; on damaged data, nothing is matched twice (a bank row pays several batches only through Stage 4, and then exactly their sum), deltas are ≥ 0, and the counts add up; Stage 4 properties in §7.3;
- `tests/matcher_fixtures.rs`: on both committed generator fixtures (`small`, and `sweeps` with 3 cycles a day and 6 sweeps), the exceptions equal `ground_truth.csv` exactly, ₹ amounts included. On `sweeps`, every batch → bank pairing also equals `payouts.csv`.

### 7.3 Many-to-one settlement matching

Code: `recon/matcher.rs` (`match_many_to_one`), `recon/subset.rs`. Decision 18.

**Problem.** A gateway sometimes pays several settlement batches with one bank credit (a "sweep"): two payout cycles that fell on a bank holiday, or a held payout released with the next one. If the credit carries no UTR, nothing in the bank row says which batches it pays; only its amount and date do. Stages 2A–C are one-to-one, so without Stage 4 a sweep shows up as one `orphan_bank_credit` plus a `missing_payout` per batch it paid: false alarms, with real money at stake in each.

**Input to Stage 4:** the gateway rows still unmatched after pass B that have **no UTR** (a row whose UTR matches no batch is unexplained money, as in Stage 2), and the batches still unmatched.

**Algorithm.** Rows are taken in (`value_date`, id) order. For each row, the **candidates** are the leftover batches with `settled_on` in `[value_date − 2, value_date]` and the same sign as the row, sorted by (`settled_on`, `settlement_id`). With fewer than 2 candidates there is nothing to do.
1. **Day totals.** Group the candidates by `settled_on`. If exactly one day has at least two batches whose nets add up to the row, the row pays that whole day (`day_total`). This is the common real case (a day's cycles paid together) and costs O(k), so it also works above the cap.
2. **Subset-sum.** Otherwise, if there are more than **30** candidates, the row stays unmatched and `subset_cap_exceeded` is counted. If not, a **meet-in-the-middle** search finds the subsets of candidates whose nets add up to the row exactly:
   - split the candidates into two halves and list every subset sum of each half (2^(k/2) sums each, with a bitmask of members);
   - sort one list; for every sum *s* in the other, binary-search for `amount − s`;
   - stop as soon as a second solution is found.

   **Exactly one** subset → matched (`subset_sum`). **Two or more** → unmatched and `subset_ambiguous` is counted: the bank row can't tell us which batches it paid, so a person must decide. **None** → unmatched.
3. A matched row and its batches are removed from the pool before the next row.

Matches are **exact only**: a many-to-one match never raises `batch_mismatch`. A tolerance on top of a subset search would find "solutions" almost everywhere. An unmatched row keeps its `orphan_bank_credit` exception, and its `detail` says when the cap or an ambiguity was the reason.

**Why the cap is 30 and the search is meet-in-the-middle.** Plain enumeration of k candidates is 2^k subsets: at 30 that's about 10⁹ per bank row. Meet-in-the-middle is O(2^(k/2) · k): at 30, two lists of 32,768 sums each, sorted. Above 30 the lists double with every extra candidate, and so does the chance of several exact solutions, which would only end as "ambiguous" anyway. With 3 payout cycles a day and a 3-day window, a row normally has fewer than 10 candidates, so the cap is a safety limit, not a working constraint. A unique-solution answer is worth more than a fast guess: ambiguity becomes an exception, never a match (the same rule as pass C, decision 14).

**Order dependence (accepted).** Because rows are processed one after another and take their batches away, the result could in principle depend on the order of rows. The order is fixed (`value_date`, id), so runs stay deterministic. Two sweeps could only compete for the same batch if both have an exact solution that uses it, which on real amounts in paise is rare. Searching for a globally consistent assignment would make this NP-hard across rows, for no measured benefit.

**Worked example** (unit test `a_sweep_of_three_out_of_five_batches_matches_by_subset_sum`). Leftover batches: `setl_3a` ₹110, `setl_3b` ₹230 (both settled on day 3); `setl_4a` ₹370, `setl_4b` ₹410, `setl_4c` ₹590 (day 4). A no-UTR credit of ₹1,070 arrives on day 5.
- Day totals: day 3 = ₹340, day 4 = ₹1,370. Neither is ₹1,070.
- Subset-sum over 5 candidates: halves {110, 230} and {370, 410, 590}. The left sums are 0, 110, 230, 340. For the right sum 960 (370 + 590), the search needs 110 → found. No other combination gives ₹1,070.
- Result: `setl_3a`, `setl_4a` and `setl_4c` are matched to the credit (`subset_sum`), and `setl_3b` and `setl_4b` stay `missing_payout`.

If the same credit could be made in two ways, for example batches ₹1,000 + ₹4,000 on day 3 and ₹2,000 + ₹3,000 on day 4 against a ₹5,000 credit, both day totals fit and the subset search finds two answers. Nothing is matched, and the credit's exception says "more than one set of the 4 candidate batches adds up to it" (test `two_subsets_that_fit_leave_everything_unmatched`).

**Run counters.** `subset_cap_exceeded` and `subset_ambiguous` are stored on `recon_runs` and returned by `GET /recon-runs/{id}`, so a rising count shows up without reading every exception.

**Tests:**
- `subset.rs`: unique, ambiguous (including two equal amounts), no solution, the full cap of 30;
- `matcher.rs`: a whole-day sweep (`day_total`), 3 of 5 batches (`subset_sum`), two fitting subsets (unmatched), over the cap (only a day total can match), a sweep and an orphan on the same day;
- proptests: meet-in-the-middle agrees with plain enumeration of every subset for up to 12 items (positive and negative amounts, so many collisions); a random 2–3 batch sweep is always found when no single batch explains it;
- `tests/matcher_fixtures.rs` on the `sweeps` fixture: exceptions equal `ground_truth.csv`, and every batch → bank pairing equals `payouts.csv`;
- `tests/recon_runs.rs`: the `sweeps` fixture through the API stores one `batch_bank_matches` row per swept batch;
- `tests/schema.rs`: a bank row may repeat only for the many-to-one methods.

### 7.4 Fee validation

**The check** (`recon/rules.rs`, `matcher.rs`): for every payment line, the expected fee and GST are computed with the rule below from the line's gross and the contracted MDR for its method. If `(fee + gst) − expected > 1 paisa`, an `excess_fee` exception is raised, with Δ = the difference. The 1-paisa tolerance absorbs a gateway rounding GST differently. The smallest overcharge the generator injects (+50 bps on a ₹49 order) is 24 paise, so the tolerance cannot hide a real one. An undercharge costs the merchant nothing and is not flagged. Contract rates are constants mirrored from the generator (a known duplication; a per-merchant contracts table is future work).

**Rounding rule** (already used by the data generator, `tools/datagen/src/datagen/rules.py`). All in integer paise, rounded **half-up, once per transaction**:

```
fee = round_half_up(gross_paise × mdr_bps / 10 000)
gst = round_half_up(fee × 18 / 100)
net = gross − fee − gst
```

Worked example: ₹1,499.00 by card at 200 bps.
- fee = 149 900 × 200 / 10 000 = 2 998 paise (₹29.98)
- gst = 2 998 × 18 / 100 = 539.64, rounded half-up to 540 paise (₹5.40)
- net = 149 900 − 2 998 − 540 = 146 362 paise (₹1,463.62)

Refunds carry no fee and no GST (the gateway keeps the fee on the original payment).

### 7.5 Exceptions workflow

Code: `recon/workflow.rs`, `routes/exceptions.rs`. Decision 20.

**Statuses:** `open` (the default; no state row), `in_review`, `resolved` and `ignored`. Any status may follow any other. Reopening a resolved exception is legitimate (the fix didn't hold), and the history shows it.

**Status belongs to the key, not to the row.** Every run is a fresh snapshot and writes new exception rows, but the same problem gets the same `exception_key` in every run. The status is therefore stored once per key in `exception_states`, and every query that returns exceptions joins it (`coalesce(status, 'open')`). Resolving `excess_fee:pay_…` in run 7 means it shows as `resolved` in run 8, 9, … without anything being copied forward. An exception that disappears (it was fixed at the source) simply stops appearing, and its state row stays, harmlessly.

**Changing it:** `PATCH /exceptions/{id}` with any of `status`, `assignee` (an empty string clears it) and `note`, by the id of the exception in any run, plus an optional `reviewer`: who is making the change. An `X-Reviewer` header, which the dashboard's nginx sets to the signed-in user, replaces the body's `reviewer` (decision 42). In one transaction it:
1. creates the key's state row if it has none (`INSERT … ON CONFLICT DO NOTHING`);
2. locks the state row (`SELECT … FOR UPDATE`), so two concurrent changes are serialised and each event's `from_status` is exact;
3. updates the state;
4. appends an event `(from_status, to_status, assignee, note, actor)`.

An unknown status, a body with none of status, assignee and note, an unknown field, or an empty or over-100-character reviewer is `422`, and nothing is written. `GET /exceptions/{id}/events` returns the key's history, oldest first.

**Business date.** The matcher stamps every exception with the IST day it belongs to, for the daily report:
- the order's business day for `missing_settlement`, `partial_payment` and `delayed_settlement`;
- the line's or batch's `settled_on` for `excess_fee`, `duplicate_refund`, `unknown_settlement_line`, `batch_mismatch` and `missing_payout`;
- the bank value date for `orphan_bank_credit`.

**Kinds** (each injected anomaly type has its own kind; two more exist for real-world cases the generator never creates):

| Kind | Anomaly type | Δ (₹ at stake) | `exception_key` |
|---|---|---|---|
| `missing_settlement` | missing_settlement | order amount | `missing_settlement:<payment_id>` |
| `partial_payment` | partial_payment | shortfall | `partial_payment:<payment_id>` |
| `excess_fee` | excess_fee | charged − expected (fee + GST) | `excess_fee:<txn_id>` |
| `delayed_settlement` | delayed_settlement | 0 (cash-flow delay; lag in `detail`) | `delayed_settlement:<payment_id>` |
| `duplicate_refund` | duplicate_refund | refund amount over the order's refunded total | `duplicate_refund:<txn_id>` |
| `batch_mismatch` | batch_mismatch | \|bank − batch net\| | `batch_mismatch:<settlement_id>` |
| `orphan_bank_credit` | orphan_bank_credit | \|bank amount\| | `orphan_bank_credit:<bank row fingerprint>` |
| `unknown_settlement_line` | (not injected) | \|line gross\| | `unknown_settlement_line:<txn_id>` |
| `missing_payout` | (not injected) | \|batch net\| | `missing_payout:<settlement_id>` |

Δ is never negative; the direction (over- or under-paid) is in `detail`. `exception_key` is stable across runs (bank rows use their import fingerprint, which doesn't change), which is what lets a status carry over from one run to the next.

**Severity:**
- `high`: Δ ≥ ₹10,000;
- `medium`: Δ ≥ ₹500, or the kind is `orphan_bank_credit` or `missing_payout`, whatever the amount (money with no explanation is an audit risk);
- `low`: everything else, including `delayed_settlement` (Δ 0).

### 7.6 Background jobs

Code: `services/recon-engine/src/jobs/` (`queue.rs`, `worker.rs`), `main.rs`. Decision 19.

**Why jobs.** A 100k-order run takes seconds, and a 1M run longer than an HTTP client should wait. `POST /reconciliations` therefore only inserts a row into `jobs` and returns `202 Accepted` with the job id. A worker process runs the reconciliation, and the client polls `GET /jobs/{id}`.

**One binary, three roles.** `ROLE=api` serves HTTP, `ROLE=worker` runs the worker loop, and `ROLE=all` (the default, for local development and CI) does both in one process. Compose runs one `api` container and two `worker` containers from the same image. Each process applies the migrations at startup (sqlx takes an advisory lock, so that's safe). On SIGTERM, the HTTP server stops accepting requests and the worker stops claiming but finishes the job it is running. Measured: `docker compose stop worker` with idle workers returned in 995 ms.

**Claiming.** One statement both selects and takes a job:

```sql
UPDATE jobs SET status = 'running', attempts = attempts + 1, locked_by = $worker,
                lease_expires_at = clock_timestamp() + $lease
WHERE id = (SELECT id FROM jobs
            WHERE (status = 'queued' AND run_after <= clock_timestamp())
               OR (status = 'running' AND lease_expires_at < clock_timestamp()
                   AND attempts < max_attempts)
            ORDER BY run_after, id
            FOR UPDATE SKIP LOCKED
            LIMIT 1)
RETURNING id, kind, payload, attempts, max_attempts;
```

`FOR UPDATE` locks the chosen row; `SKIP LOCKED` makes a second worker skip a row that another transaction has locked instead of waiting for it, so concurrent workers take different jobs and never block each other. Tested with 4 tasks racing for 40 jobs: every job claimed exactly once.

**Leases and heartbeats.** A claim sets `lease_expires_at = now + 60 s`. While the handler runs, a background task renews the lease every 20 s, so a missed heartbeat or two doesn't lose the job. If the worker dies, its heartbeats stop, the lease expires, and the claim query's second branch lets another worker take the job over: a new attempt.

**Fencing.** Every claim increments `attempts`, and `heartbeat`, `complete` and `fail` all include `WHERE attempts = <the attempt I claimed>`. A worker that was only paused (a long GC-style stall, a network partition) and comes back after losing its lease therefore can't overwrite the outcome of the attempt that replaced it: its updates match no row and it logs "lease lost". The same guard protects the run: the success update of `recon_runs` requires `status = 'running'`, so a run that the new attempt marked abandoned can't be committed as succeeded by the old worker.

**Retries and backoff.** A handler error is a failed attempt. If attempts remain, the job goes back to `queued` with `run_after = now + delay`, where

delay = min(5 s × 2^(attempt − 1), 5 min) × (1 ± 20% jitter)

so the delays are 5 s, 10 s, 20 s, … up to 5 min. The jitter spreads retries when many jobs fail together (a database restart, say), so they don't all hit it again in the same second. After `max_attempts` (3) the job is `failed` with `last_error`. The jitter's random number comes from `std`'s randomly seeded hasher, which avoids a `rand` dependency for one number.

**Crash recovery.**
- *A worker dies mid-job, attempts left:* the lease expires, and another worker reclaims the job. Before starting a new run, the handler marks any run of this job still `running` as `failed` ("abandoned: the job's lease expired before the run finished"). Without this, that run would stay `running` forever.
- *A worker dies on the last attempt:* the claim query won't take the job again (no attempts left), so each worker iteration first **reaps** such jobs: `status = 'failed'`, with "lease expired on the last attempt" in `last_error`.
- *The database is unavailable:* the worker logs the error and tries again after the poll interval; the process doesn't exit.

**What a job records.** `result = {"run_id", "elapsed_ms", "peak_rss_kb"}`. `peak_rss_kb` is the process's `VmHWM` (peak resident memory) from `/proc/self/status`. It is the peak since the worker *process* started, not for this job alone, and it is only available on Linux (the containers). First reading: a worker container reconciling the 100k dataset (release build; 2026-12-08; M1): `elapsed_ms` 8,206, `peak_rss_kb` 99,772 (about 97 MB).

**Tests** (`tests/jobs.rs`, real Postgres):
- concurrent claims never hand out a job twice;
- an expired lease is reclaimed, and the old worker is fenced out (heartbeat, complete and fail all refused);
- a failed attempt is not due before its backoff, and the last one ends `failed`;
- a lost last attempt is reaped;
- a worker iteration runs a queued reconciliation, linked through `recon_runs.job_id`;
- a reclaimed job marks the crashed attempt's run as abandoned;
- bad request bodies are a 422 and queue nothing.

The backoff schedule is unit-tested with jitter off, and at both ends of the jitter range.

### 7.7 Invoice extractor

Code: `services/invoice-extractor/src/invoice_extractor/extract/`. One file goes through:

```
file bytes ─ sha256 ─► cache? ──hit──────────────────────────────┐
                         │ miss                                   │
                         ▼                                        ▼
               rate limiter ─► Provider.extract ─► cache.put ─► normalise (normalize.py)
                                                                  │
                                                       parse (convert.py)
                                                                  │
                    GST rules (§7.8) ◄────────────────────────────┘
                    evidence check (PDF text layer)
                    confidence check
                         │
                         ▼
               review decision: needs_review (with reasons) | extracted
```

The duplicate-bill check needs the database and runs in the service layer (§6).

**Provider interface** (`provider.py`). `Provider.extract(bytes, media_type) -> ProviderResult` returns:
- the extraction;
- the requested and served model;
- the token counts per hop;
- the latency and stop reason.

A call with no usable extraction raises `ProviderError(kind)`:

| kind | Meaning | What happens |
|---|---|---|
| `refused` | The model, and any fallback, declined | Invoice goes to review (`llm_refused`); the tokens are still costed |
| `truncated` | Hit `max_tokens` | Review (`llm_truncated`) |
| `invalid_output` | No text, or JSON that doesn't match the schema | Review (`llm_invalid_output`) |
| `unavailable` | 429 / 5xx / connection error after the SDK's retries | Raised: nothing to review, try later |
| `config` | 400 / 401 / 403 / 404 | Raised: an operator must fix the key, model or request |

Implementations, chosen by `LLM_PROVIDER` (`providers.make_provider`, decision 38):
- `AnthropicProvider` (`anthropic`, the default): Claude through the paid API;
- `OllamaProvider` (`ollama`): a local vision model, no key and no per-token cost;
- `GeminiProvider` (`gemini`): Gemini's free tier, for synthetic invoices only;
- `FakeProvider`, for tests and CI: it answers by file hash, so no key, network or cost is needed.

All three real providers send the same system prompt and the same JSON schema, at `temperature` 0 where the API takes one (the Anthropic call uses `effort` instead), and map their failures to the same five kinds.

**The Ollama call** (`ollama_provider.py`). Plain HTTP (`httpx`) to Ollama's `POST /api/chat`, `stream: false`. The request fields were checked against Ollama's API reference.
- `format` = the JSON schema, so Ollama constrains decoding to it; `options`: `temperature` 0, `seed` 0, `num_ctx` 16,384, `num_predict` 8,192; `keep_alive` 30 minutes, so the model stays loaded between invoices.
- **Ollama takes text and images, not PDFs.** A PDF is sent as its **text layer** (pypdf, the same `pdf_text` the evidence check uses) **plus each page rendered as a PNG** at 110 dpi (pypdfium2). The text gives exact characters; the images give the layout, which a text dump loses (which number is in which column). A note in the user message says so. A JPEG/PNG scan is sent as it is.
- `done_reason` `length`, or `eval_count` reaching `num_predict`, is `truncated`; a reply that isn't valid against the schema is `invalid_output`. A 404 or "not found" is `config` with the `ollama pull` command to run; a 5xx, timeout (600 s) or refused connection is `unavailable`.
- The model is recorded as `ollama/<name>`.

**The Gemini call** (`gemini_provider.py`, SDK `google-genai` 3.8, async client). The bindings were read from the installed SDK (`GenerateContentConfig.model_fields`, `errors`), because the docs pages didn't cover the `generateContent` request body.
- The file as an inline part (`Part.from_bytes`; Gemini reads PDFs natively), then the same instruction. `system_instruction`, `temperature` 0, `response_mime_type` `application/json`, `response_json_schema` = the JSON schema.
- `prompt_feedback.block_reason`, or a `finish_reason` of `SAFETY`, `RECITATION`, `BLOCKLIST`, `PROHIBITED_CONTENT`, `SPII` or `IMAGE_SAFETY`, is `refused`; `MAX_TOKENS` is `truncated`. A 429 is `unavailable` (the free tier's quota); other 4xx are `config`.
- Thinking tokens (`thoughts_token_count`) are counted as output.
- The model is recorded as `gemini-free/<name>` on the free tier and `gemini/<name>` otherwise.
- **Synthetic invoices only:** on the free tier, Google may use prompts to improve its products (Gemini API pricing page, 2026-12-09). The key comes only from `GEMINI_API_KEY`.

**Zero cost** (`cost.py`): a hop whose model starts with `ollama/` or `gemini-free/` costs 0. The prefix comes from the provider, so a paid Gemini call (`gemini/…`) has no price and shows as unknown, never as free. Electricity and hardware are not counted.

**The Anthropic call** (`anthropic_provider.py`, SDK `anthropic` 2.18, async client). The bindings were checked against the installed SDK (`inspect.signature`) and the Claude API docs, not guessed.
- `client.beta.messages.create`, using the beta namespace because `fallbacks` and `betas` are beta parameters.
- The file goes in as a `document` block (PDF) or an `image` block (JPEG/PNG), base64, followed by a one-line instruction.
- `output_config.format` = JSON schema from `schema.py` (structured outputs). The reply is schema-valid JSON unless the model refused or was truncated. `stop_reason` is checked **before** reading content, and the JSON is still validated with pydantic.
- `output_config.effort` from config (`LLM_EFFORT`, default `medium`). Opus 5.5 always thinks, so effort is the only depth control. Its default is `medium`, but Sonnet 5.5's is `high`, so effort is always sent explicitly, which keeps model comparisons fair.
- Refusal fallback:
  - `fallbacks="default"` with beta `server-side-fallback-2026-07-01`: a declined request is re-run server-side on Anthropic's recommended substitute for that refusal category;
  - on a model without fallbacks (Haiku 5.5) the request runs on that model alone, so it is safe to send everywhere. `LLM_FALLBACKS=off` disables it;
  - each hop's tokens come from `usage.iterations` (with the hop's model), so a fallback is priced at each model's own rate.
- Retries: the SDK's own (`max_retries`, default 2, exponential backoff) for 429, 5xx and connection errors. Errors are caught most-specific first.

**Extraction schema** (`schema.py`). Every value is a string, **as printed**: amounts with their commas, GSTINs character for character.
- Each **header field** is `{value, confidence: high|medium|low, evidence}`. The header fields are:
  - supplier and buyer name and GSTIN;
  - invoice number;
  - invoice date (value as `YYYY-MM-DD`, evidence as printed);
  - place of supply (value as a 2-digit state code);
  - taxable, CGST, SGST and IGST totals, round off and grand total.
- **Line items** carry description, HSN, qty, unit price, taxable, rate (as printed), CGST/SGST/IGST (null when the row has no such column), and **one** confidence per line. Per-field evidence on every line would roughly double the output tokens, and output is the expensive side (5× input on every model used).
- The JSON schema is generated from the pydantic models.
  - `extra="forbid"` gives `additionalProperties: false`, which structured outputs require.
  - There are no length or range constraints, which aren't supported. A test checks both.

**Prompt** (`prompt.py`, `PROMPT_VERSION = "v1"`, part of the cache key). The main instruction: *report exactly what is printed, even when it looks wrong; never correct, compute or complete a value*. A model that fixes a wrong total would hide exactly the error the GST rules exist to catch. The prompt also defines the three confidence levels and asks for the shortest evidence (the number itself, the date as printed).

**Normalisation** (`normalize.py`, decision 39). Code, not the model, fixes two systematic slips measured on the local model (§13), so every provider gets the same treatment:
- **A date copied as printed** is read **day first**, the Indian convention: `02/11/2026`, `02-11-2026`, `02.11.2026` (the same separator twice), `02 Nov 2026`, `2 November, 2026`. A 2-digit year, an unknown month or an impossible date is left alone, so parsing still reports it as `unreadable_value`.
- **A tax head the invoice doesn't print is cleared.** With a PDF text layer, a head whose label (`CGST`, `SGST` or `UTGST`, `IGST`) appears nowhere in the text can't have been charged, so the model's value for it, in the totals and on every line, becomes null (not charged).
  - A printed head is never touched. A supplier who charged CGST + SGST on an inter-state supply printed those labels, so the `tax_heads` rule still fails (tested on the generator's `wrong_tax_split` invoices).
  - A scan (no text layer), or a text layer that names no tax head at all, is left unchanged.
- **Fields a reviewer has corrected are skipped**, so a correction is never undone.
- **Kept and recorded:** the model's output is stored unchanged, in `extractions`, which is also the cache. The normalised copy is the invoice's `fields`, what the rules, the evidence check and approval use. Every change (field, before, after, why) goes into the invoice's `uploaded` or `corrected` event.
- **How it fits the prompt's rule** ("never correct a value"): a wrong *printed* amount still reaches the rules unchanged. Normalisation only re-spells a date, and drops a value the page provably doesn't carry.

**Parsing** (`convert.py`). Text → `GstInvoice`, using `parse_amount` and `parse_rate_bp` (§7.8):
- a null tax-head total is 0;
- the place of supply is the first 2-digit group of its value;
- every value that fails to parse is reported by field (`unreadable_value`), never guessed. Then the rules can't run, and the invoice goes to review.

**Evidence check** (`evidence.py`). For a PDF with a text layer (pypdf), for each key field:
1. the evidence must occur in the page text;
2. for a verbatim field (GSTIN, invoice number, amounts), the value must occur in its evidence.

Both comparisons ignore case and all whitespace, because text extraction splits lines unpredictably.
- This catches a made-up value, or one read from the wrong place (both tested on generated PDFs).
- Photos and scanned PDFs have no text layer, so they rely on confidence alone.

**Review decision** (`review.py`):
- `needs_review` when any reason exists:
  - `rule_failed` (per rule);
  - `duplicate_invoice` (service);
  - `low_confidence` (a key field or a line not `high`);
  - `evidence_not_found`;
  - `unreadable_value`;
  - `llm_refused` / `llm_truncated` / `llm_invalid_output`.
- Otherwise `extracted`, ready to approve.
- The key fields are those that decide who is paid, how much, and whether the tax credit can be claimed: both GSTINs, invoice number and date, place of supply, and the six totals. Names are not key fields, because the GSTIN identifies the party.

**Cache** (`cache.py`). Key = (file SHA-256, model, prompt version).
- The same file is never sent twice for the same question. A hit costs ₹0, has 0 ms provider latency, and is logged as `cache_hit=True`.
- A new model or prompt version is a new key.
- The service keeps the cache in Postgres (§6); `MemoryCache` is for tests, and `NoCache` for the eval's measured runs.

**Rate limit** (`ratelimit.py`). In-process: at most `LLM_MAX_CONCURRENCY` calls at once (a semaphore) and at most `LLM_REQUESTS_PER_MIN` starts in any 60 s window (a sliding window; waiters sleep until the oldest start leaves the window).
- The limits are per process: with several replicas, divide the account's limits between them.
- 429s that still happen are retried by the SDK.

**Cost** (`cost.py`):
- A price in USD per million tokens is numerically micro-USD per token, so prices are integers in micro-USD per **million** tokens, and cost = tokens × price / 10⁶, half up. Opus 5.5 at 3,000 in / 900 out = 12,000 + 18,000 = **30,000 micro-USD ($0.03)**.
- Rupees use `USD_INR`, a configured assumption held as paise per USD (88.00 → 8,800); $0.03 → ₹2.64. Reports sum the micro-USD and convert once, so per-call paise rounding doesn't add up.
- A model missing from the price table gets cost `None`: its tokens are stored and a warning is logged.

| Model (USD per MTok) | Input | Output | Cache read | Cache write (5 min) |
|---|---|---|---|---|
| claude-opus-5-5 | 4 | 20 | 0.20 | 5 |
| claude-sonnet-5-5 | 2 | 10 | 0.10 | 2.50 |
| claude-haiku-5-5 | 0.10 (0.50 above 100K prompt tokens) | 0.50 (2.50) | 0.01 | 0.125 |
| claude-opus-5, claude-opus-4-8 (fallback targets) | 5 | 25 | 0.50 | 6.25 |

Each call logs: file hash prefix, served model, cache hit, tokens in/out, micro-USD, ₹ (paise), latency. Never the key, never the file content.

**Tests** (`tests/test_extract.py`, 25, all with `FakeProvider` or a stub SDK client):
- the schema meets the structured-output limits;
- request shape (document vs image block, fallbacks on/off);
- every stop reason and API error maps to its `ProviderError` kind;
- a fallback's hops are priced per model;
- cost arithmetic, including Haiku's long-prompt tier and cache tokens;
- the cache prevents a second call;
- the limiter caps concurrency at 3 of 12, and spaces 5 requests at 2/min to 0, 1, 60, 61, 120 s (fake clock).
- The review decision on 30 generated invoices, PDFs and scans:
  - a perfect read gets exactly its injected rule flag and no evidence misses against the real text layer;
  - a planted value fails the evidence check;
  - medium confidence and unreadable values go to review;
  - a refusal goes to review with its tokens costed;
  - an outage raises.

### 7.8 GST validation rules

The LLM only *reads* the invoice. Whether the invoice is a valid GST invoice is decided by hand-written, tested Python in `services/invoice-extractor/src/invoice_extractor/gst/`. A model can't be unit-tested, and a rule like "tax = taxable × rate" has one right answer.

`validate(invoice) -> list[RuleResult]` runs every rule and returns one result per rule: `rule`, `passed`, `detail` (in words), and `delta_paise`, the money at stake where there is a figure. Each rule is independent, so a reviewer sees all problems at once, and an invoice with one defect fails exactly one rule. The input is already parsed to integer paise (`gst/money.py`, below); GST rates are integer **basis points** (18% = 1800), so fractional rates such as 0.25% and 1.5% stay integers too.

| Rule | Why it matters | How it is checked |
|---|---|---|
| `supplier_gstin`, `buyer_gstin`: format and check character | A mistyped or invented GSTIN means the buyer can't claim input tax credit: the supplier's return won't show the invoice under the buyer's GSTIN. | Uppercase, spaces removed; 15 characters matching `99AAAAA9999A9Z9` (state, PAN, entity number 1–9/A–Z, `Z`, check); the check character recomputed with the GSTN mod-36 algorithm. Any single-character typo changes the check character (property test). |
| `state_code` | The state decides which tax heads apply; an unknown code means a misread or a fake GSTIN. | The two GSTIN state prefixes and the printed place of supply must be in the code table (01–38, 97, 99). |
| `tax_heads`: CGST + SGST vs IGST | Wrong heads send tax to the wrong government; the buyer can't use the credit until the supplier issues a corrected invoice. | Intra-state when the supplier's GSTIN state = place of supply: CGST + SGST, no IGST. Otherwise IGST only. If no place of supply is printed, the buyer's GSTIN state is used (goods delivered to the buyer). `delta_paise` = the tax charged under the wrong heads. |
| `line_sum`: line items sum to total | A total that doesn't match its lines means a typo or a tampered total, and the amount payable is in doubt. | Σ line taxable = taxable total, **exactly**; the same for CGST, SGST and IGST when the lines print them. Both sides are printed by the supplier from the same numbers, so there is no rounding excuse. |
| `line_tax`: tax = taxable × rate (± tolerance) | Over-charged tax is cash out of the buyer's pocket until the credit is claimed, and an under-charge is a liability later. | Per line and per head: CGST = SGST = round(taxable × rate / 2) intra-state, IGST = round(taxable × rate) inter-state, half up to the paisa; **±1 paisa** allowed per head, so suppliers that truncate or round half-to-even pass. Lines are judged on the heads they actually charge, so a wrong split is `tax_heads`' finding only. If no line prints tax, the invoice's tax total is compared with the lines' implied tax, ±1 paisa per line per head. |
| `grand_total` | The amount to pay. | taxable + tax + round off = grand total **exactly**, and \|round off\| ≤ ₹1. With no round off printed, \|grand total − (taxable + tax)\| ≤ ₹1. |
| `invoice_no`: ≤ 16 characters | CGST Rules, rule 46(b): a serial number of at most 16 characters, using letters, digits, `-` and `/`. | Length after trimming, then the allowed characters. |
| `duplicate_invoice`: unique per supplier per FY | The same bill paid twice. | Not in `validate`: it needs the other invoices. Key = (supplier GSTIN, financial year, invoice number with case and spaces ignored); the database enforces it with a unique index (§6). `INV/26-27/0042` and `inv/26-27/0042` are one bill; `INV-26-27-0042` is another. FY runs April–March: 31 Mar 2027 is in 2026-27. |

**Not checked:**
- the rate against the HSN code;
- the rate against the slab structure in force on the invoice date. From 22 Sept 2025 most goods moved to 5% / 18% / 40%, and the generator still uses 12% and 28%;
- e-invoice IRN / QR codes;
- reverse charge;
- the buyer GSTIN being *ours*.

**Money parsing** (`gst/money.py`):
- `parse_rupees` mirrors recon-engine's `money::parse_rupees` rule for rule, and the tests reuse the Rust cases:
  - optional sign; Western or Indian grouping (commas checked: first group 1–3 digits, middle 2 or 3, last 3); 0–2 decimals;
  - no exponents; anything over `i64` rejected;
  - non-ASCII digits rejected (Python's `isdigit` would accept `١٢٣`).
- `parse_amount` also strips what invoices print around amounts: `₹`, `Rs.`, `INR`, a trailing `/-`, with the sign before or after the mark.
- `parse_rate_bp` reads `18%`, `0.25`, `12.5 %` into basis points.

**Tests** (`services/invoice-extractor/tests`):
- worked examples for every rule, with the arithmetic in the docstrings;
- hypothesis: 300 random valid invoices (1–10 lines, intra- and inter-state, 10 rates including 0) pass every rule, and 300 single mutations each fail exactly the rule they target;
- the invoice generator's answer key: for 5 seeds × 50 invoices, built from the *printed text* through the parser, every invoice gets exactly its injected flags;
- breaking the code on purpose (tolerance set to 10¹², or the check character ignored) fails 8 tests each.

### 7.9 Payables integration

Matching the payables against bank debits is stage 5 of the matcher (§7.10).

**From approval to recon-engine: a transactional outbox** (decision 31, `services/invoice-extractor/src/invoice_extractor/outbox.py`).

1. `POST /invoices/{id}/approve` sets `status = 'approved'` and inserts the `outbox` row with the payload, **in the same transaction**. An approved invoice is therefore always queued, and nothing is queued without an approval. There is no "approved, but the HTTP call failed" state to repair.
2. The sender, an asyncio task in the app's lifespan, claims one due row:
   - `UPDATE … WHERE id = (SELECT … FOR UPDATE SKIP LOCKED LIMIT 1)`, the same pattern as recon-engine's jobs (§7.6);
   - the claim pushes `next_attempt_at` forward by a lease (`OUTBOX_LEASE_SECS`) and counts the attempt, then commits.
3. It POSTs the payload to `RECON_URL/payables` **outside** any transaction:
   - `200` / `201`: the row is marked `sent`, and an event is recorded;
   - `400`, `409` or `422`: the row is marked `failed`, for a person to look at, because resending the same payload can never succeed. A `409` means recon-engine already holds this bill with different amounts;
   - anything else (`5xx`, no answer, and also `404`, `401` or `429`): the row is retried after `min(cap, base × 2^(attempt−1))` with equal jitter (half fixed, half random).
4. Each outcome is written only if `attempts` still equals the claimed value. A slow send whose lease ran out can't overwrite a newer claim's result.

A `404` is retried because the compose check found it: before recon-engine had `POST /payables`, every send got a 404. Treating that as final would have dropped every approved payable; instead they waited in the outbox and went through once the endpoint existed (attempt 10, in compose). The same holds for an older recon-engine during a rolling deploy. A row stays `pending` across an extractor restart (checked in compose: attempt 4 before the restart, attempt 5 after).

**Delivery guarantee:** at least once, plus an idempotent receiver. A crash after recon-engine accepted but before the row was marked `sent` means a re-send after the lease. recon-engine answers `200` for an identical payload on the same bill key, so the payable is recorded once (tested with a mock recon-engine).

**Payload:** `supplier_gstin`, `supplier_name`, `invoice_no`, `invoice_date`, `financial_year`, `total_paise` (the grand total), `taxable_paise` (the taxable total, added in week 5) and `source_invoice_id`. The invoice number is sent normalised (case and spaces removed), the same form the duplicate key uses.

**The receiving end: recon-engine `POST /payables`** (`services/recon-engine/src/payables.rs`, `src/routes/payables.rs`).

1. **Parse.** The body is parsed from raw bytes with serde, as in `POST /reconciliations`, so a malformed body is a JSON `422` from our error type and not axum's plain-text rejection. Unknown fields are refused (`deny_unknown_fields`), and `total_paise` must be a JSON integer: `123.5` is a `422`, never rounded.
2. **Validate**, reporting every problem at once (`422`):
   - the GSTIN format and its mod-36 check character (the same algorithm as the extractor, tested against published GSTINs);
   - `supplier_name` 1–200 characters after trimming;
   - `invoice_no` already normalised: 1–16 characters of `A-Z 0-9 - /`;
   - `financial_year` equals the FY of `invoice_date` (April–March);
   - `total_paise ≥ 0`;
   - `taxable_paise`, if present, between 0 and `total_paise`.

   `taxable_paise` is optional, so an outbox row queued by an older extractor still delivers. The receiver is tolerant of a field that was added later, which lets the two services deploy in either order. A payable without it can't be matched by the TDS rule (§7.10).

   The extractor checked all of this before approving, but this is recon-engine's boundary, and it should not trust its callers. The table's CHECKs stand behind both.
3. **Insert or recognise a repeat**, in one statement: `INSERT … ON CONFLICT ON CONSTRAINT payables_bill_key DO NOTHING RETURNING …`.
   - A row comes back: `201` with the payable.
   - Nothing comes back: the bill exists. It is read and compared with the request on `supplier_name`, `invoice_date`, `total_paise`, `taxable_paise` and `source_invoice_id`. If they are all equal, this is the same delivery again: `200` with the stored payable, which keeps its original `received_at`. If any differ: `409` `{error, differing_fields, existing}`. The stored payable is **never overwritten**, and the extractor marks its outbox row `failed` for a person to look at.

   Two concurrent deliveries of the same bill are safe without a lock. The unique constraint lets exactly one insert win, and the other sees the winner (tested with 8 parallel requests: one `201`, seven `200`, one row).

**Why compare instead of upserting:** an `ON CONFLICT DO UPDATE` would make a corrected total silently replace a payable that week 5 may already have matched to a bank debit. A bill whose amount changed is a business event (a credit note, or a mistake), so it is surfaced as a conflict.

**`GET /payables`** pages in id order with a keyset cursor (`after_id` → `next_after_id`, `limit` default 100, max 1,000), optionally for one `supplier_gstin`. Week 5's matcher and the eval read payables through it.

### 7.10 Payable matching

Stage 5 of the matcher (`services/recon-engine/src/recon/payable_match.rs`, decisions 32–34). It pairs approved payables (§7.9) with the bank debits that pay them, inside the same reconciliation run and snapshot as stages 1–4. Like the rest of the matcher, it is a pure function: rows in, matches and exceptions out.

**What it looks at:**
- **Debits:** every bank row with a negative amount whose narration lacks the gateway marker (`DEMOPG`). Gateway debits are refund recoveries and belong to stage 2.
- **Supplier key:** the first 12 letters and digits of the supplier name, uppercased, after a leading "M/S" (`Konkan Cartons` → `KONKANCARTON`). A debit *names* a supplier when its narration, squashed the same way, contains the key. Narrations are truncated by the bank, and 12 characters survive a 20-character payee field. A key shorter than 4 characters is not used: it would occur in narrations by chance.
- **Reference:** the invoice number squashed the same way (`INV/26-27/0042` → `INV26270042`). It is used only if it has at least 6 characters, because a short number like `0042` would match unrelated digits.
- **Window:** a debit is a candidate for a payable only from the invoice date to 120 days after it. Advance payments, made before the invoice, are not matched (§16).

**The cascade.** Strongest evidence first. Each rule runs over every payable, oldest invoice first, before the next rule starts. A weaker rule therefore can't take a debit that a stronger rule would have given to another payable: a debit naming invoice 0002 goes to 0002 even if an older invoice 0001 has the same total (tested).

| # | Method | Rule | Uniqueness |
|---|---|---|---|
| 1 | `reference` | The narration names the supplier **and** the invoice number. The payable takes that debit whatever the amount. If neither the total nor TDS explains the amount, it also raises `payment_mismatch` with the difference (short or over). | The earliest free debit naming the invoice. A later one is a duplicate (below). |
| 2 | `amount` | The narration names the supplier; the debit is exactly the total. | The earliest free candidate. Two invoices of one supplier with the same total pair with its debits in date order; either way both are paid. |
| 3 | `tds` | The narration names the supplier, and the debit is within ₹1 of `total − round_half_up(taxable × rate / 10,000)` for exactly one rate: 0.1% (194Q), 1% or 2% (194C), or 10% (194J). The ₹1 covers TDS rounded to the paisa or to the rupee. Needs `taxable_paise`. | **Mutually unique**: the payable has exactly one such debit, and the debit exactly one such payable. Otherwise nothing is matched. This is the same rule as the batch tolerance pass (§7.2), because a tolerance can fit more than one pair. |
| 4 | `combined` | A leftover debit naming a supplier pays the only subset (at least two) of that supplier's open payables, in their windows, that adds up to it exactly. Uses the meet-in-the-middle subset-sum of §7.3, capped at 30 candidates. | Exactly one subset. Two subsets that fit leave the debit unexplained, with a note saying so. |

**After matching:**
- An **unmatched payable** whose due date (invoice date + 45 days) is on or before the run's `as_of` raises `overdue_payable` for the total. Its `business_date` is the due date. A payable not yet due raises nothing.
- A **leftover debit that names a known supplier** raises `duplicate_payment` if it repeats a payment already matched to one of the supplier's payables in its window: it names that invoice, or its amount is that invoice's total or total net of TDS. Otherwise it raises `unexplained_debit`. Both carry the debit's full amount.
- **A debit that names no supplier** (rent, salary, GST challans, bank charges) is outside this stage's scope and raises nothing.

| Kind | Exception key (stable across runs) | ₹ at stake | References |
|---|---|---|---|
| `overdue_payable` | `overdue_payable:<GSTIN>/<FY>/<invoice no>` | the total | `payable_id` |
| `payment_mismatch` | `payment_mismatch:<GSTIN>/<FY>/<invoice no>` | the difference | `payable_id`, bank row |
| `duplicate_payment` | `duplicate_payment:<debit fingerprint>` | the debit | `payable_id` (the invoice paid twice), bank row |
| `unexplained_debit` | `unexplained_debit:<debit fingerprint>` | the debit | bank row |

The severity follows §7.5's thresholds. `unexplained_debit` is at least medium, like an orphan credit, because money has left the account with no explanation.

**Determinism:** payables are sorted by (invoice date, id) and debits by (value date, id) before any rule runs. Every "earliest" choice follows that order, and tie counts come from complete passes, never from HashMap iteration order. A test reverses both inputs and gets the same matches and exceptions.

**Cost:** the candidate lists are built with one scan of the debits per distinct supplier key, then filtered by window. A reverse index (debit → payables) serves the combined rule and the duplicate check, so no rule rescans every payable for every debit.

**Tests** (`payable_match.rs`, 13):
- one case per rule;
- a mismatch that is short;
- a reference payment net of TDS, which is not a mismatch;
- a reference beating an earlier payable's equal total;
- equal totals paired in date order;
- an ambiguous TDS pair, and TDS without a taxable value;
- three of four invoices paid by one debit;
- ambiguous and unambiguous combinations;
- duplicates by reference and by amount;
- the overdue boundary day;
- debits before the invoice date, and gateway debits;
- independence from input order.

**Storage:** the run loads payables in the same `REPEATABLE READ` snapshot as the other inputs (§7.6). The matches go to `payable_matches` in the run's write transaction, and the exceptions to `exceptions`, the same way as stages 1–4 (§6).

**End to end** (`tests/payable_matching.rs`, on the committed fixture `tests/fixtures/payments`: `datagen-payments --count 120 --per-anomaly 4 --seed 5`):
- import the statement, post the 120 payables, run a reconciliation;
- every match equals the answer key: the same method and the same debit for every payable that should match, and nothing for the others;
- the exceptions are exactly the 16 injected ones (4 of each kind), with their amounts;
- a second run has the same exception keys;
- `/matches?type=payable` pages and filters by date.

**Measured accuracy** is in §13; the scoring method is in §12.4. On three 1,000-payable test sets, 2,297 of 2,301 expected matches were correct, with no wrong matches. At 5× the invoice density, combined payments degrade (72.7%), but every match made is still the right debit.

### 7.11 Dashboard

`web/` is a Vite + React + TypeScript app: four pages behind a top bar, with **react-router** for the addresses and hand-written CSS with design tokens (a light and a dark set; decision 41). No UI or chart library.

| Page | Address | Source | Shows |
|---|---|---|---|
| Overview | `/` | `GET /summary`; extractor `GET /invoices?status=needs_review&limit=200` | four headline figures (money at risk, orders auto-matched, supplier bills paid, invoices to review; "200+" beyond one page); money at risk by problem, grouped into sales and settlements vs supplier payments, largest ₹ first, with a total; the three match rates with bars. Each problem links to its list with `status=open,in_review`, the same set its count totals |
| Exceptions | `/exceptions?kind=&status=` | `GET /exceptions` (25 a page), `GET /exceptions/{id}/events` | filters for problem and status, kept in the address (so a view can be bookmarked or shared); a table of problem, reference (order, batch, UTR or bill), business date, ₹, severity and status. A row opens a side panel: what happened, the amount, every reference, and the status history |
| Invoices | `/invoices?status=` | extractor `GET /invoices` (25 a page), `GET /invoices/{id}`, `POST /invoices` | tabs for needs review, ready to approve, approved, rejected and all; supplier name and GSTIN, number, date, total, and the first reason in words with "+N more". A row opens a side panel: the reasons, every field as read with its confidence and printed text, the lines, the GST checklist and the file. *Upload invoices* opens a panel that uploads files (below) |
| Data | `/data?job=` | `POST /imports`, `GET /imports`, `POST /reconciliations`, `GET /jobs/{id}`, `GET /recon-runs` | import a statement file; recent imports; start a reconciliation and follow its job; recent runs (below) |

- **Side panels** are the native `<dialog>` opened with `showModal()`: the browser traps focus, makes the page behind inert, closes on Esc and returns focus. A click on the backdrop also closes it.
- **Rows** are opened by one real button per row whose `::after` covers the row, so a click anywhere works and the keyboard reaches each row once.
- **Paging** is keyset, like the APIs: next follows `next_after_id`, previous pops a stack of cursors, and changing a filter starts again from page 1. The exceptions list is in id order (the API's keyset order), not ₹ order (§16).
- **Loading, empty and error states** are per panel: grey placeholder rows while loading; a sentence for an empty list; "recon-engine is not reachable" for one service down while the rest of the page works.
- **Narrow screens:** one column of figures, the navigation scrolls, and wide tables scroll sideways.

**Actions** (decision 42). Behind the sign-in, the side panels change things, and the top bar says who is signed in (`GET /api/me`):
- **an invoice that is open** (needs review, or ready): *Approve* (enabled only when nothing is in doubt; if the service still refuses with `409`, the panel lists the reasons it sent); *Correct fields*, a form of the header fields, which sends every changed field plus every field a reason points at, so saving also confirms the flagged values as shown (that is how the API clears a doubt), and the invoice is re-checked; *Reject*, which needs a reason. Line items are not editable here (the API takes them; §16). The panel shows the invoice's history: who uploaded, corrected, approved or rejected it;
- **an exception**: status, assignee and an optional note; *Save* is enabled once something changed. The history reloads and shows who made each change.
- **No request names the reviewer.** nginx adds `X-Reviewer` with the signed-in user, and in development Vite's proxy adds `DEV_REVIEWER` (default `dev`) and answers `/api/me`.
- Each action answers with the updated invoice or exception, which replaces what the panel shows. A list reloads when a panel that changed something closes.

**Loading data in the dashboard** (Phase 3), so a whole cycle (load, reconcile, review) needs no curl:
- **Import a file** (Data page): a kind (orders, settlements or bank statement), a bank account for a statement (required: the button stays disabled without it), and a CSV chosen or dropped on the box. The answer shows the rows stored, already held and rejected, the first 10 rejected rows with their reasons and "+N more", or "imported before, nothing new stored" for the same bytes again. Recent imports lists the newest first (10 a page).
- **Run a reconciliation:** an optional as-of date, then `POST /reconciliations`. The job id goes into the address (`/data?job=12`), so a refresh keeps following it. `usePoll` asks `GET /jobs/{id}` every second and keeps the last answer on screen (no "loading" flash between polls) until the job succeeds or fails: waiting for a worker, running (attempt n of m), finished with links to the overview and the exceptions, or failed with its `last_error`. Then Recent runs reloads (decision 43).
- **Upload invoices** (Invoices page): files chosen or dropped are uploaded **one at a time**, each row showing waiting, reading, its new status, "already uploaded" (the extractor's `200` for the same file), or why it failed in words: not a PDF/JPEG/PNG (`415`), over 10 MB (`413`, from nginx or the service), the model busy (`503`) or failing (`502`), the extractor unreachable. Each uploaded invoice has an *Open* button that switches to its side panel; the list reloads when the panel closes. One at a time keeps a free-tier model under its rate limit, and the extractor reads each file inside its request, so parallel uploads would only queue there.
- **The overview with no run yet** says to load the files and links to the Data page.
- Payables are not loaded here: they reach recon-engine as JSON from the books (`POST /payables`) or from approved invoices through the outbox (§7.10).

**Same origin.** The browser calls `/api/recon/*` and `/api/extractor/*`. In the container, nginx (`web/nginx.conf`) strips the prefix and proxies to `api:8080` and `extractor:8090`; in development, Vite's proxy does the same (`web/vite.config.ts`). Neither service needs CORS (decision 37).
- nginx resolves the upstreams per request through Docker's DNS (`resolver 127.0.0.11`). With a fixed `proxy_pass http://extractor:8090`, nginx refuses to start when that service isn't running. With the resolver, only that panel fails, with a 502, shown as "invoice-extractor is not reachable" (measured: `/api/extractor/health` → 502 with the extractor stopped, while `/api/recon/summary` → 200).
- Each panel loads and fails on its own, so one service down never blanks the page.

**Money** is formatted from integer paise with integer arithmetic only (`web/src/money.ts`): Indian grouping (₹1,23,456.78), and rates rounded half up to 0.01% from the integer pair. JSON numbers are exact up to 2^53 − 1 paise (about ₹90 lakh crore); `formatPaise` throws above that rather than show a wrong figure. Bar widths are the only float, and only for display.

**Words and dates** (`web/src/labels.ts`, `web/src/format.ts`). The APIs keep their snake_case codes, which are keys in the database, the eval and these docs; only the dashboard translates them:
- each exception kind gets a name and a one-line description of what happened and what its ₹ means (`duplicate_payment` → "Bill paid twice"), shown as a tooltip, and an area (sales and settlements, or supplier payments). A test checks the table names exactly the 13 kinds in `ExceptionKind::ALL`;
- a review reason gets a name: a failed GST rule by the rule (`rule_failed` + `tax_heads` → "Wrong tax heads (CGST + SGST vs IGST)"), anything else by its code. Problems with the bill (a failed rule, a duplicate) and doubts about the reading (low confidence, value not found) get different tones;
- an unknown code is shown as it is, so a kind added to a service appears before the table learns its name;
- calendar dates ("2026-11-11") are shown as "11 Nov 2026", parsed as text rather than with `new Date`, which would read them as UTC midnight; instants are shown in IST ("12 Dec 2026, 10:54 IST") whatever the browser's time zone.

**Checks:** `npm run lint` (`tsc --noEmit`, strict, then **oxlint** with the React hooks, accessibility, TypeScript and vitest rules, warnings as errors; `.oxlintrc.json`, decision 40), `npm test`, `npm run build`. CI job `web` runs all three. `npm test` is vitest in jsdom:
- 13 tests on `money.ts`: grouping, zero, sign, the largest safe integer, refusing non-integers, rate rounding, nothing eligible;
- 24 tests on `labels.ts` and `format.ts`;
- 6 component tests of loading data (`Data.test.tsx`): an import sends the exact form (kind, account, file) and shows what was stored and the rejected rows; a bank statement needs an account; the same file again; a refused file's reason; a reconciliation job followed from queued to running to finished with fake timers, after which polling stops and the run list reloads; a failed job picked up again from `?job=`; three invoice uploads in order (new, already uploaded, `415`), then opening one;
- 15 component tests (`App.test.tsx`, Testing Library, each page rendered at its address in a `MemoryRouter`) against a fake of both APIs (`src/test/fakeApi.ts`, which replaces `fetch` and records a multipart form as its fields, with each file by name): the overview's figures, grouping and links; recon-engine down; no run yet; the active navigation link and the not-found page; the exception filters (checked against the exact request); an exception's side panel with its history, and closing it; the review queue's reasons without opening an invoice; the status tabs; an invoice's side panel (reasons, fields, lines, GST checks); the signed-in user; correcting fields (checked against the exact PATCH body: the changed field plus the flagged ones, and no reviewer) then approving; a refused approval listing what blocks it; rejecting only with a reason; changing an exception's status with a note, and its history showing who. The fake API records every request with its method and body. jsdom has no `showModal`, so `src/test/setup.ts` adds a stand-in.

**Loading data** (`useLoad.ts`). A hook takes a fetch function and a **key** naming what it loads (`summary`, `queue:0`, `invoice:21`). The effect depends only on that key and a reload counter, so the linter can check the dependency list; the fetch function goes through `useEffectEvent`, so it can close over anything without re-running the effect. "Loading" is derived during render from whether the last settled request matches the current key, so the hook never sets state synchronously inside its effect. A request that a newer one overtakes is aborted.

**Build:** `web/Dockerfile` builds with `node:22-alpine` and serves `dist/` from `nginx:1.29-alpine`; compose service `web` on port 3000.

## 8. API reference

| Service | Method | Path | Purpose | Request | Response |
|---|---|---|---|---|---|
| recon | GET | `/health` | Liveness plus database reachability | none | `200` or `503`, JSON (below) |
| extractor | GET | `/health` | Database reachability | none | `200` `{"status":"ok","database":"ok"}` or `503` |
| extractor | POST | `/invoices` | Upload an invoice; extracts it inline with the LLM, validates, decides review | multipart `file` (PDF/JPEG/PNG by content, ≤ `MAX_INVOICE_MB`) | `201` invoice; `200` same file again (no new call); `413`, `415`; `503` + `Retry-After` LLM unavailable; `502` LLM misconfigured |
| extractor | GET | `/invoices/{id}` | One invoice: fields, reasons, rule results, bill key, LLM usage and cost, and its `events` (`event`, `actor`, `detail`, `at`), oldest first | none | `200`, `404` |
| extractor | GET | `/invoices` | List / review queue. Each item: id, status, file name, supplier GSTIN and name, invoice number, date, total, `duplicate_of`, and `reasons` as `{code, field}` pairs, problems with the bill (a failed rule, a duplicate) first, plus `reason_count`. Details are on `GET /invoices/{id}` | `?status=`, `?after_id=`, `?limit=` (default 50, max 200) | `200` `{items, next_after_id}`, `422` bad status |
| extractor | PATCH | `/invoices/{id}` | Reviewer corrects or confirms fields; re-validated | JSON `{reviewer, fields: {name: value}, lines?}` | `200` invoice; `409` approved/rejected; `422` unknown field or no reviewer |
| extractor | POST | `/invoices/{id}/approve` | Approve; writes the outbox row in the same transaction | JSON `{reviewer}` | `200`; `409` with the open reasons if anything is in doubt; `422` no reviewer |
| extractor | POST | `/invoices/{id}/reject` | Reject; releases the bill key | JSON `{reviewer, reason}` | `200`; `409` if not open; `422` no reviewer |
| recon | POST | `/payables` | Receive an approved purchase invoice (from the extractor's outbox); idempotent on (supplier GSTIN, FY, invoice number) | JSON `{supplier_gstin, supplier_name, invoice_no, invoice_date, financial_year, total_paise, taxable_paise?, source_invoice_id}` | `201` payable; `200` same payable again; `409` `{error, differing_fields, existing}`; `422` invalid, with every problem |
| recon | GET | `/payables` | List payables in id order | `?supplier_gstin=`, `?after_id=`, `?limit=` (default 100, max 1,000) | `200` `{payables, next_after_id}` |
| recon | POST | `/imports` | Upload an orders / settlements / bank file (idempotent) | multipart: `kind`, `file`, `account_ref` (bank only) | `201` new import, `200` same file again; import summary |
| recon | GET | `/imports` | Recent imports, newest first, without row errors | `?before_id=`, `?limit=` (default 25, max 100) | `200` `{items, next_before_id}` |
| recon | GET | `/imports/{id}` | Import counts and rejected rows | `?limit=N` row errors (default 100, max 10,000) | `200` import summary, `404` |
| recon | POST | `/recon-runs` | Run a reconciliation over everything imported (synchronous in week 2) | optional JSON `{"as_of": "YYYY-MM-DD"}` | `201` run summary, `422` bad body |
| recon | GET | `/recon-runs` | Recent runs of every status, newest first | `?before_id=`, `?limit=` (default 25, max 100) | `200` `{items, next_before_id}` |
| recon | GET | `/recon-runs/{id}` | A run's status, counts and exceptions per kind | none | `200` run summary, `404` |
| recon | GET | `/recon-runs/{id}/exceptions` | A run's exceptions, in id order | `?kind=`, `?limit=` (default 1,000, max 10,000), `?after_id=` | `200` page, `404` run, `422` unknown kind |
| recon | POST | `/reconciliations` | Queue a reconciliation run as a background job | optional JSON `{"as_of"}` | `202` `{job_id, status}` |
| recon | GET | `/jobs/{id}` | A job's status, attempts, last error and result (`result.run_id`) | none | `200`, `404` |
| recon | GET | `/exceptions` | The latest (or a given) run's exceptions with workflow status | `?run_id=`, `?kind=`, `?status=` (one or several, comma-separated), `?limit=`, `?after_id=` | `200` `{run_id, exceptions, next_after_id}`; `404` no run yet |
| recon | PATCH | `/exceptions/{id}` | Change workflow status, assignee or note (§7.5); the event records who (`X-Reviewer` header, else `reviewer`) | JSON `{status?, assignee?, note?, reviewer?}` | `200` exception; `422` invalid |
| recon | GET | `/exceptions/{id}/events` | The exception key's status history | none | `200` `{exception_key, events}`, `404` |
| recon | GET | `/matches` | A run's order, batch or payable matches | `?type=` (required), `?run_id=`, `?date_from=`, `?date_to=`, `?limit=`, `?after=` | `200` `{run_id, type, matches, next_after}` |
| recon | GET | `/reports/daily` | Auto-match rate and ₹ at risk per IST day | `?run_id=`, `?date=` or `?date_from=` / `?date_to=` | `200` daily report |
| recon | GET | `/summary` | Whole-run totals for the dashboard: match counts, exceptions by kind and status, ₹ at risk | `?run_id=` (default: latest succeeded run) | `200` summary; `404` no run yet |

**Who acted.** PATCH, approve and reject record a reviewer on the invoice's event. An `X-Reviewer` header, which the dashboard's nginx sets to the signed-in user (overwriting anything the browser sent), replaces the body's `reviewer`; a direct API caller names itself in the body. A blank or over-100-character reviewer is `422`. `PATCH /exceptions/{id}` follows the same rule (decision 42).

**`GET /health`** runs `SELECT 1` on the connection pool.

```
200 OK                     {"status":"ok","db":"ok"}
503 Service Unavailable    {"status":"degraded","db":"unreachable"}
```

When the database is down, the 503 arrives after the pool's `acquire_timeout` (3 s). Measured: 2.93 s with the `db` container stopped.

**`POST /imports`**

```sh
curl -F kind=orders -F file=@data/bench-100k/orders.csv http://localhost:8080/imports
curl -F kind=bank -F account_ref=ACC-0001 -F file=@data/bench-100k/bank.csv http://localhost:8080/imports
```

Response (`201 Created`; uploading the same bytes again returns `200 OK` with `"duplicate_file": true` and `"rows_inserted": 0`):

Real response from the 100k benchmark (run 3, 2026-12-07); the `errors` list is cut to one entry here, while the real response had 100:

```json
{
  "id": 1, "kind": "orders", "file_name": "orders.csv", "account_ref": null,
  "duplicate_file": false,
  "rows_total": 100100, "rows_inserted": 100000, "rows_duplicate": 0, "rows_rejected": 100,
  "elapsed_ms": 4708, "created_at": "2026-12-07T10:04:19.199977Z",
  "errors": [
    { "line_no": 2117,
      "raw_line": "ORD-0002115,2026-11-01T14:57:10+05:30,CUST-000210,433.005,upi,pay_e46ef938000843,paid,0.00",
      "reason": "amount: amount \"433.005\" has more than 2 decimal places" }
  ],
  "errors_truncated": false
}
```

| Status | When |
|---|---|
| 201 | New import stored (some rows may be rejected or duplicate; see the counts) |
| 200 | Same file (same SHA-256 for this kind) imported before; the original import is returned |
| 400 | Missing `kind` or `file` field |
| 413 | Upload larger than `MAX_UPLOAD_MB` |
| 422 | Unknown kind; wrong header for the kind; empty file; `account_ref` missing for bank or given for another kind |

**`GET /imports/{id}`** returns the same summary, with `duplicate_file: false` and up to `limit` row errors in line order.

**`GET /imports`** and **`GET /recon-runs`** list the newest first, for the dashboard's Data page. They page with a keyset cursor going backwards: pass the previous page's `next_before_id` as `before_id` (`null` on the last page), so a page doesn't shift when a new import or run arrives at the top. An import item is the summary without `duplicate_file`, `errors` and `errors_truncated`. A run item has the run summary's fields except the subset counters, `bank_rows_unmatched` and `exceptions_by_kind`, which would cost a query per run; `GET /recon-runs/{id}` has them.

**`POST /recon-runs`** loads all imported rows in one consistent snapshot, runs the matcher (§7.2) and stores the matches and exceptions under a new run id (decision 13). The body is optional; `as_of` defaults to the latest bank value date. If the matcher or the write fails, the run is kept with `status: "failed"` and its `error`, and the request returns `500`.

```sh
curl -X POST http://localhost:8080/recon-runs
curl -X POST -H "Content-Type: application/json" -d '{"as_of":"2026-12-01"}' http://localhost:8080/recon-runs
```

Real response from the 100k benchmark (run 6, 2026-12-07):

```json
{
  "id": 6, "status": "succeeded", "as_of": "2026-12-07",
  "started_at": "2026-12-07T13:26:00.527917Z", "finished_at": "2026-12-07T13:26:06.867876Z",
  "elapsed_ms": 6566, "error": null,
  "orders_matched": 99515, "orders_unmatched": 485,
  "batches_matched": 36, "batches_unmatched": 0,
  "bank_rows_unmatched": 4, "exceptions_total": 1715,
  "exceptions_by_kind": {
    "batch_mismatch": { "count": 3, "delta_paise": 6180982 },
    "delayed_settlement": { "count": 485, "delta_paise": 0 },
    "duplicate_refund": { "count": 59, "delta_paise": 5089800 },
    "excess_fee": { "count": 194, "delta_paise": 286085 },
    "missing_settlement": { "count": 485, "delta_paise": 57886600 },
    "orphan_bank_credit": { "count": 4, "delta_paise": 887657200 },
    "partial_payment": { "count": 485, "delta_paise": 19743600 }
  }
}
```

`started_at` is when the run row was created (after loading); `finished_at` is when the results were committed (`clock_timestamp()`). `elapsed_ms` covers load, match and write, measured by the server.

Since Week 3 the summary also has `subset_cap_exceeded` and `subset_ambiguous`: Stage 4 rows left unmatched because of the 30-candidate cap or because more than one set of batches fits (§7.3). The run above predates them.

**`GET /recon-runs/{id}/exceptions`** pages with a keyset cursor: pass the previous page's `next_after_id` as `after_id` (`null` on the last page). Unlike `OFFSET`, a deep page costs the same as the first. Each exception has `id, kind, severity, delta_paise, exception_key, order_ref, payment_id, txn_id, settlement_id, bank_transaction_id, bank_ref, bank_date, detail` (§7.5).

```sh
curl "http://localhost:8080/recon-runs/1/exceptions?kind=excess_fee&limit=500"
```

**`POST /reconciliations`** queues a reconciliation job and returns `202 Accepted`. The body is the same as for `POST /recon-runs` (none, `{}`, or `{"as_of": "YYYY-MM-DD"}`) and is validated before anything is queued (`422` otherwise). Poll **`GET /jobs/{id}`** for the outcome; `result.run_id` is the run to read.

```sh
curl -X POST http://localhost:8080/reconciliations        # {"job_id":1,"status":"queued"}
curl http://localhost:8080/jobs/1
```

Real response, from compose with two workers on the 100k dataset (2026-12-08):

```json
{
  "id": 1, "kind": "reconcile", "payload": {}, "status": "succeeded",
  "attempts": 1, "max_attempts": 3,
  "run_after": "2026-12-08T06:15:51.107777Z", "lease_expires_at": null,
  "locked_by": "aa8f00b9548d-1", "last_error": null,
  "result": { "elapsed_ms": 8206, "peak_rss_kb": 99772, "run_id": 10 },
  "created_at": "2026-12-08T06:15:51.107777Z", "updated_at": "2026-12-08T06:15:59.367833Z"
}
```

**`GET /exceptions`** lists a run's exceptions with their workflow status: `run_id` (default: the latest succeeded run; `404` if there is none), `kind`, `status` (one status, or several separated by commas: `status=open,in_review` is everything still at risk, the same set `/summary` totals as `at_risk`; an unknown one anywhere in the list is `422`), `limit` (default 1,000, max 10,000), and the keyset cursor `after_id` / `next_after_id`. Each exception has the §7.5 fields plus `business_date`, `status` and `assignee`. `GET /recon-runs/{id}/exceptions` takes the same filters. **`PATCH /exceptions/{id}`** changes the status (§7.5) and returns the updated exception; **`GET /exceptions/{id}/events`** returns `{exception_key, events: [{id, from_status, to_status, assignee, note, actor, created_at}]}`.

```sh
curl "http://localhost:8080/exceptions?status=open&kind=excess_fee"
curl -X PATCH -H "Content-Type: application/json" \
     -d '{"status":"resolved","assignee":"asha","note":"gateway refunded the fee"}' \
     http://localhost:8080/exceptions/42
```

**`GET /matches?type=order|batch|payable`** lists a run's matches (`run_id` defaults to the latest succeeded run; optional `date_from`, `date_to`; `limit`; cursor `after` / `next_after`).
- `order` rows: `id` (the order's row id, also the cursor), `order_id`, `business_date`, `amount_paise`, `payment_id`, `method` (`payment_id` or `order_ref`), and the line's `txn_id`, `settlement_id`, `settled_on` and `gross_paise`. Dates filter on `business_date`.
- `batch` rows: `settlement_id` (the cursor), `method` (`utr`, `amount_window`, `amount_tolerance`, `day_total`, `subset_sum`), `batch_net_paise`, `bank_transaction_id`, `value_date`, `bank_ref` and `bank_amount_paise`. A sweep appears once per batch it paid, with the same bank row. Dates filter on the bank `value_date`.
- `payable` rows (§7.10):
  - `payable_id` (the cursor), `supplier_gstin`, `supplier_name`, `invoice_no`, `invoice_date` and `total_paise`;
  - `method` (`reference`, `amount`, `tds`, `combined`) and `tds_rate_bp`;
  - the debit's `bank_transaction_id`, `value_date` and `bank_ref`, and `paid_paise` (the whole debit).

  A combined payment appears once per payable it paid. Dates filter on the debit's `value_date`.

Run summaries (`GET /recon-runs/{id}`, and a job's result) also report `payables_matched` and `payables_unmatched`. Exceptions carry `payable_id` for the stage 5 kinds.

**`GET /reports/daily`** (`run_id`, and `date` or `date_from` / `date_to`) returns `{run_id, as_of, days: [...]}`, one entry per IST day, oldest first:
- `orders: {matched, eligible}` by business day. An order is eligible if it was matched, or if its T+3 grace period ended by the run's `as_of`; orders still inside it can't be judged yet;
- `batches: {matched, eligible}` by settlement day (every batch with a non-zero net);
- `auto_match_rate` = matched ÷ eligible over both (`null` if nothing is eligible). "Matched" means paired without a person; the pair may still carry an exception, such as a partial payment;
- `at_risk_paise` and `at_risk_by_kind` (count and ₹ per kind): exceptions whose status is `open` or `in_review`, by their `business_date`.

Orders and settlement lines are read from the current tables, so rows imported after the run count as unmatched until the next run.

**`GET /summary`** (`run_id`, default the latest succeeded run) gives whole-run totals, which the dashboard shows first:
- `run`: the run summary, as `GET /recon-runs/{id}` returns it;
- `match_rate`: `orders`, `batches` and `payables`, each `{matched, eligible}`.
  - Orders and batches use the daily report's definitions, summed over every day.
  - Payables are eligible if the run saw them (`payables_matched + payables_unmatched`).
  - The API sends integer pairs, never a rounded rate; the client divides.
- `exceptions`: `[{kind, status, count, delta_paise}]`, every exception of the run grouped by kind and **current** workflow status. Unlike the daily report, this includes exceptions with no business date.
- `at_risk`: `{count, delta_paise, by_kind}`, the `open` and `in_review` part of `exceptions`.

`run.exceptions_by_kind` describes what the run found and doesn't change; `at_risk` falls as people resolve or ignore exceptions. Tested in `tests/summary.rs`: the totals equal the run's and the daily report's, a resolved exception leaves `at_risk` (its count and ₹), payables count every payable the run saw, and no run gives 404.

`status` is `queued` (waiting, possibly for a retry's backoff: see `run_after` and `last_error`), `running` (a worker holds a lease until `lease_expires_at`), `succeeded` or `failed`. `GET /recon-runs/{id}` shows the run's `job_id`.

## 9. Configuration

<!-- Every environment variable. Never put real secrets here. Template: `.env.example`. -->

| Variable | Service | Default | Description |
|---|---|---|---|
| `DATABASE_URL` | recon-engine | none (required) | Postgres connection string. In compose: `postgres://ledgerloop:ledgerloop@db:5432/ledgerloop` (local dev credentials only). Also used by `cargo test` for `#[sqlx::test]`. |
| `BIND_ADDR` | recon-engine | `0.0.0.0:8080` | Address the HTTP server listens on. |
| `RUST_LOG` | recon-engine | `info` | `tracing` filter, e.g. `info,recon_engine=debug`. |
| `MAX_UPLOAD_MB` | recon-engine | `200` | Largest file `POST /imports` accepts (1M orders is about 90 MB). Applies only to that route; others keep axum's 2 MB default. The dashboard's nginx allows the same 200 MB on `/api/recon/` (`client_max_body_size` in `web/nginx.conf`); change both together. |
| `ROLE` | recon-engine | `all` | `api` (HTTP only), `worker` (job loop only) or `all` (both). Compose: one `api`, two `worker` (§7.6). |
| `JOB_LEASE_SECS` | recon-engine | `60` | How long a claimed job is held without a heartbeat. |
| `JOB_HEARTBEAT_SECS` | recon-engine | `20` | Lease renewal interval; at most half the lease (checked at startup). |
| `JOB_MAX_ATTEMPTS` | recon-engine | `3` | Attempts a job queued by the API gets. |
| `JOB_BACKOFF_BASE_SECS`, `JOB_BACKOFF_CAP_SECS` | recon-engine | `5`, `300` | Retry delay `base × 2^(attempt−1)`, capped; ±20% jitter. |
| `JOB_POLL_MS` | recon-engine | `1000` | How long an idle worker sleeps before polling the queue again. |

| `EXTRACTOR_DATABASE_URL` (else `DATABASE_URL`) | extractor | none (required) | Postgres for schema `extractor`. Tests use `TEST_DATABASE_URL` (else `DATABASE_URL`, else the compose default) and create a throwaway database per module. |
| `ANTHROPIC_API_KEY` | extractor | none | Read by the Anthropic SDK itself, never by our code or logs. An `ant auth login` profile works instead. Without either, uploads fail with `502`. |
| `LLM_PROVIDER` | extractor | `anthropic` | `anthropic`, `ollama` or `gemini` (decision 38). |
| `LLM_MODEL` | extractor | per provider | Empty means the provider's default: `claude-opus-5-5` (decision 28), `qwen2.5vl:7b` or `gemini-3.5-flash-lite` (decision 38). |
| `OLLAMA_URL` | extractor | `http://localhost:11434` | Ollama's address. In compose the extractor uses `OLLAMA_URL_CONTAINER`, default `http://host.docker.internal:11434` (Ollama runs on the host). |
| `GEMINI_API_KEY` | extractor | none | Read by the `google-genai` SDK only. Free tier, synthetic invoices only. |
| `GEMINI_TIER` | extractor | `free` | `free` prices Gemini calls at zero; `paid` records them as unpriced. |
| `LLM_EFFORT` | extractor | `medium` | `low` … `max`; always sent explicitly. |
| `LLM_MAX_TOKENS` | extractor | `16000` | Output cap; hitting it sends the invoice to review (`llm_truncated`). |
| `LLM_FALLBACKS` | extractor | `default` | `default`: server-side refusal fallback; `off`. |
| `LLM_MAX_RETRIES` | extractor | `2` | SDK retries for 429 / 5xx / connection errors. |
| `LLM_MAX_CONCURRENCY`, `LLM_REQUESTS_PER_MIN` | extractor | `4`, `50` | In-process rate limit, per replica (§7.7). |
| `USD_INR` | extractor | `88.00` | **An assumption**, not a live rate: converts the LLM cost to ₹. Update it when reporting. |
| `MAX_INVOICE_MB` | extractor | `10` | Largest upload. The dashboard's nginx allows the same 10 MB on `/api/extractor/`, with a 180 s read timeout because extraction runs inside the request. |
| `RECON_URL` | extractor | `http://localhost:8080` | Where the outbox sends `POST /payables`. |
| `OUTBOX_POLL_MS`, `OUTBOX_LEASE_SECS` | extractor | `1000`, `30` | Idle poll interval; how long a claimed row is held. |
| `OUTBOX_BACKOFF_BASE_SECS`, `OUTBOX_BACKOFF_CAP_SECS` | extractor | `2`, `300` | Retry delay `base × 2^(attempt−1)`, capped, equal jitter. |
| `PORT`, `HOST`, `LOG_LEVEL` | extractor | `8090`, `0.0.0.0`, `INFO` | |
| `MIGRATIONS_DIR` | extractor | the package's `migrations/` | Override for non-editable installs; the image sets `/app/migrations`. |
| `EXTRACTOR_FAKE_DIR` | extractor | unset | **Development only.** Answer from a `datagen-invoices` answer key in this directory instead of calling the LLM: a perfect read for every listed file; any other file is treated as a refusal. No key, no cost; logged as a warning at startup. In compose the repo's `data/` is mounted at `/data`. |
| `DASHBOARD_USER` | web | `reviewer` | The dashboard's one sign-in name (HTTP basic auth at nginx, decision 42), recorded as the reviewer of every action taken there. 1–64 of `A-Z a-z 0-9 . _ -`. |
| `DASHBOARD_PASSWORD` | web | none (required) | Its password, hashed at container start. Without it the web container exits. `scripts/demo.sh` makes one up when it isn't set. |

recon-engine loads a `.env` file if present (via `dotenvy`); variables already set in the environment take priority. The extractor doesn't load `.env` itself: compose passes the variables, or export them in the shell.

## 10. Setup and running

**Demo: one command** (needs Docker, uv and curl; no API key):

```sh
bash scripts/demo.sh             # first time
bash scripts/demo.sh --reset     # delete the demo's database and start again
bash scripts/demo.sh --no-load   # steps 1, 2 and the payables only: load the rest in the dashboard
```

On Windows, run it from Git Bash. In PowerShell, `bash` starts WSL, whose `docker` may not be connected to Docker Desktop (it failed with `Failed to initialize: protocol not available`); use `& "C:\Program Files\Git\bin\bash.exe" scripts/demo.sh` instead.

Then open **http://localhost:3000** and sign in. The username is `DASHBOARD_USER` (default `reviewer`); the password is `DASHBOARD_PASSWORD` from the environment or `.env`, and if neither has one the script makes one up for the run and prints it at the end. The script:
1. generates synthetic data into `data/demo/`:
   - `datagen --orders 5000 --days 30 --seed 42`;
   - `datagen-payments --count 120 --per-anomaly 4 --seed 5`;
   - `datagen-invoices --count 30 --per-problem 2 --seed 7`;
2. starts db, api, 2 workers, the extractor and the dashboard. The extractor runs in fake mode (`EXTRACTOR_FAKE_DIR`), answering from the generator's answer key, so there's no LLM call and no cost;
3. imports orders, settlements and both bank statements (`ACC-0001`, `ACC-PAY-01`) and posts the 120 payables;
4. uploads the 30 invoices and approves two clean ones, then waits until the extractor's outbox has delivered them to recon-engine;
5. queues a reconciliation and waits for the worker;
6. prints the totals from `GET /summary`.

**`--no-load`** (can be combined with `--reset`) stops after step 3's payables, which reach recon-engine as JSON from the books rather than as a file the dashboard takes, and prints the rest as steps to take in the dashboard: import the four statement files on the Data page (with their bank accounts), upload the 30 invoices on the Invoices page, approve one or two that are ready, and run the reconciliation (§7.11). Checked on 2026-12-12 by sending the dashboard's requests through nginx (curl, signed in): the four imports, the 30 uploads, two approvals and a reconciliation give the same figures as the scripted demo (orders 4,976 / 5,000, batches 35 / 35, payables 93 / 122, 109 open exceptions, ₹44,52,367.24).

It runs as its own compose project, `ledgerloop-demo`, with its own database volume. It never touches a development database, and `--reset` deletes only demo data. It uses the same ports, so it refuses to start while another compose project holds 3000, 5432, 8080 or 8090, and it refuses a demo database that already holds data.

**Measured** (2026-12-09, M1, Docker Desktop, images already built):

| Run | Total | Result |
|---|---|---|
| `bash scripts/demo.sh` | 37 s (25 s of it starting containers) | run 1: orders 4,976 / 5,000, batches 35 / 35, payables 93 / 122; 109 open exceptions, ₹44,52,367.24 at stake; 12 invoices sent to review (the 2 × 6 injected problems), 18 ready |
| `bash scripts/demo.sh --reset` | 24 s | identical figures |

A first run on a fresh machine also builds three images; that time wasn't measured. The dashboard on this data is in [docs/img/dashboard.png](img/dashboard.png).

**Dashboard development:** `cd web && npm ci && npm run dev` serves on :3000 with hot reload and proxies to the APIs on :8080 and :8090 (§7.11). There is no sign-in in development: the proxy acts as `DEV_REVIEWER` (default `dev`). On Windows, run `npm test` from an uppercase drive path (`C:\ledgerloop\web`): from `c:\...`, vitest 5 fails every suite with `TypeError: Cannot read properties of undefined (reading 'config')` or, with a setup file, `Error: Vitest failed to find the current suite` (J-017).


**Prerequisites**

| Tool | Version used | Install (Windows) |
|---|---|---|
| Docker Desktop (Compose v2) | 29.5 | docker.com |
| Rust (rustfmt, clippy) | ≥ 1.94 (sqlx 0.9 minimum); developed on 1.100.1 | `rustup update stable` |
| sqlx-cli | 0.9.1 | `cargo install sqlx-cli --no-default-features --features rustls,postgres` |
| uv | 0.13 | `winget install astral-sh.uv` |
| Python | 3.11 | managed by uv (`.python-version`) |
| Node.js (dashboard development only; the demo builds it in Docker) | 22.18 | `winget install OpenJS.NodeJS.LTS` |

**Run the stack**

```sh
cp .env.example .env              # only needed to run the API or tests outside Docker
docker compose up --build -d      # Postgres 16 + API + 2 workers; migrations run at startup
curl -i http://localhost:8080/health
docker compose logs -f worker     # see jobs being claimed
```

Outside Docker, `cargo run` starts one process with `ROLE=all` (API and a worker).

**Invoice extractor** (compose service `extractor`, port 8090; image built from `services/invoice-extractor/Dockerfile` with the repo root as context):

```sh
uv run datagen-invoices --out data/invoices          # synthetic invoices + answer key
docker compose up -d --build extractor                # real LLM: needs ANTHROPIC_API_KEY in .env
# or, with no key and no cost (Git Bash on Windows needs MSYS_NO_PATHCONV=1 for the path):
EXTRACTOR_FAKE_DIR=/data/invoices docker compose up -d extractor
curl -F file=@data/invoices/invoice_001.pdf http://localhost:8090/invoices
curl "http://localhost:8090/invoices?status=needs_review"
curl -X PATCH -H "Content-Type: application/json" \
     -d '{"reviewer":"asha","fields":{"grand_total":"1,23,721.00"}}' http://localhost:8090/invoices/3
curl -X POST -H "Content-Type: application/json" -d '{"reviewer":"asha"}' \
     http://localhost:8090/invoices/4/approve
curl http://localhost:8080/payables          # the outbox delivers it within seconds
```

Outside Docker: `uv run invoice-extractor`, with `EXTRACTOR_DATABASE_URL` and the other §9 variables exported. It applies its migrations at startup. The image is 318 MB: Python 3.11 slim plus the dependencies, running as uid 10001.

**Compose end-to-end check (2026-12-08, fake mode, no key):**
- `/health` returned 200;
- upload → `extracted`; the same file again → 200 with the same id and no new extraction;
- a JPEG scan → `extracted`;
- the injected `tax_rate_mismatch` → `needs_review` with exactly `rule_failed: line_tax`, and approving it → 409;
- approving a clean invoice → 200, then the outbox retried recon-engine's 404 with backoff and kept the row across an extractor restart.
- After recon-engine gained `POST /payables` (step 5), the image was rebuilt. The waiting row was delivered on its 10th attempt (`201`), and recon-engine held exactly one payable for invoice 4. Re-posting the same payload by hand → `200`, still one row.
- With recon-engine stopped, approving invoice 1 → 200. Its outbox row stayed `pending`, with `ConnectError: [Errno -5] No address associated with hostname`. After `docker compose start api` it was delivered on attempt 4 (`201`), once. `GET /payables` then listed two payables.
- Without a key and without fake mode, an upload → 502 *"no API credentials: set ANTHROPIC_API_KEY or run `ant auth login`"*, and nothing is stored. Before the fix this was a bare 500, because anthropic 2.18 raises a plain `TypeError` when it finds no credentials; the provider now maps exactly that error to `config`.

**Run the checks** (these are the same ones CI runs)

```sh
docker compose up -d db           # tests need Postgres
cd services/recon-engine
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test                        # needs DATABASE_URL (from .env)

cd ../..
uv sync
uv run ruff check . && uv run ruff format --check . && uv run pytest
```

**Generate a dataset** (written to `data/`, which is git-ignored):

```sh
uv run datagen --orders 100000 --days 30 --seed 42 --out data/bench-100k
```

**Import it** (the API must be running):

```sh
curl -F kind=orders      -F file=@data/bench-100k/orders.csv      http://localhost:8080/imports
curl -F kind=settlements -F file=@data/bench-100k/settlements.csv http://localhost:8080/imports
curl -F kind=bank -F account_ref=ACC-0001 -F file=@data/bench-100k/bank.csv http://localhost:8080/imports
curl "http://localhost:8080/imports/1?limit=500"   # counts + rejected rows
```

**Run a reconciliation:** `curl -X POST http://localhost:8080/reconciliations`, then `curl http://localhost:8080/jobs/<job_id>` until `status` is `succeeded`; its `result.run_id` is the run (§8).

**Check reconciliation accuracy** (the same script CI runs). It queues the reconciliation as a job and waits for it, so it needs the API and at least one worker (`ROLE=all` is both) running on an **empty** database, and it fails if the run sees other data:

```sh
API=http://localhost:8080 bash scripts/eval_smoke.sh                                  # 5,000 orders / 60 days, seed 11
API=http://localhost:8080 OUT=data/eval-utr50 DATAGEN_ARGS="--utr-missing-rate 0.5" bash scripts/eval_smoke.sh
```

To keep a benchmark database intact, point a second API at its own database, e.g. `createdb ledgerloop_eval` and run the API with `DATABASE_URL=…/ledgerloop_eval BIND_ADDR=127.0.0.1:8081`.

**Benchmark imports:** `API=http://localhost:8082 DB=ledgerloop_bench DIR=data/bench-100k RUNS=3 bash scripts/bench_import.sh`. It truncates `DB` before every run (it refuses `ledgerloop`), so point a separate API at a scratch database first, e.g. `docker run -d --network ledgerloop_default -e DATABASE_URL=postgres://ledgerloop:ledgerloop@db:5432/ledgerloop_bench -e ROLE=api -p 8082:8080 ledgerloop/recon-engine`.

**Local extraction model (Ollama).** Install Ollama, then `ollama pull qwen2.5vl:7b` (5.7 GB) and set `LLM_PROVIDER=ollama` (decision 38). On M1, Ollama 0.40.21's default CUDA 13 runner crashed loading the model (`llama-server process has terminated: exit status 0xc0000409 … CUDA error: shared object initialization failed`). Starting the server as `OLLAMA_LLM_LIBRARY=cuda_v12 ollama serve` works: about half the model runs on the 6 GB GPU and half on the CPU. Keep the machine awake during a long run: a sleep stalls the current call (§13).

**Add a migration:** `cd services/recon-engine && sqlx migrate add <name>`. The new file is picked up on the next build (`build.rs`) and applied at the next startup.

## 11. Testing strategy

- **Integration tests (Rust):** `services/recon-engine/tests/`. The router is called in-process with `tower::ServiceExt::oneshot`, so no port is bound. `#[sqlx::test]` creates a throwaway database per test on the server named by `DATABASE_URL` and applies `migrations/` to it.
- **Unit tests (Rust):** in-module `#[cfg(test)]` tests for money parsing and each CSV parser, with a good row and every defect type, plus a **proptest** round trip (`paise → formatted string → paise`, plain and Indian grouping).
- **Database tests (Rust):**
  - `tests/schema.rs` checks that the `CHECK` and `UNIQUE` constraints reject bad rows;
  - `tests/parse_fixtures.rs` checks that the committed fixtures parse with exactly the rejected lines listed in their `malformed.csv`;
  - `tests/imports.rs` runs the import end to end: counts, re-import, overlap dedup, paged errors, 413, and the recent-imports list (newest first, `before_id` paging).
- **Fixtures:** `services/recon-engine/tests/fixtures/small/`, generated with `uv run datagen --orders 600 --days 30 --seed 7 --malformed-rate 0.03` and committed. They're synthetic and small.
- **Python:** pytest across the uv workspace (`tools/`, `services/`), with importlib import mode. datagen tests cover:
  - money helpers;
  - clean-data invariants: one bank row per batch equal to its net, the fee rule, a consistent running balance;
  - byte-identical output for the same seed;
  - exact anomaly counts and a matching ground truth;
  - malformed lines that match `malformed.csv`.
- **Workflow and reports (Rust, real Postgres):** `tests/workflow.rs`:
  - a resolved status survives the next run;
  - every change is in the history;
  - invalid changes and filters are a 422 and write nothing;
  - `/matches` pages through every match, with date filters;
  - the daily report adds up to the run, and resolving an exception takes its ₹ out of that day's at-risk total.
- **Shared test helpers:** `tests/common/mod.rs` (fixture files, multipart uploads, JSON requests).
- **Jobs (Rust, real Postgres):** `tests/jobs.rs` covers concurrent claims, lease expiry and fencing, backoff and the last attempt, reaping, crash recovery of an abandoned run, and the endpoints (§7.6).
- **Matcher (Rust, no database):** unit tests per exception kind and per matching pass, four proptests (`tests/matcher_props.rs`, including meet-in-the-middle vs brute force) and fixture tests reproducing `ground_truth.csv` exactly on two fixture sets, plus `payouts.csv` groupings on `sweeps` (`tests/matcher_fixtures.rs`). See §7.2 and §7.3.
- **Runs API (Rust):** `tests/recon_runs.rs` imports the fixtures through the router, runs a reconciliation and checks the counts per kind, stable exception keys across runs, paging, `as_of`, the error statuses, and the recent-runs list.
- **Eval (Python):** `tools/eval/tests` checks the scoring rules (TP/FP/FN, wrong kind, duplicate exceptions, n/a cases).
- **End-to-end accuracy in CI:** the `eval` job builds the API, runs `scripts/eval_smoke.sh` against a fresh Postgres and puts the precision/recall table in the job summary. It fails on errors, not on scores (no threshold yet).
- **Counts (2026-12-07):** 61 Rust tests, 60 Python tests.
- **Invoice extractor (Python):** `services/invoice-extractor/tests`:
  - money parser with the Rust parser's cases;
  - GST rules: worked examples; hypothesis — valid invoices pass, each single mutation fails exactly its rule; the generator's answer key;
  - extraction pipeline with `FakeProvider` and a stub SDK client (§7.7);
  - the service against a real Postgres: a throwaway database per module, migrations from the app's startup, a mock recon-engine (`httpx.MockTransport`), covering upload idempotency, review, corrections, approval + outbox, duplicate bills, outbox retry and redelivery, refusals, outages, paging, racing migration runners. Skipped locally without Postgres; fails in CI.
  - No test calls the real API.
- **Counts (2026-12-08):** 96 Rust tests, 268 Python tests.
- **Week 5:**
  - payable matching: 13 unit tests in `recon/payable_match.rs`, `tests/payable_matching.rs` against the `datagen-payments` answer key, and `payables-eval` (§12.4);
  - `tests/summary.rs`: `/summary` agrees with the run and the daily report, and follows workflow changes;
  - the dashboard: 52 vitest tests: 13 on money formatting, 24 on labels and dates, 15 component tests of the pages and their actions against a fake API (§7.11);
  - `invoice-eval`: 8 offline tests of its scoring and budget guard (§12.5).
- **Counts (2026-12-09):** 130 Rust tests, 300 Python tests, 13 web tests.
- **Counts (2026-12-12):** 133 Rust tests, 330 Python tests, 58 web tests (13 money, 24 labels and dates, 21 component).
- **CI** (`.github/workflows/ci.yml`, on push to `main` and on PRs), four jobs (the first two below, plus *eval* (above) and *web*: `tsc`, oxlint, vitest, `vite build`):
  - *rust:* Postgres 16 service container; `cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings`, `cargo test --locked`.
  - *python:* Postgres 16 service container (for the extractor's service tests); `uv sync --locked`, `ruff check`, `ruff format --check` (ruff ≥ 0.17 also checks Markdown files), `pytest`.

## 12. Evaluation methodology

**Reconciliation accuracy** (`tools/eval`, run as `uv run recon-eval`). It scores a run's exceptions against the generator's `ground_truth.csv`, reading the exceptions through the API (decision 15).

```sh
uv run recon-eval --truth data/eval-small/ground_truth.csv --api http://localhost:8080 --run-id 1 [--json scores.json]
uv run recon-eval --truth data/eval-small/ground_truth.csv --exceptions exceptions.json
```

An exception and an injected anomaly are the **same finding** when they have the same type and the same *identity*, the reference that names the affected entity:

| Type | Identity |
|---|---|
| missing_settlement, partial_payment, excess_fee, delayed_settlement | `payment_id` |
| duplicate_refund | `txn_id` of the duplicate refund line |
| batch_mismatch | `settlement_id` |
| orphan_bank_credit | (bank date, amount, bank reference): an orphan has no id of its own |

Per anomaly type:
- **TP:** an exception that matches an injected anomaly (a second exception for the same anomaly is an FP, not a second TP);
- **FP:** an exception of that type with no matching anomaly;
- **FN:** an injected anomaly with no matching exception;
- **precision** = TP / (TP + FP); **recall** = TP / (TP + FN). Either is **n/a** when its denominator is 0, never 100%;
- **₹ exact:** the share of TPs whose `delta_paise` equals the ground truth exactly. This checks the money as well as the detection. For orphan credits the amount is part of the identity, so it is always exact.
- An exception on the right entity with the wrong kind counts as an FP for the kind raised *and* an FN for the kind injected.

Kinds the generator never injects (`missing_payout`, `unknown_settlement_line`) are listed separately as a count. On generated data, any such exception is a matcher mistake.

**Batch → bank grouping (Stage 4).** With `--api`, `recon-eval` also reads the run's batch matches (`GET /matches?type=batch`) and compares them with the generator's `payouts.csv` (the one next to `--truth`, or `--payouts`). A bank row is identified by (value date, signed amount, reference). For every answer-key row that pays at least one batch:
- **exact:** the run matched it to exactly the batches listed;
- **wrong:** the run matched it to a different set;
- **unmatched:** the run matched it to none.

Accuracy = exact ÷ rows, reported for all payouts and for sweeps alone. Matched groups that appear nowhere in the answer key (for example an orphan credit matched to leftover batches) are counted separately. It also prints the **auto-match rate**, summed over every day of `GET /reports/daily`.

### 12.1 Synthetic data generator (`tools/datagen`)

All data is **simulated**. The generator is seeded: the same arguments always produce byte-identical files, which the tests check.

```sh
uv run datagen --orders 100000 --days 30 --seed 42 --out data/bench-100k
#   [--refund-rate 0.03] [--utr-missing-rate 0.10] [--malformed-rate 0.001]
#   [--anomaly-rate TYPE=RATE ...] [--no-anomalies] [--start-date 2026-11-01]
#   [--cycles-per-day 1] [--sweep-rate 0]
```

The two Week 3 options are opt-in. With their defaults (1 cycle, no sweeps) the generator draws exactly the same random numbers as in Week 1, so earlier datasets and the committed fixtures reproduce byte for byte; a test compares fresh output with `services/recon-engine/tests/fixtures/small`. Sweeps use their own random stream (seeded `sweeps-<seed>`), so turning them on changes only the bank side: orders, settlement lines, batches and `ground_truth.csv` stay identical.

**Pipeline:**
```
make_orders → make_settlement_lines → inject_line_anomalies → assign_batches
→ inject_bank_anomalies → make_bank_rows → write (+ malformed copies)
```

**Model:**

| Aspect | Value |
|---|---|
| Orders | N spread uniformly over D days (IST), whole-rupee amounts, log-normal around ₹800, clipped to ₹49–₹50,000 |
| Payment methods | UPI 60%, card 25%, netbanking 10%, wallet 5%; exactly one payment per order |
| Contracted MDR | UPI 0, card 200 bps, netbanking 190 bps, wallet 180 bps; 18% GST on the fee ([§7.4](#74-fee-validation)) |
| Settlement lag | UPI T+1, others T+2, in calendar days (no bank holidays) |
| Refunds | `--refund-rate` of orders (default 3%): 40% full, 60% partial; 1 h – 5 days after the order. Refunds settle as negative lines the day after; the gateway keeps its fee. |
| Batches | `--cycles-per-day` per settlement day (default 1). The IST time of day of each transaction is split into equal slots, and slot *k* goes to `setl_YYYYMMDD_0k`; a slot with no lines produces no batch. Each batch has its own 16-character UTR. |
| Bank | One row per batch equal to its net, except for sweeps (next row): a credit (`NEFT CR-DEMOPG PAYMENTS PVT LTD`), or a refund-recovery debit when the batch is net negative (only at the end of the window, after orders stop but refunds keep settling). The UTR is blank on `--utr-missing-rate` of these rows (default 10%; not an anomaly). Noise debits (rent on the 5th, payroll on the last day, vendors on ~30% of days) are sized relative to the average daily credit. Opening balance ₹5,00,000. |
| Sweeps | `--sweep-rate` (default 0): round(rate × no-UTR candidate credits) of those credits become **sweeps**. A sweep starts from a no-UTR credit and adds 1–3 more positive batches settled 0–2 days later, with or without their own UTR, since the gateway pays them all in one credit. The sweep is one credit with **no UTR**, equal to the sum of the batch nets, dated on the latest batch's day. Mismatched batches are never swept, so each anomaly keeps a single cause. A start with no batch left in its window is skipped, so tiny datasets can fall short of the target. A sweep is not an anomaly: the matcher should explain it (Stage 4, §7.3). |

**Anomaly catalogue.** A rate is the share of the type's eligible population, and the count is exact (`round(rate × population)`). Each entity gets **at most one** anomaly, so every exception maps to exactly one cause.

| Type | Population | Default rate | Injection | `delta_paise` |
|---|---|---|---|---|
| `missing_settlement` | orders without refunds | 0.5% | payment line removed | order amount |
| `excess_fee` | orders without refunds, MDR > 0 | 0.5% | +50–150 bps over contract; net reduced | (fee+GST) charged − expected |
| `duplicate_refund` | refunded orders | 2% | second refund line with a new `txn_id`, settling 0–2 days after the first | refund amount |
| `delayed_settlement` | orders without refunds | 0.5% | settles T+4 to T+7 | 0 (lag in `detail`) |
| `partial_payment` | orders without refunds | 0.5% | settlement gross 10–50% below the order amount | shortfall |
| `batch_mismatch` | batches with positive net | 10% | bank credit ± up to 1% of the batch (≥ ₹1) | \|difference\| |
| `orphan_bank_credit` | number of batches | 10% | extra gateway-style credit on a real batch day; unused UTR, or blank at the UTR-missing rate | credit amount |

Batch-level rates are higher because there are few batches: one per day by default, so 30 days gives about 36 batches.

**`ground_truth.csv`** columns: `anomaly_id, anomaly_type, order_id, payment_id, txn_id, settlement_id, bank_ref, bank_date, delta_paise, detail`. `delta_paise` is always ≥ 0, and the direction is given in `detail`. Bank-level anomalies are identified by `bank_ref`, or by `bank_date` + amount when the UTR is blank.

**`payouts.csv`** is the answer key for batch → bank grouping: `bank_date, amount_paise, bank_ref, settlement_ids`, one row per gateway bank row in statement order. `settlement_ids` is `;`-separated: one id for a single payout, 2–4 for a sweep, empty for an orphan credit. `amount_paise` is signed (a refund-recovery debit is negative) and includes any injected mismatch.

Example (5,000 orders / 60 days, seed 11, `--cycles-per-day 3 --sweep-rate 0.2`):
```
bank_date,amount_paise,bank_ref,settlement_ids
2026-11-02,1366100,DPGN261102400096,setl_20261102_01
2026-11-02,1505000,,setl_20261102_02
2026-11-02,3078100,DPGN261102387419,
2026-11-08,7612989,,setl_20261106_01;setl_20261108_02
```
That dataset has 189 batches, 18 batch mismatches, 19 orphan credits and 3 sweeps.

**Malformed rows** (`--malformed-rate`, default 0.1% per file) are *extra* corrupted copies of real rows, placed right after the original. Corrupting the real rows instead would change the reconciliation itself. Defects: `bad_date` (e.g. 31 Feb), `bad_amount` (letter O for zero), `missing_column`, `too_many_decimals`. Each is listed in **`malformed.csv`** (`file, line_no, defect`; line 1 is the header).

**Tests** (`tools/datagen/tests`):
- clean-data invariants;
- for each anomaly type, every labelled case is really present and no unlabelled case exists;
- exact counts, and at most one anomaly per entity;
- malformed rows: exactly the lines listed are invalid;
- byte-identical output for the same seed, and with default options, byte-identical to the Week 1 fixtures;
- payout cycles: each line is in the batch of its time-of-day slot; every non-zero batch appears in exactly one `payouts.csv` row whose amount is the sum of its batches (± the injected mismatch);
- sweeps: 2–4 batches, no UTR, within 2 days, dated on the latest batch, never a mismatched batch; the count equals round(rate × candidates); orders, lines, batches and ground truth unchanged.

### 12.2 Synthetic GST invoice generator (`datagen-invoices`)

The invoice test set for the extractor is **simulated** (decision 27): fictional suppliers, random PAN bodies, synthetic amounts. It is seeded and byte-identical for the same arguments.

```sh
uv run datagen-invoices --out data/invoices
#   [--count 50] [--seed 7] [--per-problem 3] [--scan-rate 0.2] [--start-date 2026-10-01] [--days 90]
```

It is a separate command from `datagen` because none of the order/settlement flags apply to it. The code is in `tools/datagen/src/datagen/invoices/`.

**Model:**

| Aspect | Value |
|---|---|
| Parties | 12 fictional suppliers in 10 states (3 in Maharashtra, so intra-state supplies occur) and one fixed buyer in Maharashtra (27). Place of supply = the buyer's state. |
| GSTIN | `state code + PAN + entity number + Z + check character`. The PAN body is random (4th letter C for a company, F for a firm or LLP); the check character uses the GSTN mod-36 algorithm, tested against 5 published GSTINs. |
| Lines | 1–8 per invoice (15–26 for the two-page layout); items with real HSN/SAC codes at 5 / 12 / 18 / 28%; taxable = qty × unit price. |
| Tax and rounding | Per line, half up to the paisa: intra-state CGST = SGST = round(taxable × rate / 200), so each half is rounded separately; inter-state IGST = round(taxable × rate / 100). Printed totals are the sums of the lines. The grand total is rounded to the rupee, half up, and the difference is printed as *Round off*, between −₹0.49 and +₹0.50. |
| Invoice numbers | 4 styles (`INV/26-27/0042`, `SG-2627-00042`, `000042`, `T26270042`), all ≤ 16 characters. |
| Dates | Uniform over `--days` from `--start-date`. |
| Layouts | 5, chosen uniformly: `classic` (DD/MM/YYYY), `minimal` (DD-MM-YYYY, no digit grouping), `two_column` (named month, `07 Nov 2026`), `landscape` (A4 landscape), `long` (DD.MM.YYYY, line table split over two pages). Amounts use Indian grouping (`1,23,721.00`) except in `minimal`. Helvetica has no ₹ glyph, so the invoices say "Amounts in INR" instead of printing ₹. |
| Scans | `--scan-rate` of single-page invoices (default 20%) are delivered as JPEGs: page 1 rendered at 110–150 dpi, greyscale, rotated ±3°, speckle noise, a slight blur, JPEG quality 55–75. Each scan draws from its own random stream (seed, file number). |
| PDFs | reportlab in `invariant` mode (no timestamps or random IDs), so the bytes depend only on the invoice. |

**Injected problems** (the review-flag answer key). Exactly `--per-problem` invoices of each type, at most one problem per invoice, so every flag has one cause:

| Problem | What is printed | Rule it breaks (§7.8) |
|---|---|---|
| `bad_gstin_check` | the supplier's GSTIN with a wrong check character | GSTIN check character |
| `wrong_tax_split` | an inter-state supply charged CGST + SGST | CGST + SGST vs IGST |
| `line_sum_mismatch` | the taxable total (and grand total) off by ₹10–₹5,000, in whole rupees | lines sum to total |
| `tax_rate_mismatch` | one line's tax ₹5–₹500 above taxable × rate; totals follow the lines | tax = taxable × rate |
| `invoice_no_too_long` | a 22-character number (`INV/2026-27/LKO/123456`) | invoice number ≤ 16 characters |
| `duplicate_invoice` | the supplier, number and FY of an earlier, clean invoice | unique per supplier per FY |

Each injected problem leaves every other rule intact. For example, a line-sum mismatch also moves the grand total, so the grand-total check still passes and only one flag is expected. All problem invoices are chosen before any is injected, and invoice 1 is always clean, so a duplicate always copies an invoice that stays clean. This needs `count ≥ 6 × per_problem + 1`.

**`invoices_truth.jsonl`**, one JSON object per file:
- `file`, `media_type`, `layout`, `pages`, `problems`;
- `invoice_no`, `invoice_date` (ISO) and `invoice_date_text` (as printed), `financial_year`;
- `supplier` and `buyer` (name, GSTIN, address, state code), `place_of_supply`, `supply_type`;
- `lines` (description, HSN, qty, rate, then unit price, taxable, CGST, SGST and IGST);
- `totals` (taxable, CGST, SGST, IGST, round off, grand total).

Every amount is `{"text": "1,23,721.00", "paise": 12372100}`: the exact printed string and its integer value. The record holds what is *printed*, including the wrong value on a problem invoice, because that is what a correct extraction returns; the rules then have to flag it.

**Tests** (`tools/datagen/tests/test_invoices.py`):
- the check character matches the 5 known GSTINs; a wrong check character is always wrong;
- an independent checker finds exactly the injected problems on every invoice, for the default config and a tight one (every invoice but the first carries a problem) over 40 seeds;
- exact counts per problem;
- every invoice adds up: taxable + tax + round off = grand total, a whole number of rupees;
- all 5 layouts occur, two-page invoices are never scanned, and the printed text parses back to the recorded paise;
- byte-identical files for the same seed; different files for a different seed.

### 12.3 Synthetic payables and supplier payments (`datagen-payments`)

The test set for payable matching (§7.10). It writes approved payables and a bank statement that pays them, each payable with one planned outcome.

```sh
uv run datagen-payments --count 1000 --per-anomaly 20 --seed 7 --out data/payments
```

Invoices are drawn with the invoice generator's own code (§12.2: the same 12 suppliers, line items and tax rule), but no PDFs are rendered. The statement belongs to a second account, `ACC-PAY-01`, so every existing dataset stays byte-identical. It has debits only; the opening balance covers them all, plus ₹1 crore.

| Outcome | What the statement shows | The matcher should |
|---|---|---|
| `reference` | one debit; narration `NEFT DR-<NAME>-<invoice no>`; the exact total | match it, method `reference` |
| `amount` | one debit; narration `NEFT DR-<NAME>`; the exact total | match it, method `amount` |
| `tds` | one debit, name only, of total − TDS. TDS = taxable × rate (0.1%, 1%, 2% or 10%), rounded to the nearest rupee, half up; at least ₹2 | match it, method `tds` |
| `combined` | one debit, name only, paying 2–4 invoices of one supplier dated within 30 days of each other, 1–10 days after the latest | match all of them to it, method `combined` |
| `not_due` | nothing: the payment would fall after the statement ends | leave it unmatched, with no flag |
| `short` (anomaly) | a reference debit for ₹1 to 10% less than the total, not explained by any TDS rate | match it by reference, and raise `payment_mismatch` with the shortfall |
| `duplicate` (anomaly) | two reference debits for the full total, 1–7 days apart | match the first, and raise `duplicate_payment` for the second |
| `overdue` (anomaly) | nothing, and the invoice is at least 45 days old on the last statement day | raise `overdue_payable` for the total |

There are also two kinds of debit that pay no invoice:
- `unexplained_debit` anomalies: a debit naming a known supplier, for an amount that pays none of its invoices;
- noise debits: rent on the 5th, GST challans on the 20th, salary at month end and SMS charges. They name no supplier and must raise nothing. A charge on the last day fixes the run's default `as_of` to the end of the statement.

**The answer key is unambiguous by construction:**
- An invoice is redrawn if any of its payable amounts is within ₹1 of a payable amount of another invoice from the same supplier. The payable amounts are the total, and the total net of TDS at each rate.
- A combined payment whose sum could be read as one invoice of that supplier is paid one invoice at a time instead.
- Unexplained amounts are kept more than ₹1 away from every payable amount of their supplier.

The known gap: a combined payment's members are not checked against *other* subsets of the supplier's unpaid invoices. If another subset happens to sum to the same debit, the matcher reports the debit as ambiguous, and the eval counts it as a miss.

**Files:**
- `payables.jsonl`: one `POST /payables` body per line, `taxable_paise` included.
- `bank_payments.csv`: the bank format of §7.1.
- `payments_truth.csv`, with columns `record` (`payable` or `debit`), the bill key (`supplier_gstin`, `financial_year`, `invoice_no`), `outcome`, the expected `method`, `bank_refs` (`;`-separated: the paying debit; for a duplicate, the first one), `bank_date`, `exception`, `delta_paise` and `tds_rate_bp`. The anomalous debits have their own rows: the second debit of a duplicate, and each unexplained debit.

Default run (seed 7, 1,000 payables, 2026-10-01 to 2026-12-29): reference 282, amount 183, tds 153, combined 106, not_due 216, and 20 each of short, duplicate and overdue. There are also 20 unexplained debits and 11 noise debits.

**Tests** (`tools/datagen/tests/test_payments.py`, 3 seeds):
- exact counts per outcome;
- every debit falls inside the 120-day window and before `as_of`, and names its supplier;
- each outcome's amount rule holds: the TDS rounding, the combined sums, and short payments that no TDS rate explains;
- no supplier has two payable amounts within ₹1 of each other;
- noise debits name no supplier;
- the files agree with the dataset;
- the same seed gives identical bytes.

### 12.4 Payable matching scoring (`payables-eval`)

`tools/eval/src/recon_eval/payables.py` scores a run's stage 5 output (§7.10) against `payments_truth.csv` (§12.3), reading the run through the API:

```sh
uv run payables-eval --truth data/payments/payments_truth.csv \
    --api http://localhost:8080 --run-id 7 [--json out.json]
```

**Matching.** For every payable the key says should be paid:
- **correct:** the same debit(s) by the same method;
- **other method:** the right debit(s), found by another rule;
- **wrong debit:** paired with a different debit;
- **unmatched.**

Accuracy is correct ÷ expected. A combined payment counts once per payable, and its debit set must be the same. Two more numbers:
- "matched to the right debit": of all the payables the run matched, the share whose debit(s) are right, whatever the method;
- "matched although unpaid in the key": false matches.

A match row's bill key uses the FY computed from its `invoice_date`.

**Exceptions.** Precision and recall per stage 5 kind, using the same counting as §12. A payable-level exception (`overdue_payable`, `payment_mismatch`) is identified by its bill key, taken from the exception key. A debit-level one (`duplicate_payment`, `unexplained_debit`) is identified by its bank reference. "₹ exact" counts true positives whose `delta_paise` equals the key's. Kinds from other stages are listed, not scored.

**Tests** (`tools/eval/tests/test_payables.py`):
- each method outcome;
- a combined payment with one wrong debit;
- the FY boundary;
- exceptions identified by bill key and by bank reference;
- the JSON shape.

### 12.5 Invoice extraction scoring (`invoice-eval`)

`tools/eval/src/recon_eval/invoices.py` measures the extractor (§7.7) against the answer key of `datagen-invoices` (§12.2). It runs each file through the extractor's **own pipeline**, `Extractor.run`: the same provider, prompt, rules, evidence check and review decision as the service. It runs with the cache off (`NoCache`), so every file is a real call.

**Test set:** held out. `datagen-invoices --count 60 --per-problem 3 --seed 2027 --out data/invoice-eval` gives 60 invoices: 18 with injected problems (3 of each type), 55 PDFs and 5 scanned JPEGs. Seed 2027 was never used in development or in fake mode, so nothing was tuned on it.

**Three steps, so a paid call is never repeated:**

```sh
uv run invoice-eval dry-run --set data/invoice-eval --model claude-opus-5-5 --model ...
uv run invoice-eval run --set data/invoice-eval --model claude-opus-5-5 \
    --raw data/invoice-eval/raw-opus.jsonl --max-usd 2 [--limit 2] [--resume]
uv run invoice-eval score --set data/invoice-eval --raw raw-opus.jsonl --raw ... [--json out]
```

- **`dry-run`** counts each file's input tokens with `count_tokens`, which is free. It sends the request the provider would send, minus `max_tokens` and `fallbacks`, which `count_tokens` doesn't take. It prints the input cost and a worst case. Output tokens, including Opus's thinking, can't be counted in advance; the pilot run measures them.
- **`run`** appends one JSON line per file as soon as it is back: extraction, hops, tokens, latency, stop reason, status and reasons. A crash keeps everything paid for, and `--resume` skips the files already done.
  - **`--max-usd`** is required for a paid run. Before each call, the input tokens are counted and the call's worst case is reserved: all 16,000 output tokens, plus a fallback hop at the most expensive model in the price table. A call starts only if what has been spent, plus every reservation in flight, stays within the cap. Unpriced tokens are charged at the worst case.
  - Reservations are made inside a concurrency slot, so earlier calls have settled their real cost first.
  - A `config` error (key, model, request) stops the run. An `unavailable` file is recorded and retried by `--resume`.
- **`score`** reads only the raw files, so re-scoring never costs anything and gives the same report each time (tested).

**Re-assessing saved runs.** Everything after the model call (normalisation, parsing, rules, evidence, review) is deterministic. So `invoice-eval reassess --set S --raw old.jsonl --out new.jsonl` re-runs it on the saved extractions with the current code: no model call, and timing, tokens and cost stay as measured. A record keeps the model's output (`extraction`) and the pipeline's result (`fields`, `changes`). `score` reads `fields`, so it measures what the system stores. A record saved before normalisation existed has no `fields` and is scored on `extraction`.

**Free providers** (decision 38). `--provider ollama` or `--provider gemini` runs the same pipeline on a local model or Gemini's free tier. No budget or `--max-usd` is needed, and every call costs 0. The model defaults per provider (`qwen2.5vl:7b`, `gemini-3.5-flash-lite`), and Ollama runs one file at a time by default (`--concurrency 1`), because a single local GPU gains nothing from parallel calls. Gemini is for this synthetic set only (`--gemini-tier paid` is refused).

```sh
uv run invoice-eval run --set data/invoice-eval --provider ollama \
    --raw data/invoice-eval/raw-ollama-qwen2.5vl-7b.jsonl [--resume]
```

**What is scored**, per field, overall, and separately for PDFs and scans:

| Field | Compared as |
|---|---|
| supplier / buyer name, line description | text, after normalising case and whitespace |
| supplier / buyer GSTIN | exactly, after normalising (uppercase, no spaces) |
| invoice number | normalised like the duplicate key (case and spaces ignored) |
| invoice date | as a date |
| place of supply | the 2-digit state code |
| totals, unit price, taxable, round off | paise, parsed with the system's money parser |
| tax heads (CGST/SGST/IGST, totals and lines) | paise; a head the invoice doesn't print counts as 0 |
| rate | basis points |
| HSN, quantity | exact text; a decimal number |

Line items are paired by position. A line missing from the extraction, or an extra one, is wrong in every field. *Key fields* are the review-deciding header fields (`KEY_FIELDS`, §7.7) plus each line's taxable value, rate and tax heads.

**Review:**
- **Review rate:** the share of invoices sent to review.
- **Precision and recall of the review flags.** An invoice *should* be reviewed if it has an injected problem or any wrongly read field.
- **Slip-through,** the number that matters most: invoices marked ready to approve that carry a wrong field. It is also reported for wrong key fields only.
- **The duplicate-bill check** is applied in memory, in upload order, exactly as the service does it in the database.

**Calibration:** the accuracy of fields the model rated `high`, `medium` and `low`. A line's fields take the line's confidence.

**Cost and latency:**
- ₹ and USD per invoice: micro-USD summed, then converted once at `USD_INR` 88.00, an assumption (§9);
- p50 and p95 provider latency (nearest rank);
- input and output tokens per invoice;
- refusals, truncations, invalid outputs, and calls served by a fallback.

**Checked before any spend:**
- **A fake run on the held-out set:** `run --fake`, the extractor's perfect reader. It scores 5,172 / 5,172 fields, all rated high. It sends exactly the 18 problem invoices to review (15 caught by rules, 3 by the duplicate check), so precision and recall are both 100%, with no slip-through.
- **Tests** (`tools/eval/tests/test_invoices.py`, 8, offline):
  - a planted date misreading backed by printed evidence slips through as a key field;
  - a medium-confidence name misreading in a scan lands in the right columns and calibration bucket;
  - a missing line;
  - refusals and outages, and a `config` error aborting the run;
  - resume without re-sending, and deterministic re-scoring;
  - the budget guard stopping exactly when the next worst case would cross the cap;
  - the worst case with a fallback hop;
  - nearest-rank percentiles.

## 13. Results

<!-- MEASURED NUMBERS ONLY. Label simulated datasets as simulated. -->

| Metric | Value | Dataset | Command | Machine | Date |
|---|---|---|---|---|---|
| Import throughput, orders (end to end) | **21,490 rows/s**: median 4.66 s for 100,100 rows (3 runs: 4.79, 4.66, 4.65 s) | Simulated: datagen seed 42, 100k orders / 30 days, 0.1% malformed | `curl -F kind=orders -F file=@data/bench-100k/orders.csv http://localhost:8080/imports` (`%{time_total}`), empty tables each run | M1 | 2026-12-07 |
| Import throughput, settlements (end to end) | **19,050 rows/s**: median 5.39 s for 102,633 rows (3 runs: 5.44, 5.29, 5.39 s) | same | same, `kind=settlements` | M1 | 2026-12-07 |
| Import, bank statement | 48 rows in 0.011–0.030 s (too few rows for a meaningful rows/s) | same | same, `kind=bank -F account_ref=ACC-0001` | M1 | 2026-12-07 |
| Re-import of the same file | **0 new rows** for all 3 files; `200`, `duplicate_file: true`; 0.004–0.067 s | same | same request repeated | M1 | 2026-12-07 |
| Malformed rows reported | **203 / 203**: reported line numbers identical to `malformed.csv` (100 orders, 103 settlements) | same | `GET /imports/{id}?limit=10000` compared with `malformed.csv` | M1 | 2026-12-07 |
| Data generation, 100k orders | 1.9 s (5 files, 1,715 anomalies) | same | `uv run datagen --orders 100000 --days 30 --seed 42 --out data/bench-100k` | M1 | 2026-12-07 |
| Invoice generation, 50 invoices | 2.06 s wall, including `uv run` startup (43 PDFs, 7 JPEG scans, 18 injected problems, 996 KB) | Simulated: `datagen-invoices` defaults, seed 7 | `time uv run datagen-invoices --out data/invoices` | M1 | 2026-12-08 |

**Machine M1:**
- AMD Ryzen 7 7840HS (8 cores / 16 threads), 15.3 GB RAM, Samsung NVMe SSD, Windows 11 (10.0.26300).
- The API (release build) and PostgreSQL 16 run in Docker Desktop's WSL2 VM (16 CPUs, 7.4 GiB).

**Measurement note:** the server's `elapsed_ms` (measured inside the container) was 1–2% *larger* than curl's end-to-end time on the Windows host, for example 4,866 ms against 4.794 s. That's impossible if both clocks run at the same rate, so the VM's clock and the host's clock seem to disagree slightly; the exact cause hasn't been checked. The curl times are used as the primary numbers.

**Reconciliation (week 2)**, same machine and date:

| Metric | Value | Dataset | Command |
|---|---|---|---|
| Accuracy, small | **96 / 96** anomalies found, 0 false positives, ₹ exact 96 / 96; precision = recall = 100% for each of the 7 types | datagen 5,000 orders / 60 days, seed 11 (96 anomalies; 65 batches) | `bash scripts/eval_smoke.sh` |
| Accuracy, half the UTRs missing | **96 / 96**, 0 false positives, ₹ exact 96 / 96. Batch matches: 38 by UTR, 23 by exact amount in window, 4 by tolerance (all 4 batch mismatches) | same, `--utr-missing-rate 0.5` | `DATAGEN_ARGS="--utr-missing-rate 0.5" bash scripts/eval_smoke.sh` |
| Accuracy, 100k | **1,715 / 1,715**, 0 false positives, ₹ exact 1,715 / 1,715 (identical in all 6 runs) | bench-100k (seed 42; 3 batch_mismatch, 4 orphan credits) | `uv run recon-eval --truth data/bench-100k/ground_truth.csv --api http://localhost:8080 --run-id 6` |
| Run time, 100k (end to end) | **6.31 s** median (3 runs: 6.99, 6.31, 6.30 s) | bench-100k already imported | `curl -X POST http://localhost:8080/recon-runs` (`%{time_total}`), release API in compose |
| Run time split (server log) | load 219–239 ms, match 99–153 ms, **write 6,223–6,869 ms** | same 3 runs | `docker compose logs api` (`load_ms`, `match_ms`, `write_ms`) |
| Cost of foreign keys on `order_settlement_matches` | inserting the 99,515 match rows: **8.01–8.11 s with the 3 FKs, 0.26–0.27 s without** (logged table, same unique indexes; 2 runs each, rolled back). EXPLAIN ANALYZE: each FK trigger 1.94–2.00 s for 99,515 calls | rows of run 6 | `INSERT … SELECT` in `psql` with `\timing` (see J-006) |

**Reading these numbers honestly:**
- 100% is what a correct matcher *should* score on this generator. The generator and the matcher share the contract rules, each entity has at most one anomaly, and there is one batch per day, so real ambiguity is rare. The scores show the stages are wired correctly and the ₹ amounts are right; they are not evidence of accuracy on real bank data.
- The harder cases (several settlements per bank credit, more batch mismatches) were added in week 3; see "Accuracy, week 3" below.
- Only 3 batch mismatches and 4 orphan credits exist at 100k, so those two rows are thin evidence. The half-UTR run is the better test of the fallback passes.
- `elapsed_ms` again reads slightly above curl's time (J-004).

**Baseline insert method:** batched `UNNEST` inserts (decision 9), replaced by `COPY` in week 3 (below).

**Import, week 3: COPY vs UNNEST** (M1, 2026-12-08). Both were measured on the same day with `scripts/bench_import.sh`: release image, API alone against a dedicated `ledgerloop_bench` database, all import tables truncated before each of 3 runs, curl `time_total`. Dataset: bench-100k (seed 42), as in week 1.

| File | UNNEST (image of commit `ae47a1d`) | COPY (this change) | Server split with COPY (3 runs) |
|---|---|---|---|
| orders, 100,100 rows | median **5.84 s** (6.12, 5.69, 5.84) = 17,140 rows/s | median **5.72 s** (6.43, 5.72, 5.60) = 17,500 rows/s | parse 53–86 ms, write 5,805–6,632 ms |
| settlements, 102,633 rows | median **6.87 s** (6.87, 6.52, 7.01) = 14,940 rows/s | median **6.56 s** (6.56, 6.60, 6.42) = 15,650 rows/s | parse 95–140 ms, write 6,615–6,693 ms |
| bank, 48 rows | 0.023–0.081 s | 0.027–0.072 s | n/a |

- **COPY saved only 2–5%.** The write time is spent inside Postgres, per row, whatever the insert method. `EXPLAIN ANALYZE` on 100k orders (J-009) finds two causes:
  - the `import_id` foreign-key trigger: 2.5–3.2 s;
  - the `UNIQUE (order_id)` index comparing text with the `en_US.utf8` collation: 3,184 ms for the insert against 637 ms with the same index using `COLLATE "C"` (425 ms with no indexes at all).
  Both are pending decisions for the week 3 checkpoint.
- The same UNNEST code path measured 5.84 / 6.87 s today against 4.66 / 5.39 s on 2026-12-07. Day-to-day variance on this machine (Docker Desktop's WSL2 VM) is therefore around 25%, which is why before and after were measured on the same day.

**Import and reconciliation at 1M orders, week 3** (M1, 2026-12-08)
- **Stack:** release image, with the API alone (`ROLE=api`, port 8082) plus 2 worker containers (`ROLE=worker`), against a dedicated `ledgerloop_bench` database in the compose Postgres (default settings, `shared_buffers` 128 MB).
- **Dataset:** simulated, `uv run datagen --orders 1000000 --days 30 --seed 42 --cycles-per-day 3 --sweep-rate 0.2 --out data/bench-1m`. That gives 1,001,000 order rows, 1,026,901 settlement rows, 132 bank rows, 108 batches, 1 sweep and 17,109 anomalies.
- **Method:** imports by `curl -F` into empty tables, timed by the server's `elapsed_ms`; the reconciliation by `POST /reconciliations` and the job's `result.elapsed_ms`.
- **Before vs after:** "Before" is the code of commit `0b04bae` (COPY + `ON CONFLICT`, all FKs). "After" adds decisions 23–25.

| Step | Before | After | Change |
|---|---|---|---|
| Import orders, 1,001,000 rows | 67.8 s (parse 1.2 s, write 66.7 s) = 14,800 rows/s | **39.0 s** (parse 1.6 s, write 37.5 s) = **25,700 rows/s** | −42% |
| Import settlements, 1,026,901 rows | 77.9 s (parse 1.5 s, write 76.5 s) = 13,200 rows/s | **42.1 s** (parse 1.3 s, write 40.8 s) = **24,400 rows/s** | −46% |
| Import bank, 132 rows | 0.09 s | 0.01 s | n/a |
| Reconciliation job (1 run before; 3 runs after) | 96.2 s: load 3.5, match 3.3, **write 89.4 s** | **11.1 / 11.9 / 13.1 s** (median 11.9 s): load 3.0–4.5, match 2.9–3.2, write 5.2–5.9 s | −88% |
| Reconciliation throughput | 10,400 orders/s | **84,000 orders/s** (median) | |
| Peak memory of the worker (`VmHWM`) | 979,820 kB | 979,628–979,884 kB | none (decision 26) |
| Accuracy (`recon-eval --run-id 1`) | 17,109 / 17,109, 0 FP, ₹ exact; groupings 107 / 107; sweeps 1 / 1; auto-match 99.5% | identical | |

- An intermediate measurement isolates the match-table FKs. With only the order and settlement-line FKs dropped, the 1M run took 36.2 s (write 30.1 s). `EXPLAIN ANALYZE` then showed the remaining run-id FK at 27.0 s of the 30.7 s insert of the 995,151 order matches (3.2 s without it), so that FK was dropped too.
- **`COLLATE "C"` on its own** (decision 24, measured before decision 25) gave **no measurable end-to-end gain**: 100k orders 5.73–5.94 s against 5.72 s, and 1M orders 66.7 s against 67.8 s (settlements 76.3 s against 77.9 s), within this machine's day-to-day variance. The time was in `ON CONFLICT` and the `import_id` FK, not in comparing strings (J-011).
- Where the 1M orders import still goes (`EXPLAIN ANALYZE` of the insert, anti-join, empty table): 32.0–32.6 s, of which the `import_id` FK trigger takes 25.8–25.9 s. That FK was kept by choice (J-009).
- `docker stats` sampled a maximum of 661.6 MiB for the worker during the run with 36.2 s; it samples once a second, so `VmHWM` is the number to quote.

**Import at 100k after decisions 24–25** (`scripts/bench_import.sh`, 3 runs, same day): orders **3.20 / 3.29 / 3.72 s** (median 3.29 s = 30,400 rows/s; it was 5.72 s with `ON CONFLICT`), settlements **4.04 / 4.15 / 4.41 s** (median 4.15 s = 24,700 rows/s; it was 6.56 s).

**Worker kill test** (same stack and dataset, 2026-12-08). A reconciliation was queued; the worker holding it was killed with `docker kill` 5.7 s into the run.

| Event (UTC) | Time |
|---|---|
| worker 1 claims job 1 (attempt 1) | 08:31:39.594 |
| `docker kill` worker 1, mid-run | 08:31:45.285 |
| worker 2 claims job 1 (attempt 2) and marks run 1 `failed` ("abandoned: the job's lease expired …") | 08:32:39.628 |
| run 2 succeeds (12.6 s, 17,109 exceptions) | 08:32:52.218 |

- The takeover came **60.03 s after the claim**: the lease is 60 s, and the dead worker never sent its first heartbeat (due at 20 s). From the kill it took 54.3 s.
- Job 1 ended `succeeded` with `attempts` 2; from enqueue to success it took 72.9 s.
- A crash therefore costs at most one lease, plus a re-run from scratch.

**List endpoints at 1M orders** (M1, 2026-12-08)
- **Setup:** the same `ledgerloop_bench` data, run 2 (995,151 order matches, 17,109 exceptions), release API on port 8082.
- **Timing:** `curl` `time_total`, 3 calls each, page size 50. Query plans come from `EXPLAIN ANALYZE` of the endpoint's SQL in `psql`.

| Call | Time (3 calls) | Plan |
|---|---|---|
| `GET /exceptions?run_id=2` | 6–12 ms | index-only scan on `(run_id, id)`, 0.3 ms |
| `GET /exceptions?…&kind=batch_mismatch` (10 of 17,109) | 9–10 ms | seq scan of `exceptions`, 6 ms |
| `GET /exceptions?…&status=resolved` (none) | 16–19 ms | seq scan + hash join with `exception_states`, 12 ms |
| `GET /matches?type=order` | 6–10 ms | index scan on `(run_id, order_id)`, 0.4 ms |
| `GET /matches?type=order&date_from=date_to=2026-11-01` (first day) | 4–11 ms | |
| `GET /matches?type=order&date_from=date_to=2026-11-30` (last day) | **230–320 ms** | walks the matches in `order_id` order until it reaches the last day's orders: 685 ms in `EXPLAIN ANALYZE` |
| `GET /matches?type=batch` | 4–6 ms | |
| `GET /reports/daily` (all 30 days) | **405–527 ms** | aggregates all 1M settlement lines by batch on every call |
| `GET /reports/daily?date=2026-11-15` | 165–169 ms | same aggregation, one day kept |

- **No index added.** The seq scans on `exceptions` read only 17k rows and cost 6–12 ms.
- An index on `orders (business_date)` was tried in a rolled-back transaction: the last-day query still took 510 ms (a mid-month range 132 ms), because the keyset order (`ORDER BY m.order_id`) decides the plan. Not added.
- **Known slow spots:** a date filter on a late day of a long run, and the daily report's full aggregation. Both are under 0.6 s at 1M orders. If they ever matter, the fix is to store the batch totals per run when it is written, not to add an index (§16).

**Accuracy, week 3** (M1, 2026-12-08; matcher with pass order A → B → Stage 4 → C, decision 22). Each scenario was run by `scripts/eval_smoke.sh` against a debug build (`ROLE=all`) on a freshly created, empty database. All three use 5,000 orders over 60 days with seed 11; only the generator flags differ.

| Scenario (`DATAGEN_ARGS`) | Batches / sweeps | Anomalies found | batch_mismatch | Batch → bank grouping (vs `payouts.csv`) | Auto-match rate |
|---|---|---|---|---|---|
| defaults (1 cycle a day, no sweeps) | 65 / 0 | **96 / 96**, 0 FP, ₹ exact 96 / 96 | 6 / 6 | 65 / 65 rows exact | 99.5% |
| `--cycles-per-day 3 --sweep-rate 0.2` | 183 / 3 | **121 / 121**, 0 FP, ₹ exact 121 / 121 | 18 / 18 | 183 / 183 exact; sweeps 3 / 3 | 99.5% |
| `--cycles-per-day 3 --utr-missing-rate 0.3 --sweep-rate 0.5` (sweep-heavy) | 189 / 28 | **121 / 121**, 0 FP, ₹ exact 121 / 121 | 18 / 18 | 139 / 139 exact; sweeps 28 / 28 | 99.5% |

- **Before decision 22** (Stage 4 after pass C), the sweep-heavy scenario scored 119 / 121: batch_mismatch recall 16 / 18 (88.9%), 21 orphan credits raised for 19 injected (2 FP), groupings 137 / 139. Cause and fix: J-010. The other two scenarios scored the same before and after.
- The sweep-heavy run's batch matches by method (before the fix): utr 87, subset_sum 69, amount_window 16, day_total 9, amount_tolerance 6.
- The same caveat as week 2 applies: this generator shares its rules with the matcher. The sweep-heavy scenario is the first one that found a real matcher defect.

**Payable matching, week 5** (2026-12-08, machine M1). Unlike the rows above, the API ran as a **native Windows release build** (`ROLE=api`), against PostgreSQL 16 in Docker, on a freshly created database per dataset.
- **Data:** generated with `datagen-payments --count N --per-anomaly K --seed S`.
- **Load:** the statement was imported, the payables posted one by one, and one `POST /recon-runs` run with the default `as_of` (2026-12-29). The scratchpad loader did this.
- **Scoring:** `uv run payables-eval`.
- **Time:** the run's `elapsed_ms` (load, match and write).

| Dataset | Expected matches | Correct | Wrong debit | Matched although unpaid | Combined | Exceptions: TP / injected | FP | Run |
|---|---|---|---|---|---|---|---|---|
| 1,000 payables, 20 per anomaly, seed 7 | 764 | 760 (99.5%) | 0 | 0 | 102 / 106 | 80 / 80, ₹ exact 80 / 80 | 1 `unexplained_debit` | 159 ms |
| same, seed 11 | 756 | 756 (100%) | 0 | 0 | 119 / 119 | 80 / 80, ₹ exact 80 / 80 | 0 | 162 ms |
| same, seed 2026 | 781 | 781 (100%) | 0 | 0 | 122 / 122 | 80 / 80, ₹ exact 80 / 80 | 0 | 161 ms |
| **stress:** 5,000 payables, 100 per anomaly, seed 7 | 3,821 | 3,658 (95.7%) | 0 | 0 | 435 / 598 (72.7%) | 400 / 400, ₹ exact 400 / 400 | 17 `overdue_payable`, 54 `unexplained_debit` | 431 ms |

The reference, amount and TDS rules were 100% correct on every dataset: 1,659 / 874 / 690 in the stress run. No run paired a payable with a wrong debit, and none matched a payable the key says is unpaid.

**Seed 7's miss.** It is the answer-key gap predicted in §12.3. One debit of ₹22,34,285.00 to Kaveri Office Supplies pays 4 invoices, but another set among that supplier's 13 open payables adds up to the same amount. The matcher declined to guess. It left the 4 payables unmatched and raised the debit as `unexplained_debit`, with the note *"more than one set of the supplier's 13 open payables adds up to it"*. A person resolves it with one look.

**The stress run** puts about 5 invoices per supplier per day over 90 days, five times the default density. Combined payments are where it breaks:
- 69 combined debits had more than 30 open payables of their supplier in the window, so the subset search was skipped (the cap);
- 9 more were ambiguous.

Their 163 payables stayed unmatched. That cascades into 17 false `overdue_payable` (members old enough to be due) and 54 false `unexplained_debit` (the combined debits themselves). It **fails safe**: a reviewer gets more exceptions, and no payment is booked against the wrong invoice. Narrowing the candidates would fix it, for example to the open invoices dated shortly before the debit, or by using remittance advice (§16).

**Invoice extraction, week 4** (2026-12-09, machine M1). The paid Claude run was replaced by a **local model** (decision 38), so these numbers describe that model, not Claude. Claude's accuracy is unmeasured.
- **Model:** `qwen2.5vl:7b` (Q4_K_M) through Ollama 0.40.21, CUDA 12 runner, 15 of 29 layers on the RTX 4050 Laptop (6 GB) and the rest on the CPU. Temperature 0, seed 0, `num_ctx` 16,384. PDFs sent as text layer plus page images at 110 dpi.
- **Dataset:** the held-out set of §12.5. Seed 2027, 60 invoices (55 PDFs, 5 scans), 18 injected problems. Simulated.
- **Commands:** `uv run invoice-eval run --set data/invoice-eval --provider ollama --raw data/invoice-eval/raw-ollama-qwen2.5vl-7b.jsonl` (one file at a time), then `uv run invoice-eval score --set data/invoice-eval --raw data/invoice-eval/raw-ollama-qwen2.5vl-7b.jsonl`.
- **One file re-run:** the laptop slept from 16:58 to 18:30 IST while `invoice_039.pdf` was in progress, and its latency read 5,644 s. Its line was deleted and the file re-run with `--resume`. It took 144 s and gave an identical extraction. The run's wall time (254 min) includes the sleep, so it isn't quoted as throughput.

| Metric | Value |
|---|---|
| Field accuracy, all fields | **88.5%** (4,575 / 5,172): PDFs 88.4% (4,294 / 4,855), scans 88.6% (281 / 317) |
| Key fields | 80.7% (2,503 / 3,100) |
| Fields at 100% | supplier and buyer names, buyer GSTIN, invoice number, place of supply, taxable total, round off, grand total; every line field except the tax heads (488 lines, none missing) |
| `invoice_date` | **26.7%** (16 / 60) |
| CGST / SGST totals | 55.0% (33 / 60) / 60.0% (36 / 60); line CGST and SGST 49.2% (240 / 488) each |
| IGST total; supplier GSTIN | 96.7% (58 / 60); 98.3% (59 / 60, the miss is a scan) |
| Review rate | 95.0% (57 / 60). Flags: precision 94.7%, recall 100% (54 / 54 that needed review) |
| **Slip-through** | **0** (and 0 with a wrong key field) |
| Calibration | high: 5,148 fields, 88.4%; medium: 13, 100%; low: 11, 81.8% |
| Review reasons | `unreadable_value` 44, `low_confidence` 24, `rule_failed` 23, `evidence_not_found` 20 |
| Latency per invoice | p50 **113.1 s**, p95 **400.4 s** |
| Tokens per invoice | 3,024 in, 1,628 out (averages) |
| Cost | **₹0.00** ($0). Electricity and hardware are not counted |
| Failures | 0 refused, 0 truncated, 0 invalid output, 0 unavailable |

**What the misses are.** A script compared the raw extractions with the answer key:
- **Dates:** all 44 wrong dates are the **right date, copied in its printed format** (`02/11/2026`, `07.11.2026`, `02 Nov 2026`), although the prompt asks for YYYY-MM-DD. None is a different date. The pipeline doesn't guess what such a string means, so each was `unreadable_value` and went to review.
- **CGST and SGST:** every miss is on an **inter-state** invoice (44 of the 60), which prints only IGST. The model filled the CGST and SGST columns anyway, on 245 lines with the IGST amount itself. All 141 intra-state lines are right.

**What it means.** The review design held: no invoice with a wrong field was marked ready to approve. But 54 of the 60 invoices had a wrong field or an injected problem, so 95% went to a person, and this model automates almost nothing as it stands. Both error patterns are systematic, and a deterministic step could fix them: parse the common Indian date formats as day-first, and treat a tax head the invoice doesn't print as 0. That step was then built (decision 39) and checked on a fresh seed before the held-out set was re-scored once: see the next block. Latency is about 2 minutes per invoice with half the model on the CPU: fine for a nightly batch, too slow for an interactive upload.

**With the normalisation step, week 4 follow-up** (2026-12-09, machine M1, the same model and settings as above). The step (§7.7, decision 39) was written from the two error patterns above, so it was checked on data it had never seen before the held-out set was touched again.
- **Dev set:** `datagen-invoices --count 30 --per-problem 2 --seed 2028 --out data/invoice-dev`. 30 invoices (20 PDFs, 10 scans), 24 inter-state, 12 injected problems. Simulated.
  - A new Ollama run with the step in place: `uv run invoice-eval run --set data/invoice-dev --provider ollama --raw data/invoice-dev/raw-ollama-qwen2.5vl-7b.jsonl` (69 min wall, 0 errors).
  - **Without the step:** the same records scored on the model's output.
- **Held-out set:** re-scored **once**, from the extractions saved in the run above (no new model call): `uv run invoice-eval reassess --set data/invoice-eval --raw data/invoice-eval/raw-ollama-qwen2.5vl-7b.jsonl --out data/invoice-eval/raw-ollama-qwen2.5vl-7b-normalised.jsonl`, then `score`. The step changed 49 of the 60 invoices. Latency, tokens and cost are the original run's.

| Metric | Dev (seed 2028): without → with | Held-out (seed 2027): without → with |
|---|---|---|
| Field accuracy | 87.4% → **96.6%** (2,133 / 2,208) | 88.5% → **99.3%** (5,135 / 5,172) |
| PDFs | 87.8% → **100.0%** (1,619 / 1,619) | 88.4% → **99.9%** (4,851 / 4,855) |
| Scans (never changed) | 86.2% → 87.3% (514 / 589) | 88.6% → 89.6% (284 / 317) |
| Key fields | 79.2% → **94.4%** (1,265 / 1,340) | 80.7% → **98.8%** (3,063 / 3,100) |
| `invoice_date` | 40.0% → 100% | 26.7% → 100% |
| CGST total | 50.0% → 80.0% (PDFs 100%) | 55.0% → 95.0% (PDFs 100%) |
| Sent to review | 63.3% (19 / 30), recall 100% | 95.0% → **56.7%** (34 / 60), recall 100% |
| Review precision | 89.5% | 94.7% → 61.8% |
| **Slip-through** | **0** | **0 → 0** |

The dev column's *without* figure is field accuracy only; its review rate was measured with the step in place. On the held-out set, the scans' small gain comes from the date fix, which applies to scans too; tax heads on scans are never changed.

**What still sends a correct invoice to review.** 13 of the held-out set's 34 reviews had no injected problem and no wrong field:
- **10: `low_confidence` on a tax head the invoice doesn't print.** The model correctly returned it as null but rated it `medium` or `low` (16 flags in all). The step didn't cause this: none of those heads was one it cleared.
- **3: `evidence_not_found`.** The model gave a bare label (`IGST`, `Taxable value`) as the evidence, not the printed amount.

A further rule could ignore confidence on a null head whose label isn't printed. It was found by reading the held-out results, so it would have to be checked on another new seed first (§16).

**Scans** are the weak spot. On the dev set, where a third of the invoices are scans (the held-out set: 5 of 60), scan CGST totals were 40% correct (4 / 10). Every one of those errors went to review, through `tax_heads`, so slip-through stayed 0.

## 14. Design decisions

| # | Decision | Alternatives considered | Why | Date |
|---|---|---|---|---|
| 1 | Money stored as integer paise | f64, decimal type | Exact arithmetic; matches how gateways round | |
| 2 | Migrations embedded (`sqlx::migrate!`) and applied at API startup | Separate `sqlx migrate run` step (manual or a one-shot compose service) | `docker compose up` alone gives a ready schema, with no extra demo or CI step. sqlx holds a Postgres advisory lock while migrating, so concurrent starts are safe. sqlx-cli is still used to create migration files. | 2026-12-07 |
| 3 | `/health` checks the database (`SELECT 1`), returning 503 if it fails | Liveness only (always 200) | Proves the API↔Postgres wiring works; a process that is up but can't reach its database is not healthy. Response time is bounded by the 3 s pool acquire timeout. | 2026-12-07 |
| 4 | uv workspace for all Python code | venv + pip with requirements files | One lockfile, fast installs, one tool for env, lock and run. Costs one extra install. | 2026-12-07 |
| 5 | sqlx 0.9 on the latest stable Rust, toolchain not pinned | Pin rustc 1.91 with `rust-toolchain.toml` and stay on sqlx 0.8 | Start on the current sqlx major instead of migrating later. sqlx-cli 0.9.1 refused to install on rustc 1.91 (needs ≥ 1.94), so the toolchain was updated. Trade-off: CI's `stable` can be newer than the local toolchain, so new clippy lints may appear in CI first; fix is `rustup update`. See J-001. | 2026-12-07 |
| 6 | Realistic Indian input formats, one per source, with fictional names (gateway "DemoPG") | Simplified clean formats (ISO dates, paise, UTR always present) | Ingestion has to handle real messiness: Indian digit grouping, DD/MM/YYYY, blank UTRs, IST offsets. Better interview material. Sub-choices: bank debit/credit in separate columns; settlement report as one file with one row per transaction; refunds inline in orders. | 2026-12-07 |
| 7 | Bank row natural key = SHA-256 of (account, value date, narration, ref, debit, credit, **closing balance**) | Fingerprint + occurrence count within the file; no row-level dedup | Bank rows have no id and UTR is often blank. The running balance changes after every row, so two genuinely identical payments still get different keys, while the same row in an overlapping statement gets the same key. Relies on the bank exporting a balance column. | 2026-12-07 |
| 8 | Typed table per source + `imports` / `import_errors`, unique natural keys | Raw JSONB staging, then typed tables | Constraints enforce correctness at the database; matcher SQL stays simple and indexable. Cost: a parser bug fix needs the file re-uploaded. | 2026-12-07 |
| 9 | Week 1 bulk insert = batched `INSERT … SELECT FROM UNNEST(…) ON CONFLICT DO NOTHING` | Row-by-row INSERT; COPY via staging table | A reasonable baseline that also handles natural-key dedup in one statement. Week 3's COPY then gives an honest before/after number. *Superseded by decision 21.* | 2026-12-07 |
| 10 | Generator: a net-negative batch becomes a bank **debit** ("refund recovery") | No bank row for non-positive batches | At the end of the window only refunds settle, so batches go negative; with no bank row, the matcher would raise false "unmatched batch" exceptions. Now every batch has exactly one bank row equal to its net. Found by a failing invariant test; see J-002. | 2026-12-07 |
| 11 | Anomaly counts are exact (`round(rate × population)`), with at most one anomaly per entity | Independent coin flip per entity | Exact counts make tests deterministic, and one cause per entity makes precision/recall unambiguous. | 2026-12-07 |
| 12 | Matcher = pure Rust function over in-memory structs; read once, write results in UNNEST batches | Set-based SQL (`INSERT … SELECT` joins per stage); hybrid (SQL for exact keys, Rust for the rest) | Unit- and property-testable without a database, deterministic, and the one-to-one assignment in the fallback passes is natural in code but awkward in SQL. Week 3's subset-sum needs Rust anyway. Cost: memory proportional to one run's data. | 2026-12-07 |
| 13 | Snapshot per run: each run recomputes everything under its `run_id`; stable `exception_key` | Incremental state (persistent matches, only new rows processed) | Reproducible and comparable runs; a matcher fix re-evaluates everything. The stable key lets week 3 carry statuses forward. Cost: recomputation on every run. | 2026-12-07 |
| 14 | Bank rows without a UTR: exact amount in a 2-day window, then a tolerance pass accepted only when the pairing is unique from both sides | Exact amount only; nearest amount, greedy | Catches batch mismatches that arrive without a UTR without ever guessing: an ambiguous case stays unmatched and is reported. Tolerance = max(1% of the batch, ₹1); window = settled_on to +2 days. | 2026-12-07 |
| 15 | Eval reads exceptions through the API (`GET /recon-runs/{id}/exceptions`); runs are synchronous in week 2 | Eval queries Postgres directly; a CLI that writes a CSV | The eval depends only on the public contract, not the schema, and exercises the same API weeks 3–5 build on. | 2026-12-07 |
| 16 | Defaults: fee tolerance 1 paisa; `missing_settlement` only once `business_date + 3 ≤ as_of` (default `as_of` = latest bank date); severity high ≥ ₹10,000, medium ≥ ₹500 or unexplained money | Zero tolerance; no `as_of` cut-off | A cut-off prevents false "missing" reports for orders still inside their settlement window; a 1-paisa tolerance absorbs rounding differences but can't hide the smallest real overcharge (24 paise). | 2026-12-07 |
| 17 | Keep the foreign keys on the per-run match tables for now, though they make the result write ~30× slower (8.0 s vs 0.26 s for 99,515 rows) | Drop the FKs (integrity by construction); stop storing per-order matches | Correctness enforced by the database is kept until week 3's profiling and 1M-order benchmark show whether the cost matters at that scale; both alternatives are measured or costed in J-006. *Superseded by decision 23.* | 2026-12-07 |
| 18 | Many-to-one (Stage 4): day totals first, then an exact meet-in-the-middle subset-sum over the leftover batches in the window, capped at 30 candidates, accepted only with exactly one solution | Day totals only; greedy accumulation by date; integer programming / a global assignment over all rows | Day totals catch the common case cheaply; the subset search catches sweeps that span days or skip a cycle. Requiring a unique exact solution keeps the "never guess" rule of decision 14. MITM makes 30 candidates cost 2 × 2^15 sums instead of 2^30. A global assignment is NP-hard and buys nothing measurable over a fixed processing order. The generator gained payout cycles and sweeps, with `payouts.csv` as the answer key, to test it. | 2026-12-08 |
| 19 | Background jobs: one binary with a `ROLE` flag (`api`, `worker`, `all`); a Postgres `jobs` table claimed with `FOR UPDATE SKIP LOCKED`; 60 s leases with 20 s heartbeats; `attempts` as the fencing token; 3 attempts with 5 s × 2^n backoff (cap 5 min, ±20% jitter) | A separate worker binary; in-process background tasks in the API only; an external queue (Redis, RabbitMQ) | One image to build, test and deploy, scaled per role in compose. Postgres is already there and gives transactional enqueueing with no new infrastructure; SKIP LOCKED makes it a correct multi-consumer queue at this volume. Leases plus fencing survive worker crashes and stalls without a coordinator. | 2026-12-08 |
| 20 | Exception status in an `exception_states` table keyed by the stable `exception_key`, plus an append-only `exception_events` history | A status column on `exceptions`, copied forward into each new run; a status column updated in place across runs | Runs stay immutable snapshots, and a status survives any number of runs with no copy step that could miss or duplicate. The key already identifies "the same problem" (week 2). One row per key keeps PATCH a single-row update under a row lock. | 2026-12-08 |
| 21 | Import rows with `COPY` (text format) into a temp staging table, then `INSERT … SELECT … ORDER BY ord ON CONFLICT DO NOTHING`, in the import's one transaction | Keep UNNEST batches; `COPY` straight into the target table | COPY is Postgres's bulk-load path. Staging keeps the natural-key dedup and the exact `rows_inserted` count, which a direct COPY can't do (it fails on the first duplicate). **Measured:** only 2–5% faster at 100k, because the cost is per-row work inside the table (J-009), not the transfer. | 2026-12-08 |
| 22 | Pass order A → B → Stage 4 → C: the many-to-one search (exact sums) runs before the tolerance pass | Stage 4 after pass C (the week 3 step 2 order); a closest-amount tie-break in pass C | Exact evidence first. A sweep member within 1% of a short-paid single credit made pass C see two candidates, so a real `batch_mismatch` was reported as a missing payout plus an orphan (2 FN, 2 FP in the sweep-heavy eval, J-010). A tie-break would guess, against decision 14. Risk accepted: Stage 4 now also sees the mismatched single credits and their batches; it only accepts a unique exact sum, so a wrong match needs a coincidence to the paisa. | 2026-12-08 |
| 23 | No foreign keys on `order_settlement_matches` (about one row per order per run); keep them on `batch_bank_matches` and `exceptions` | Keep all FKs (decision 17); stop storing per-order matches | **Measured at 1M orders:** the run took 96.2 s, of which the write was 89.4 s. Dropping the order and line FKs gave 36.2 s; dropping the run-id FK too gave 11.9 s (median of 3). The references hold by construction (one transaction, ids just read, nothing deleted). Keeping per-order matches keeps the audit trail that `GET /matches?type=order` serves. Cost: no cascade, so resets must name the table (J-012). | 2026-12-08 |
| 24 | `COLLATE "C"` on the machine-identifier columns (`order_id`, `txn_id`, `account_ref`, `exception_key`) | Keep the database collation (`en_US.utf8`); `COLLATE "C"` for the whole database | Byte comparison is the correct meaning for ids and matches Rust's sort order. It was measured ~5× faster for the unique index in isolation (J-009). **But end to end it made no measurable difference** (100k 5.73–5.94 s vs 5.72 s; 1M 66.7 s vs 67.8 s), because `ON CONFLICT` and the `import_id` FK dominated (J-011). Kept for correctness, not speed. | 2026-12-08 |
| 25 | Import dedup with `DISTINCT ON` + `NOT EXISTS` instead of `ON CONFLICT DO NOTHING`, under a per-kind `pg_advisory_xact_lock` | Keep `ON CONFLICT` (no lock needed); drop the `import_id` FK too | **Measured:** the 1M orders insert went from 56–59 s to 32 s, and the 1M imports from 66.7 / 76.3 s (with decision 24 alone) to 39.0 / 42.1 s; at 100k, 5.72 / 6.56 s became 3.29 / 4.15 s. The price is that imports of one kind run one at a time, which is fine for a few uploads a day per merchant. The lock makes the anti-join race-free (tested); the unique indexes remain as the final guard. The `import_id` FK (~26 s per 1M rows) stays by the developer's choice. | 2026-12-08 |
| 26 | The matcher keeps loading a whole run into memory: no batching | Process per IST business-day window, with overlap for settlement lag and sweeps | **Measured:** peak RSS 979,820 kB (`VmHWM`) for 1M orders over 30 days, about 1 KB per order, and it grows linearly. 1M orders a month is far above the target merchant's volume. Windowing adds edge cases (lag, sweeps across days) for no measured need; it is recorded as future work. | 2026-12-08 |
| 27 | The invoice test set is synthetic only for week 4: 50 generated invoices in 5 layouts, 20% of single-page ones degraded to JPEG scans, with 6 GST rule violations injected at exact counts (§12.2) | Add ~10 real invoices with personal data masked; synthetic PDFs only, no scans | Synthetic data gives an exact answer key for every field and every flag, and needs no masking. The scans stand in for some real-world mess (resolution, skew, noise). Known gap: real invoices vary in ways a generator doesn't (handwriting, stamps, odd templates), so accuracy on them is unmeasured (§16) | 2026-12-08 |
| 28 | Claude Opus 5.5 (`claude-opus-5-5`) extracts by default, behind a `Provider` interface; the eval runs Sonnet 5.5 and Haiku 5.5 on the same invoices, and the default is revisited with measured accuracy, cost and latency (§13) | Haiku 5.5 by default (cheapest: $0.10 / $0.50 per MTok, 40× cheaper than Opus); Sonnet 5.5 as the middle ground; OCR + regex with no LLM | A misread GSTIN or amount costs more than the call does, so start from the most capable model and let measured numbers justify stepping down. OCR + regex breaks on every new layout. The interface keeps the choice a config value (`LLM_MODEL`) | 2026-12-08 |
| 29 | Per-field confidence rated by the model (high / medium / low) plus the printed evidence text; anything not `high`, or with evidence missing from the PDF's text layer, goes to review. The eval measures calibration (accuracy per confidence level) | Token log-probabilities (not exposed for Claude); always review everything; a second model as checker (twice the cost) | Self-rated confidence is cheap but can be miscalibrated, so two checks don't trust it: the evidence check verifies values against the PDF text where there is one, and the eval measures whether `high` really is more accurate. Hand-written GST rules catch arithmetic errors regardless | 2026-12-08 |
| 30 | The extractor stores its data in its own schema `extractor` of the same Postgres 16, with plain-SQL migrations applied at startup by a ~60-line runner on psycopg 3 (advisory lock, one transaction per file, checksums). No ORM | A separate database (or Postgres instance) per service; SQLAlchemy + Alembic; SQLite | One Postgres to run and back up, while the schema boundary keeps ownership clear (recon-engine never reads it). Hand-written SQL keeps the partial unique index, `FOR UPDATE SKIP LOCKED` and jsonb visible and explainable; the runner is small enough to read in an interview. Cost: no autogenerated migrations, and a shared server means a noisy neighbour can affect both services | 2026-12-08 |
| 31 | Approved invoices reach recon-engine through a transactional outbox: approval and outbox row in one transaction; an async sender claims rows with `FOR UPDATE SKIP LOCKED`, POSTs, retries 5xx with jittered backoff; recon-engine's `POST /payables` is idempotent on (supplier GSTIN, FY, invoice number) | Call recon-engine synchronously inside approve; recon-engine reads the `extractor` schema directly; a message broker | A synchronous call either blocks approval when recon-engine is down or loses the payable if it fails after commit. Reading another service's tables couples their schemas. A broker is one more system to run for a few messages a day. The outbox gives at-least-once delivery with no new infrastructure, and the idempotent receiver turns it into exactly one payable (tested) | 2026-12-08 |
| 32 | Payable matching is a rule cascade: reference, then exact amount, then net of TDS (mutually unique), then combined (unique subset-sum). Each rule runs over every payable before the next one starts | Exact amount and a date window only; a global min-cost assignment (Hungarian) scoring amount, date and name similarity | Amount-only misses TDS-deducted and combined payments, and goes wrong when one supplier has similar invoices. A global assignment needs hand-tuned weights, can't say *why* a pair was chosen, and is O(n³). The cascade is deterministic, records the rule that made each match, reuses the stage 4 subset search, and leaves ambiguity unmatched instead of guessing, the same principle as §7.2/§7.3 | 2026-12-08 |
| 33 | Payable matching runs inside the reconciliation run (stage 5), on the same snapshot, with results under the same `run_id` | A separate payables run with its own job kind and run table | One run explains the whole bank statement, and a debit can't be claimed by two independent processes that disagree. A separate run would duplicate the snapshot, job and run plumbing for no gain | 2026-12-08 |
| 34 | TDS is recognised on the taxable value at 0.1 / 1 / 2 / 10%, within ₹1, so payables carry `taxable_paise` (optional in the API) | Exact totals only, with TDS-deducted payments reported as mismatches | Indian B2B payments are routinely made net of TDS, so exact-only matching would flood the queue with false mismatches. The ₹1 tolerance accepts TDS rounded to the paisa or the rupee without knowing the payer's rule. The field is optional so an older extractor's outbox rows still deliver | 2026-12-08 |
| 35 | Payable-matching parameters: a 0–120-day window after the invoice date; due after 45 days (the MSMED Act ceiling for micro and small suppliers); a supplier key of 12 letters and digits, at least 4; a reference of at least 6. The test data is a second bank account (`ACC-PAY-01`) generated by `datagen-payments` | Per-supplier credit terms; fuzzy name matching (edit distance); adding supplier payments to the existing bank file | Per-supplier terms need a supplier master the project doesn't have yet (§16). Fuzzy matching would add a threshold to tune, and false positives. A substring of a squashed name is explainable and covers bank truncation. A separate account keeps every existing dataset and result byte-identical | 2026-12-08 |
| 36 | The dashboard reads one summary endpoint, `GET /summary`, which returns integer `{matched, eligible}` pairs and exceptions by kind and current status | Compute totals in the browser from `/reports/daily` and `/recon-runs/{id}` | The daily report groups by business date, so exceptions without one would drop out, and `/recon-runs/{id}` counts every status. Keeping the arithmetic in one tested query stops the dashboard from re-implementing business rules. Integer pairs leave rounding to the display | 2026-12-09 |
| 37 | The dashboard is served by nginx, which proxies both APIs under one origin (`/api/recon`, `/api/extractor`), resolving them per request | CORS on both services; recon-engine serving the static files | No backend change and no allowed-origin settings to keep in step; the browser never makes a cross-origin call. Serving from recon-engine would tie the frontend to one service and still need CORS for the extractor. Per-request resolution lets nginx start, and the other panels work, when a service is down | 2026-12-09 |
| 38 | With no budget for paid API calls, invoice extraction is measured with a **local model through Ollama** (`qwen2.5vl:7b`, Q4_K_M), behind the same `Provider` interface, with the same prompt and JSON schema, at temperature 0. A Gemini free-tier provider is added for synthetic invoices only. `LLM_PROVIDER` selects the provider; Claude stays the default in code, but its accuracy is unmeasured | Paid Claude runs (the plan in §12.5); Gemini's free tier as the main measurement; text-layer-only input for PDFs; a smaller model that fits in 6 GB of VRAM (`qwen2.5vl:3b`, `gemma3:4b`) | The developer can't pay for any API. A local model costs ₹0 per invoice, needs no key, and keeps invoices on the machine. Gemini's free tier may use prompts to improve Google's products, so it can't be the path for real invoices. qwen2.5vl:7b is the strongest of the small vision models at reading documents and following a schema; it doesn't fit 6 GB, so about half runs on the CPU, which costs latency, not accuracy. PDFs go as text layer plus page images, closest to what Claude gets | 2026-12-09 |
| 39 | A deterministic **normalisation step** between the model and the GST rules: dates read day first; a tax head cleared when its label isn't printed in the PDF text. The model's output is kept unchanged; changes are recorded | A prompt change; clearing CGST/SGST whenever CGST = SGST = IGST on a line (a pattern check); reading dates day first only when unambiguous (a day above 12 or a month name) | Both slips are systematic, so code fixes them for every model, and they're testable offline; a prompt change is model-specific and can't be verified without new runs. The pattern check would also work on scans, but it rewrites amounts from arithmetic alone and could hide a real double charge. The label check can't hide a wrong tax split, because the supplier printed those labels. Day-first is the Indian convention; unambiguous-only would still send about 40% of dates (days 1–12) to review. Checked on a new seed (2028) first, then the held-out set was re-scored once: 88.5% → 99.3% of fields, review 95.0% → 56.7%, slip-through 0 (§13) | 2026-12-09 |
| 40 | **oxlint** for the dashboard (React hooks, accessibility, TypeScript and vitest rules, warnings as errors) | ESLint + typescript-eslint + eslint-plugin-react-hooks (the usual setup); the same but with TypeScript downgraded to 6.0; ESLint with a second TypeScript 6 installed only for linting | The dashboard uses TypeScript 7, the native compiler, which no longer ships the JavaScript API typescript-eslint needs (8.75 supports TypeScript below 6.1), so ESLint couldn't parse `.tsx`. oxlint parses TypeScript itself, so it doesn't depend on the compiler's version, and it has the hooks rules that mattered. Its first run found three real problems in `useLoad` (a missing `fn` dependency, an uncheckable `...deps` spread, state set synchronously in the effect). Cost: fewer rules than ESLint, and a less familiar tool | 2026-12-12 |
| 41 | The dashboard's pages: **react-router** for addresses, hand-written CSS with design tokens, side panels on the native `<dialog>` | Tailwind; a component library (Mantine); no dependency (a hand-written hash router); a hand-built modal with its own focus trap | Addresses make a filtered view shareable and the back button work; react-router is the standard and the only new runtime dependency. Plain CSS keeps every line explainable, and tokens give the dark theme for free. A component library looks finished sooner but is a large dependency with a generic look. `<dialog>` with `showModal()` gets focus trapping, inertness, Esc and focus return from the browser, which a hand-built modal gets wrong easily | 2026-12-12 |
| 42 | Dashboard actions behind **HTTP basic auth at nginx**; nginx overwrites an `X-Reviewer` header with the signed-in user, and the services record it as who acted, ahead of a `reviewer` in the body. Exception events gain an `actor` column | Stay read-only; actions with a name typed in the browser and no sign-in; the dashboard asks nginx who is signed in and puts the name in the body (no service change); recording the actor inside the note | Approving a bill commits money, so it needs an identity. Basic auth at the proxy is a few lines, needs no user table, and protects the page and both APIs at once. Taking the name from a header the proxy sets, not from the request body, means a signed-in user can't record someone else. A separate `actor` column keeps the audit trail queryable and leaves `assignee` meaning whose job it is. Costs: one shared account, no roles, the password sent on every request (HTTPS needed beyond a laptop), and the APIs on their own ports still trust any caller | 2026-12-12 |
| 43 | Loading data in the dashboard: a reconciliation job is **polled** (`GET /jobs/{id}` every second, its id kept in the address), and invoices are uploaded **one at a time**; nginx allows each service's own upload limit | Server-sent events or a WebSocket for job progress; uploading all chosen invoices in parallel | A run takes seconds (69 ms of matching on the demo data), so a one-second poll costs a few requests and needs no new endpoint, connection type or proxy setting; the job row already holds status, attempts and the last error. The extractor reads each invoice with the LLM inside its request, so parallel uploads would only queue there or trip a free-tier rate limit, and one at a time gives each file a clear outcome. nginx's 1 MB default refused a 1.6 MB settlements file with a 413 before it reached recon-engine | 2026-12-12 |

## 15. Security and privacy

- **Secrets** come only from environment variables. `.env` is git-ignored; `.env.example` holds placeholders. The credentials in `docker-compose.yml` are for local development only.
- **`Config` doesn't implement `Debug`**, so `DATABASE_URL` (which contains the password) can't end up in logs through `{:?}`.
- **The API container runs as a non-root user** (uid 10001) on a slim runtime image containing only the binary and CA certificates. So does the extractor image (uid 10001, Python slim, built with a whitelist `.dockerignore`, so the build context never includes `.env`, `data/` or `target/`).
- **CI** runs with a read-only `GITHUB_TOKEN` (`permissions: contents: read`).
- **LLM key:**
  - `ANTHROPIC_API_KEY` is read only by the Anthropic SDK, never by our code, so it can't appear in our objects, logs or error messages;
  - tests and CI use `FakeProvider` and need no key.
- **What the extractor logs per call:** first 12 hex characters of the file hash, model, cache hit, token counts, cost, latency. Never the file, never the extracted fields.
- **What it stores:**
  - the invoice file itself (`extractor.invoices.content`, up to 10 MB), so a reviewer can see it and corrections can be re-checked against its text layer;
  - the model's raw output. Invoices carry business identifiers (GSTINs, addresses) and are kept in the database only;
  - all test invoices are synthetic (decision 27).
- **Real data:** none is in the repository. If real invoices or statements are ever used for testing, personal data (names, addresses, account numbers, phone numbers, UTRs) must be masked first, and unmasked files must never be committed (`data/` is git-ignored).
- **Dashboard sign-in** (decision 42). nginx asks for one username and password (HTTP basic auth) before it serves the page or proxies either API, including `/api/me`.
  - The password comes from `DASHBOARD_PASSWORD` in `.env` and is stored in the container only as a SHA-512 crypt hash (`web/40-basic-auth.sh`). With no password the container refuses to start rather than serve the data unprotected, and a username outside `[A-Za-z0-9._-]{1,64}` is refused too.
  - nginx sets `X-Reviewer` to the signed-in user on every proxied request, replacing anything the browser sent. Both services record it as who approved, rejected, corrected or changed an exception, so a signed-in user can't act in someone else's name (checked: a request sending `X-Reviewer: mallory` was recorded as the signed-in user).
  - Uploads through the proxy are capped at each service's own limit: 200 MB for statement files, 10 MB for invoices (`client_max_body_size`). nginx refuses anything larger with a 413 before it reaches the service.
  - Basic auth sends the password with every request, so it is only safe over HTTPS, which the local demo doesn't have; one shared account has no roles; there is no sign-out short of closing the browser.
- **The APIs themselves have no authentication.** On :8080 and :8090 they trust whoever can reach them, including a `reviewer` named in the body or an `X-Reviewer` header. So they must stay on a private network, reachable only through the dashboard's proxy (§16).

## 16. Limitations and future work

- **Accuracy is measured on synthetic data only**, from a generator that shares the matcher's contract rules (§13).
- **Scope:** CSV files only (no live gateway or bank APIs); one gateway format and one bank format; a single tenant (no merchants, users or permissions); no authentication on either API.
- **The dashboard** (§7.11) has one shared sign-in with no roles and no sign-out, and basic auth needs HTTPS beyond a laptop. Line items can't be corrected there (the API accepts them). Payables can't be loaded there (they arrive as JSON or through the outbox). A failed poll of a reconciliation job stops following it until the page is refreshed, and invoice uploads are not retried. It shows the latest run only, with no trend across runs, and lists exceptions in id order rather than by ₹ (sorting by amount needs a keyset on `(delta_paise, id)` in the API).
- **Next steps:** live gateway and bank feeds; authentication and per-merchant data; a double-entry ledger with export to Tally or Zoho Books; real (masked) invoices in the eval; marketplace settlements (Amazon, Flipkart).
- **Extraction is measured on a local 7B model only** (decisions 38–39, §13). With the normalisation step, 99.3% of fields on the held-out set, but 56.7% of invoices still go to review:
  - 10 of 60 were sent by the model's own low confidence on a tax head the invoice doesn't print. Ignoring confidence on a null, unprinted head would fix it; it needs checking on a new seed, since it was found on the held-out set.
  - Scans gain nothing from the tax-head fix (no text layer to check labels against). Their CGST and SGST errors are caught by `tax_heads`, so they go to review.
  - Claude's accuracy is unmeasured: there is no budget for a run.
- **The invoice test set is synthetic only** (decision 27): no real invoice has been through the extractor. Real invoices have handwriting, stamps, logos, multi-column templates and poor photos that the generator's 5 layouts and simulated scans don't cover.
- **GST rates are not checked against HSN codes or the date's slab structure** (§7.8): an invoice charging 12% on an item that has been at 5% since the September 2025 rate changes passes, as long as its arithmetic is right. The generator itself still uses the older 12% and 28% slabs.
- **Payable matching** (§7.10):
  - Combined payments are found only by an exact subset-sum over the supplier's open payables, capped at 30. At high invoice density, combined recall falls (72.7% at 5× density, §13), and the leftovers become false overdue and unexplained exceptions. Remittance advice, or limiting the candidates to recent invoices, would fix this.
  - A combined payment net of TDS, and a partial payment without the invoice number in the narration, are not recognised.
  - Advance payments (before the invoice date) are never matched, and credit terms are one constant (45 days), not per supplier.
  - The supplier key is a 12-character prefix of the name: a supplier whose bank name differs from its invoice name, or two suppliers sharing a prefix, defeat it. A supplier master with bank-account details would replace it.
  - The test set is synthetic and its narrations are regular. Real narrations vary by bank, and many carry only a UTR.
- **Contract rates are constants** mirrored between `tools/datagen` and `recon/rules.rs`; a per-merchant contracts table would replace both.
- **`duplicate_refund` trusts the orders export:** a genuine refund newer than the export looks like a duplicate.
- **Stage 2 fallback is O(batches × bank rows)**; fine at a few batches per day, needs an interval index if that grows a lot.
- **Stage 4 is exact and sequential:** a sweep that also has a mismatch is not found (it stays an orphan plus missing payouts); rows are processed in date order, so two sweeps competing for one batch would be settled by that order rather than globally; a row with more than 30 candidate batches is only tried against day totals.
- **Workflow:** any status may follow any other (no state machine); there are no users or permissions yet, so `assignee` is free text. A key whose amount changes between runs (say, a larger shortfall) keeps its status: resolving it once hides a later, bigger version of the same problem.
- **Daily report** reads orders and lines from the current tables rather than the run's snapshot, so imports after the run skew it until the next run.
- **Jobs:** workers poll (1 s when idle) rather than using `LISTEN/NOTIFY`; each worker runs one job at a time; finished jobs are never deleted (no retention yet); `peak_rss_kb` is per process, not per job, and Linux-only. A worker that lost its lease still finishes its computation before its write is refused: wasted work, never wrong data.
- **Two read paths scan at 1M orders** (§13): `GET /matches?type=order` filtered to a late business day (230–320 ms) and `GET /reports/daily` (405–527 ms), which re-aggregates all settlement lines per call. Storing per-run batch and per-day totals at write time would make both cheap.
- **The matcher holds a whole run in memory** (decision 26): ~980 MB peak at 1M orders over 30 days. Per-business-day windows would bound it, at the cost of handling settlement lag and sweeps across window edges.
- **Imports of one kind run one at a time** (decision 25). Many merchants uploading at once would queue behind each other; a lock per (kind, merchant) would fix that once there are merchants.
- **`order_settlement_matches` has no foreign keys** (decision 23): its integrity relies on the matcher being the only writer and on nothing deleting runs or input rows.
- **The database enforces "one row, one batch" only for the one-to-one methods** (partial unique index). That a row used by Stage 4 is not also used by a one-to-one method is guaranteed by the matcher, not by a constraint.

## 17. Glossary

| Term | Meaning |
|---|---|
| Reconciliation | Checking that money recorded in one system (orders) matches money in others (gateway settlements, bank) and explaining every difference |
| UTR | Unique Transaction Reference: the reference number banks assign to a NEFT / RTGS / IMPS / UPI transfer; appears in bank statements and settlement reports |
| MDR | Merchant Discount Rate: the fee a payment gateway charges the merchant, as a % of the transaction amount |
| Settlement (T+1 / T+2) | The gateway paying collected money, minus fees, into the merchant's bank account one or two working days after the transaction |
| GSTIN | 15-character GST identification number: 2-digit state code, 10-character PAN, entity number, the letter Z, and a check character |
| CGST / SGST / IGST | Intra-state supply: tax split equally into Central and State GST. Inter-state supply: Integrated GST |
| Place of supply | The location that decides whether a supply is intra-state or inter-state |
| Payable | Money the business owes a supplier |
| Paise | 1/100 of a rupee; all money in LedgerLoop is stored as integer paise |
