# CLAUDE.md — LedgerLoop

## What this project is

LedgerLoop (working name) is automated bookkeeping for Indian small businesses and D2C sellers. It has two components:

1. **recon-engine** (Rust): reconciles orders, payment-gateway settlements and bank statements. Flags missing or short settlements, fee overcharges, duplicate refunds and unexplained credits, with the ₹ value at stake.
2. **invoice-extractor** (Python): reads GST purchase invoices with an LLM, validates them against GST rules, and sends approved payables to recon-engine.

This is a **portfolio project for SDE (Backend / Systems) roles**. The developer must be able to explain every design decision in an interview. Optimise for clarity and correctness over cleverness.

The plan is in `docs/BUILD_PLAN.md`. Follow its week order and meet each week's Definition of Done before moving on.

## Stack and conventions

- **Rust** (stable), in `services/recon-engine`:
  - axum, tokio, sqlx (Postgres), serde, thiserror/anyhow, tracing.
  - A step is done only when `cargo fmt`, `cargo clippy -- -D warnings` and `cargo test` all pass.
- **Python** 3.11+, in `services/invoice-extractor`, `tools/datagen` and `tools/eval`: FastAPI, pydantic v2, pytest, ruff.
- **Database:** PostgreSQL 16 via `docker compose`. Migrations with sqlx-cli in `services/recon-engine/migrations`.
- **Money:** integer paise everywhere (`i64` / `BIGINT`). Never use floats for money. Document every rounding rule in DOCUMENTATION.md.
- **Time:** store UTC (`timestamptz`). Business dates and settlement windows use IST calendar days (Asia/Kolkata).
- **Secrets:** LLM API keys come only from environment variables (`.env`, git-ignored). Keep `.env.example` up to date.
- **Data:**
  - All test data is synthetic, from `tools/datagen`, unless the developer says otherwise.
  - Real invoices or statements must have personal data masked.
  - Never commit unmasked real data.

## How to work

- Work in small steps. Each step ends with passing tests and a commit with a clear message.
- **Non-trivial design choices** (schema, matching algorithm, concurrency model, library choice):
  - present 2–3 options with trade-offs and let the developer choose;
  - record the decision in the "Design decisions" section of `docs/DOCUMENTATION.md`.
- Briefly explain non-obvious code as you write it. For the core matching algorithm, agree on the approach with the developer before implementing it.
- **Never invent results.** Benchmark and accuracy numbers come only from commands actually run. Record the command, dataset size, machine and date.

## Documentation protocol (mandatory)

Three reports are kept up to date throughout the build. They are deliverables, not afterthoughts.

### Report 1: `docs/ENGINEERING_JOURNAL.md` (problems and how they were solved)

Add an entry, using the template in the file, when any of these happens:
- a bug or failing test needed more than about 15 minutes, or more than one attempt, to fix;
- a design or approach had to change;
- a performance, correctness or data-quality problem was found;
- a tool, library or external API behaved unexpectedly.

Entry rules:
- Quote the exact error text; use measured before/after numbers.
- Include the dead ends.
- Ask the developer for anything you don't know (time spent, why an option was preferred); never guess.
- Update the Index table with every new entry.

At the end of each session, add a row to the Session log. At the end of each build-plan week, add a Week review. Delete the example entry J-000 before writing J-001.

### Report 2: `docs/DOCUMENTATION.md` (how the finished system works)

- Update it in the same change whenever a feature is completed, or an API, schema, config value or algorithm changes.
- Remove a section's TODO comment once the section is filled.
- The Results section holds measured numbers only.

### Report 3: `docs/daily-reports/` (what was built, why, and likely interview questions)

- At the end of every work session, write a new numbered entry, following step 5 of `.claude/commands/session-end.md`.
- Do this whenever the session ends, even if the developer says "let's stop here" or "wrap up" instead of typing `/session-end`.
- These are interview-prep notes for the developer:
  - explain the reasoning behind each choice and the alternatives rejected, not just what changed;
  - measured numbers only.

## Custom commands

Defined in `.claude/commands/`:
- `/journal <problem>`: write an Engineering Journal entry.
- `/docs-sync`: bring DOCUMENTATION.md up to date with the code.
- `/session-end`: session log, missed journal entries, docs sync, daily report, next task.

## Repo layout

See the "Repo layout" section of `docs/BUILD_PLAN.md`.
