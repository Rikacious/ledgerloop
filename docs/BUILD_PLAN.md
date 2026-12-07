# LedgerLoop — Build Plan

> **LedgerLoop** is a working name. Rename it freely; update `CLAUDE.md` and `README.md` if you do.

## Goal

Automated bookkeeping for Indian small businesses and D2C sellers, built as a portfolio project for **SDE (Backend / Systems)** roles. It has two components:

1. **Reconciliation engine** (Rust + PostgreSQL). Matches orders, payment-gateway settlements and bank statements. Flags missing or short settlements, fee overcharges, duplicate refunds and unexplained bank credits, with the rupee value at stake.
2. **GST invoice extractor** (Python + LLM). Reads purchase invoices (PDF or photo), validates them against GST rules, catches duplicate bills, and sends approved payables to the reconciliation engine.

**Time budget:** about 5.5 weeks at 2–3 hours a day, alongside daily DSA practice.

---

## Architecture at a glance

```mermaid
flowchart LR
    subgraph Sources
        O[Orders CSV]
        G[Gateway settlement report]
        B[Bank statement CSV]
        I[Purchase invoices PDF/JPG]
    end
    O --> ING["Ingestion<br/>(idempotent imports)"]
    G --> ING
    B --> ING
    ING --> DB[(PostgreSQL)]
    DB --> M["Matching engine<br/>stages 1-4"]
    M --> EX[Exceptions queue]
    M --> R[Reports API]
    I --> X["Invoice extractor<br/>LLM + GST validation"]
    X -->|approved payables| DB
    R --> UI[Dashboard]
    EX --> UI
```

## Repo layout

```
ledgerloop/
├── CLAUDE.md                  # instructions Claude Code reads every session
├── README.md
├── docker-compose.yml
├── services/
│   ├── recon-engine/          # Rust: axum, tokio, sqlx
│   └── invoice-extractor/     # Python: FastAPI, pydantic
├── tools/
│   ├── datagen/               # synthetic data + ground truth
│   └── eval/                  # accuracy and benchmark scripts
├── web/                       # React dashboard (week 5)
├── docs/
│   ├── BUILD_PLAN.md          # this file
│   ├── ENGINEERING_JOURNAL.md # report 1: problems and how they were solved
│   ├── DOCUMENTATION.md       # report 2: how the system works
│   └── daily-reports/         # per-day explainers + likely interview questions
└── .claude/commands/          # /journal, /docs-sync, /session-end
```

---

## Week-by-week plan

Each week ends with a **Definition of Done (DoD)**. A week isn't finished until its DoD is met and the Week review is written in the journal.

### Week 0: Setup (2 days)

- Create the repo and copy in this starter kit.
- `docker-compose.yml` with PostgreSQL 16.
- Rust workspace in `services/recon-engine` with an axum `GET /health` endpoint.
- sqlx migrations set up.
- GitHub Actions running `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test`, `ruff` and `pytest`.

**DoD:** `docker compose up` starts Postgres and the API; `GET /health` returns 200; CI is green.

### Week 1: Synthetic data and ingestion

- **Input formats.** Define three formats, based on real Indian ones:
  - Orders.
  - Gateway settlement report. Include the MDR fee, 18% GST on the fee, T+1/T+2 batches and the UTR.
  - Bank statement. Include value date, description, UTR, credit and debit.
- **Data generator** (`tools/datagen`):
  - Generate N orders over D days.
  - Settle them in daily batches, with bank credits per batch.
  - Inject anomalies at configurable rates.
  - Write a `ground_truth.csv` listing every injected anomaly.
- **Anomaly catalogue.** Each type is injected and must be detected.

  | Type | What happens | Business loss |
  |---|---|---|
  | Missing settlement | Order paid, never settled | Full order value |
  | Short settlement / excess fee | Fee charged above contracted MDR | Fee difference |
  | Duplicate refund | Same refund processed twice | Refund amount |
  | Delayed settlement | Settled after T+3 | Cash-flow delay |
  | Orphan bank credit | Credit with no matching settlement | Unexplained money (audit risk) |
  | Batch total mismatch | Bank credit ≠ sum of its settlement batch | Difference |
  | Partial payment | Order paid only in part | Shortfall |

- **Schema and migrations.** Store all money as `BIGINT` paise.
- **Import endpoint:** parse, validate, normalise and store each file. Re-imports must be idempotent:
  - same file → detected by SHA-256 hash;
  - repeated rows → detected by natural keys.
- Malformed rows are reported, never crash the import.

**DoD:**
- 100k orders generated and all three files imported.
- Re-importing the same file creates 0 new rows.
- Malformed rows are reported.

**Record:** baseline import speed (rows/sec).

### Week 2: Matching engine v1

- **Stage 1:** match orders to settlements on `payment_id` or `order_ref` (exact match).
- **Stage 2:** match settlement batches to bank credits on UTR. If there's no UTR, fall back to amount + date window.
- **Stage 3, fee check:**
  - expected fee = gross × MDR, plus 18% GST on the fee;
  - flag anything outside tolerance;
  - write the rounding rule down.
- **Exceptions:** anything unmatched or flagged becomes an exception, with a kind, a severity and a ₹ delta.
- **Eval script** (`tools/eval`): compare exceptions with `ground_truth.csv` and print precision and recall for each anomaly type.

