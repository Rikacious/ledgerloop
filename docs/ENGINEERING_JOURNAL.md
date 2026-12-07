# LedgerLoop — Engineering Journal

> **Report 1 of 3.** A running record of every significant problem hit while building LedgerLoop: how it showed up, how it was investigated, and how it was solved. It is also the source for interview stories.

**How entries get written**
- Run `/journal <what went wrong>` in Claude Code, or
- Claude Code adds them itself, following the rules in `CLAUDE.md`.

**Rules**
- Copy exact error messages.
- Use only measured before/after numbers.
- Include dead ends; they show how you reason.
- Record time spent honestly.

---

## Index

| ID | Date | Week | Component | Problem (one line) | Status | Time spent |
|---|---|---|---|---|---|---|
| [J-001](#j-001-sqlx-cli-refused-to-install-on-rustc-191) | 2026-12-07 | 0 | infra | sqlx-cli 0.9.1 refused to install on rustc 1.91; forced a Rust/sqlx version decision | resolved | _to confirm_ |
| [J-002](#j-002-refund-only-batches-at-the-end-of-the-window-had-no-bank-row) | 2026-12-07 | 1 | datagen | Net-negative (refund-only) batches had no bank row; would cause false exceptions | resolved | _to confirm_ |

## Session log

| Date | What got done | Blockers | Next step |
|---|---|---|---|
| 2026-12-07 | Week 0 complete: repo + public GitHub remote, Postgres 16 + API in compose, `/health` with DB check, startup migrations, uv workspace, CI green on first run. Added `docs/daily-reports/` (entry 001) and made `/session-end` write a daily report. | sqlx-cli vs rustc 1.91 (J-001); `gh` not on PATH in the VS Code terminal until VS Code restarts | Week 1: define the three input formats (orders, gateway settlement, bank statement), then start `tools/datagen` |

---

## Entries

<!--
ENTRY TEMPLATE: copy everything between the lines for each new entry.
----------------------------------------------------------------------
### J-XXX: <short title>

- **Date:**
- **Build-plan week:**
- **Component:** ingestion / matcher / fee-check / jobs / API / extractor / GST-validation / infra / dashboard
- **Severity:** blocker / major / minor
- **Time spent:**

**Context**
What I was trying to do when this happened.

**Problem**
What went wrong: symptom, exact error message, failing test, or wrong number.

**Investigation**
Steps taken and hypotheses tested, including the ones that turned out wrong.

**Root cause**
The actual reason, in one or two sentences.

**Options considered**

| Option | Pros | Cons |
|---|---|---|
| | | |

**Resolution**
What changed, and why this option. Files touched; commit hash.

**Verification**
The test or measurement that proves it's fixed: before → after.

**Lesson / interview takeaway**
One or two sentences, ready to tell as a STAR story.

**AI assistance** (optional)
What Claude Code suggested, and what I decided.
----------------------------------------------------------------------
-->

### J-001: sqlx-cli refused to install on rustc 1.91

- **Date:** 2026-12-07
- **Build-plan week:** 0
- **Component:** infra
- **Severity:** minor
- **Time spent:** _to confirm with developer_

**Context**
Installing the Week 0 prerequisites. The crate was written against sqlx 0.8, and sqlx-cli was being installed with `cargo install sqlx-cli --no-default-features --features rustls,postgres`. The local toolchain was rustc 1.91.0.

**Problem**
Without a version pin, `cargo install` picked the newest sqlx-cli, which rejected the toolchain:

```
error: cannot install package `sqlx-cli 0.9.1`, it requires rustc 1.94.0 or newer, while the currently active rustc version is 1.91.0
`sqlx-cli 0.9.0-alpha.1` supports rustc 1.86.0
```

**Investigation**
1. sqlx 0.9 had been released, with `rust-version = 1.94.0`; `cargo info sqlx@0.9` confirmed it. The planned crate (sqlx 0.8) and the CLI that installs by default (0.9) were on different majors.
2. A second, hidden problem: CI uses `dtolnay/rust-toolchain@stable`, which was already 1.100. Even with matching sqlx versions, local clippy (1.91) and CI clippy (1.100) would disagree on lints, and `-D warnings` would make CI fail on code that passes locally.
3. Checked that sqlx 0.9 kept the 0.8 feature names (`runtime-tokio`, `tls-rustls`, `postgres`, `macros`, `migrate`). Only the version number in `Cargo.toml` had to change.

**Root cause**
The local toolchain was a year behind stable, and `cargo install` resolves to the newest release, whose MSRV was higher than the installed rustc.

**Options considered**

| Option | Pros | Cons |
|---|---|---|
| Pin rustc 1.91 (`rust-toolchain.toml`), stay on sqlx 0.8, install sqlx-cli 0.8.x | Reproducible; local and CI identical; sqlx 0.8 is well documented | Starts on an older major that needs a migration later |
| `rustup update stable`, move to sqlx 0.9, no pin | Current versions; nothing to migrate later | sqlx 0.9 has fewer examples; CI `stable` can drift ahead of local again |
| Update Rust and pin it, keep sqlx 0.8 | Reproducible and current compiler | Still on the older sqlx major |

**Resolution**
The developer chose option 2. Ran `rustup update stable` (1.91.0 → 1.100.1), bumped `sqlx` to `0.9` and `rust-version` to `1.94` in `services/recon-engine/Cargo.toml`, and installed sqlx-cli 0.9.1. The Dockerfile build image is `rust:1.100-bookworm`, to match. Decision recorded as #5 in DOCUMENTATION.md §14. Commit `fe8d117`.

**Verification**
- `cargo install sqlx-cli …`: exit 101 → exit 0 (`sqlx-cli 0.9.1`).
- With sqlx 0.9: `cargo build --all-targets`, `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean, and `cargo test` passes 2/2.

**Lesson / interview takeaway**
A toolchain is a dependency too: an out-of-date compiler shows up first as an install error, and later as "passes locally, fails in CI" lint differences. Decide on purpose whether to pin it, and write down the trade-off.

**AI assistance**
Claude Code found the version mismatch and the hidden local-vs-CI clippy drift, and laid out the three options. The developer chose to move to current versions without a pin.

### J-002: Refund-only batches at the end of the window had no bank row

- **Date:** 2026-12-07
- **Build-plan week:** 1
- **Component:** datagen
- **Severity:** minor
- **Time spent:** _to confirm with developer_

**Context**
Writing invariant tests for the clean (anomaly-free) generator: every settlement batch should have exactly one bank credit equal to its net.

**Problem**
The invariant test failed with a `KeyError` in `test_each_batch_has_one_bank_credit_equal_to_its_net` (`tools\datagen\tests\test_generate.py:92`). A debug script listing batches without a credit printed four, all at the end of the window, all negative:

```
missing credit: Batch(settlement_id='setl_20261113_01', ..., settled_on=datetime.date(2026, 11, 13), net_paise=-165900)
missing credit: Batch(settlement_id='setl_20261114_01', ..., net_paise=-286800)
missing credit: Batch(settlement_id='setl_20261115_01', ..., net_paise=-178600)
missing credit: Batch(settlement_id='setl_20261116_01', ..., net_paise=-93600)
batches 15 credit days 11
```

**Investigation**
1. Orders stop at day D, but refunds can come up to 5 days later and settle the day after. So the last few batches contain only refunds, and their net is negative.
2. The generator skipped any batch whose net wasn't positive ("the gateway carries it forward"). That was a deliberate simplification, but it broke "every batch has one bank row".
3. Considered the impact on Week 2: an unmatched negative batch would be flagged as a missing payout, a **false exception** in the eval that no injected anomaly explains.

**Root cause**
A finite generation window produces refund-only, net-negative batches, and the generator gave them no bank movement.

**Options considered**

| Option | Pros | Cons |
|---|---|---|
| Relax the test to positive batches only | One-line change | Leaves false exceptions for the Week 2 matcher |
| Keep generating refunds only inside the order window | No negative batches | Unrealistic (refunds don't stop when sales do) and still fragile at the edge |
| Net-negative batch → gateway **debit** ("refund recovery") with the batch UTR | Every batch has exactly one bank row equal to its net; mirrors gateways debiting the merchant | One more narration type to handle in matching |

**Resolution**
A net-negative batch now produces a bank debit, `NEFT DR-DEMOPG PAYMENTS REFUND RECOVERY`, carrying the batch's UTR (blank at the usual rate). The invariant became "one bank row per batch whose credit − debit equals the batch net", and a new test checks that the refund-only tail batches are exactly the recovery debits. Recorded as DOCUMENTATION §14 decision 10. Commit `537422d`.

**Verification**
`uv run pytest`: the failing test passed after the change. At the time of the fix the suite was 37 passed, 0 failed; with the anomaly tests added it is 51 passed.

**Lesson / interview takeaway**
Synthetic data has edge effects at the boundaries of its window. An invariant test ("every batch has a bank row") caught a gap that would otherwise have shown up a week later as unexplained false positives in the precision numbers.

**AI assistance**
Claude Code wrote the failing invariant test, found the negative tail batches with a debug script, and proposed the refund-recovery debit.

---

## Week reviews

<!--
WEEK REVIEW TEMPLATE
### Week N review (dates)
- **Planned:**
- **Done:**
- **Slipped (and why):**
- **Metrics snapshot:** (measured numbers only)
- **Biggest problem this week:** link to J-xxx
- **What I'd do differently:**
-->

### Week 0 review (2026-12-07)
- **Planned:** repo and starter kit; `docker-compose.yml` with PostgreSQL 16; Rust service with `GET /health`; sqlx migrations; GitHub Actions running cargo fmt/clippy/test, ruff and pytest.
- **Done:** everything planned, plus:
  - `/health` also checks the database: 200, or 503 within the 3 s pool timeout;
  - migrations run at API startup;
  - a uv workspace with a placeholder `tools/datagen` package so pytest has a test to run.

  DoD met:
  - `docker compose up` starts Postgres and the API;
  - `GET /health` returns `200 {"db":"ok","status":"ok"}`;
  - CI run [47763558288](https://github.com/Rikacious/ledgerloop/actions/runs/47763558288) is green (Python 7 s, Rust 1 m 21 s).
- **Slipped (and why):** nothing.
- **Metrics snapshot:** none yet. The first measured number (import rows/sec) comes in Week 1.
- **Biggest problem this week:** [J-001](#j-001-sqlx-cli-refused-to-install-on-rustc-191), sqlx-cli refused to install on rustc 1.91. It led to moving to Rust 1.100.1 and sqlx 0.9.
- **What I'd do differently:** _developer to fill in_

---

## Top 5 interview stories

> Fill this in at the end. Pick the five entries that best show debugging skill, design judgement and business impact.

| # | Journal entry | Situation | Task | Action | Result (measured) |
|---|---|---|---|---|---|
| 1 | | | | | |
| 2 | | | | | |
| 3 | | | | | |
| 4 | | | | | |
| 5 | | | | | |
