# Daily reports

One entry per working day: what was built, why it was built that way, and what an interviewer is likely to ask about it. These are study notes for interview preparation. The other two reports have different jobs: problems and fixes go in [ENGINEERING_JOURNAL.md](../ENGINEERING_JOURNAL.md), and the system as built is described in [DOCUMENTATION.md](../DOCUMENTATION.md).

File naming: `NNN-YYYY-MM-DD-<topic>.md`, numbered in order.

| # | Date | Build-plan week | Topic |
|---|---|---|---|
| [001](001-2026-12-07-week0-foundation.md) | 2026-12-07 | 0 | Foundation: Rust service, `/health`, migrations, Docker, CI |
| [002](002-2026-12-07-week1-data-and-ingestion.md) | 2026-12-07 | 1 | Synthetic data generator, ingestion schema, idempotent import API, 100k baseline |
| [003](003-2026-12-07-week2-matching-engine.md) | 2026-12-07 | 2 | Matching engine: pure matcher, snapshot runs API, eval and CI accuracy check, FK write cost |
| [004](004-2026-12-08-week3-hard-cases-jobs-scale.md) | 2026-12-08 | 3 | Many-to-one matching, Postgres job queue with leases, exception workflow, 1M benchmark: run 96 s → 12 s |
| [005](005-2026-12-08-week4-invoice-extractor.md) | 2026-12-08 | 4 | GST invoice generator, hand-written GST rules, LLM extraction pipeline, extractor service with review queue and transactional outbox |
| [006](006-2026-12-09-week5-payables-dashboard-demo.md) | 2026-12-09 | 4–5 | Payables end to end (outbox bugs, idempotent receive), stage 5 payable matching, a spend-capped LLM eval, `/summary`, React dashboard behind nginx, one-command demo |
| [007](007-2026-12-09-week4-local-model-eval.md) | 2026-12-09 | 4 | No API budget: Ollama and Gemini free-tier providers, the extraction accuracy report from a local 7B model (88.5% of fields, slip-through 0, ₹0) |
| [008](008-2026-12-10-normalisation-step.md) | 2026-12-10 | 4 | A deterministic normalisation step (day-first dates, a label check for tax heads), validated on a new seed: held-out fields 88.5% → 99.3%, review 95.0% → 56.7%, slip-through 0 |
| [009](009-2026-12-12-dashboard-workflows.md) | 2026-12-12 | 5 (follow-up) | Dashboard routing, signed-in review and audit history, CSV imports, reconciliation job tracking, invoice uploads, and the browser-driven demo |