**DoD:** the eval runs in CI on a small dataset and prints the precision/recall table.

### Week 3: Hard cases, background jobs, scale

- **Stage 4, many-to-one matching:** one bank credit covers several settlements and has no UTR.
  - First try day-level batch totals; this is the common case.
  - If that fails, run a bounded subset-sum over candidates inside the date window. Cap the candidate count and use meet-in-the-middle.
  - Document the time complexity.
- **Job runner:**
  - a `jobs` table, with workers claiming jobs via `SELECT … FOR UPDATE SKIP LOCKED`;
  - leases, plus retries with exponential backoff;
  - a reconciliation run executes as a background job.
- **REST API:** imports, reconciliation runs, jobs, matches, exceptions (resolve and add notes), daily report.
- **Performance:**
  - bulk-load with Postgres `COPY`;
  - add the right indexes;
  - process the matcher in batches;
  - benchmark 1M orders end to end.

**DoD:**
- 1M-order benchmark recorded: total time, rows/sec, peak memory and machine spec.
- Precision/recall re-run, including batch-mismatch anomalies.

### Week 4: GST invoice extractor (GenAI)

- **Test set:**
  - A script generates about 50 synthetic GST invoices (PDF) in varied layouts, with known field values.
  - Add about 10 real invoices with personal data masked.
- **Extraction:** an LLM with vision and JSON-schema output.
  - Keep the provider behind an interface.
  - Read the API key from an environment variable.
- **Validation rules:**
  - GSTIN format and check character; valid state code.
  - Intra-state supply → CGST + SGST; inter-state → IGST, based on place of supply.
  - Line items sum to the total; tax = taxable value × rate, within a rounding tolerance.
  - Invoice number at most 16 characters and unique per supplier per financial year. This is the duplicate-bill check.
- **Review flow:**
  - Any failed rule or low-confidence field sends the invoice to a review queue.
  - An approve endpoint sends the payable to the recon engine.
- **Cost controls:** cache results by file hash, rate-limit LLM calls, and log tokens and ₹ cost per invoice.

**DoD:** accuracy report with field-level accuracy, % sent to review, and average cost and latency per invoice.

### Week 5: Integration, dashboard, polish

- Match approved payables against bank debits, reusing the matcher.
- Minimal React dashboard:
  - match rate;
  - open exceptions by kind and ₹ value;
  - invoice review queue.
- Finalise both reports, add a README demo GIF, and write CV bullets from measured numbers.

**DoD:**
- A one-command demo works.
- `DOCUMENTATION.md` has no TODOs left for built features.
- The journal's "Top 5 interview stories" is filled in.

---

## Metrics to report

| Metric | Definition |
|---|---|
| Auto-match rate | Matched records ÷ total eligible records |
| Precision / recall per anomaly type | Measured against `ground_truth.csv` |
| Throughput | Rows/sec for import and for matching; end-to-end time for 1M orders; peak memory |
| Extraction accuracy | Correct fields ÷ total fields, on the labelled invoice set |
| Review rate | Invoices sent to human review ÷ total invoices |
| Cost and latency | ₹ per invoice; p50 / p95 seconds per invoice |

**Rule:** every number in the CV or the docs must come from a command actually run. Record each one in the Results section of `DOCUMENTATION.md`, with the command, dataset size, machine and date. Label simulated data as simulated.

## Planned API

These are targets. `DOCUMENTATION.md` records what is actually built.

| Service | Method | Path | Purpose |
|---|---|---|---|
| recon | POST | `/imports` | Upload orders / settlements / bank file (idempotent) |
| recon | GET | `/imports/{id}` | Import status, row counts, rejected rows |
| recon | POST | `/reconciliations` | Start a run for a date range (returns job id) |
| recon | GET | `/jobs/{id}` | Job status |
| recon | GET | `/matches` | Matches, filtered by date |
| recon | GET | `/exceptions` | Exceptions, filtered by kind and status |
| recon | PATCH | `/exceptions/{id}` | Resolve, assign, add notes |
| recon | GET | `/reports/daily` | Daily summary: match rate, ₹ at risk |
| recon | POST | `/payables` | Receive approved payables from the extractor |
| extractor | POST | `/invoices` | Upload an invoice; returns fields and validation flags |
| extractor | GET | `/invoices/{id}` | Invoice detail |
| extractor | POST | `/invoices/{id}/approve` | Approve after review; sends the payable to recon |

## Out of scope

These are left out to keep the project shippable:
- Live bank or gateway APIs (CSV only).
- Multi-tenant auth beyond API keys.
- A full double-entry ledger.
- GST return filing.

## CV bullet shapes

Fill these in only with measured numbers.

- Built LedgerLoop, a payment reconciliation engine for small businesses (Rust, PostgreSQL):
  - auto-matched **[X]%** of **[N]** simulated transactions;
  - detected **[Y] of [Z]** injected discrepancies worth **₹[V]**;
  - reconciled 1M orders in **[T] s**.
- Designed a many-to-one settlement matcher (bounded subset-sum) that resolved **[X]%** of batch credits without bank references.
- Built a GST invoice extractor (LLM + rule-based validation):
  - **[A]%** field accuracy on **[n]** invoices;
  - **[R]%** auto-approved, at **₹[c]** per invoice;
  - catches duplicate bills before payment.
