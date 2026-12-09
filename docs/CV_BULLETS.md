# CV bullets

Every number here comes from a command actually run, recorded in [DOCUMENTATION §13](DOCUMENTATION.md#13-results) with its dataset, machine and date. All data is **synthetic** (`tools/datagen`); say so if asked. Extraction accuracy is from a local model (`qwen2.5vl:7b` through Ollama), not Claude: no paid API run was done.

## Bullets

- Built **LedgerLoop**, automated bookkeeping for Indian small businesses: a **Rust** (axum, sqlx, PostgreSQL) reconciliation engine and a **Python** (FastAPI) GST-invoice extraction service using an LLM with JSON-schema output, with a React dashboard and a one-command Docker demo.
- Designed a multi-stage matching engine (UTR, exact amount in a settlement window, exact subset-sum for one credit paying many batches, tolerance) that found **every injected anomaly with the exact ₹ amount and zero false positives at 1M orders (17,109 / 17,109)**, with a 99.5% auto-match rate.
- Cut a 1M-order reconciliation from **96.2 s to 11.9 s** (84,000 orders/s) and 1M-row imports by **42–46%** (to 39.0 s) by profiling each phase and the exact SQL: removed foreign-key triggers from a write-once table and replaced `ON CONFLICT` with an anti-join under a Postgres advisory lock, proven by a concurrency test.
- Built a Postgres job queue (`FOR UPDATE SKIP LOCKED`, leases with heartbeats, fencing, exponential backoff); a worker killed mid-run was taken over after its **60 s** lease and the job succeeded on the retry.
- Matched approved supplier invoices to bank debits, including payments net of TDS and one payment covering several invoices: **2,297 of 2,301** expected matches on three 1,000-payable test sets, with **no payment matched to the wrong invoice**, even under a 5× density stress test.
- Made the invoice pipeline safe to operate: a transactional outbox with a status allow-list for retries, a duplicate-bill check on (GSTIN, financial year, invoice number), and an eval harness with a hard USD spend cap that runs offline in CI.
- With no budget for API calls, measured extraction on a **local 7B vision model** behind the same provider interface (₹0 per invoice), then fixed its two systematic errors with a deterministic post-processing step validated on a fresh test set: held-out field accuracy **88.5% → 99.3%**, invoices sent to manual review **95% → 57%**, and **0 invoices with a wrong field marked ready to approve**.

## Where each number comes from

| Bullet | Number | Source |
|---|---|---|
| 2 | 17,109 / 17,109, 0 FP; auto-match 99.5% | §13, 1M benchmark, `recon-eval --run-id 1` (2026-12-08, M1) |
| 3 | 96.2 s → 11.9 s; 84,000 orders/s; imports 67.8 / 77.9 s → 39.0 / 42.1 s | §13, 1M benchmark; journal J-006, J-011 |
| 4 | takeover after the 60 s lease, succeeded on attempt 2 | §13, kill test (2026-12-08) |
| 5 | 2,297 / 2,301; 0 wrong debits; stress set 0 wrong debits | §13, `payables-eval` (2026-12-08); journal J-018 |
| 6 | (no number) | §7.9, §12.5; journal J-015 |
| 7 | 88.5% → 99.3% (5,135 / 5,172); review 95.0% → 56.7%; slip-through 0; ₹0 | §13, invoice extraction and the normalisation follow-up (2026-12-09, M1); decision 39; journal J-019 |
