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
| [J-001](#j-001-sqlx-cli-refused-to-install-on-rustc-191) | 2026-12-07 | 0 | infra | sqlx-cli 0.9.1 refused to install on rustc 1.91; forced a Rust/sqlx version decision | resolved | < 15 min |
| [J-002](#j-002-refund-only-batches-at-the-end-of-the-window-had-no-bank-row) | 2026-12-07 | 1 | datagen | Net-negative (refund-only) batches had no bank row; same test run: `parse_rupees` accepted `"--5"` | resolved | < 15 min |
| [J-003](#j-003-sqlx-09-refused-sql-built-with-format) | 2026-12-07 | 1 | ingestion | sqlx 0.9 rejected `format!`-built SQL (`SqlSafeStr`); switched to a `concat!` macro | resolved | < 15 min |
| [J-004](#j-004-server-import-time-was-longer-than-curls-end-to-end-time) | 2026-12-07 | 1 | ingestion | Benchmark: server `elapsed_ms` 1–2% longer than curl's end-to-end time; clock mismatch suspected | open (cause unconfirmed) | < 15 min |
| [J-005](#j-005-powershell-broke-git-commit-messages-twice) | 2026-12-07 | 0–1 | infra | PowerShell 5.1 split a quoted commit message and wrote a BOM into a commit subject | resolved | < 15 min |
| [J-006](#j-006-foreign-keys-made-writing-a-runs-matches-30-times-slower) | 2026-12-07 | 2 | matcher | 100k run spent ~95% of its time writing matches; FK checks make the insert ~30× slower | resolved (week 3, decision 23) | > 1 h |
| [J-007](#j-007-finished_at-recorded-when-the-write-started-not-when-it-ended) | 2026-12-07 | 2 | API | `finished_at = now()` recorded the write transaction's start, not the end of the run | resolved | > 1 h |
| [J-008](#j-008-recon-eval-crashed-printing--on-windows) | 2026-12-07 | 2 | eval | `recon-eval` crashed printing "₹" on a Windows console (cp1252) | resolved | ~15–30 min |
| [J-009](#j-009-copy-made-imports-only-2-5-faster-the-time-was-in-an-fk-check-and-a-collation-aware-index) | 2026-12-08 | 3 | ingestion | COPY instead of UNNEST saved only 2–5%: ~95% of import time is an FK trigger and a collation-aware unique index | resolved (decisions 24–25; see J-011) | < 15 min |
| [J-010](#j-010-a-sweep-member-hid-a-batch-mismatch-from-the-tolerance-pass) | 2026-12-08 | 3 | matcher | Sweep-heavy eval: 2 of 18 batch mismatches reported as missing payout + orphan; a sweep member made pass C ambiguous | resolved | > 1 h |
| [J-011](#j-011-collate-c-changed-nothing-end-to-end-on-conflict-was-the-real-cost) | 2026-12-08 | 3 | ingestion | `COLLATE "C"` gave no end-to-end gain; `ON CONFLICT`'s per-row speculative insertion and the FK triggers were the cost | resolved (decision 25) | > 1 h |
| [J-012](#j-012-a-dropped-foreign-key-also-dropped-the-cascade-the-bench-reset-relied-on) | 2026-12-08 | 3 | matcher | After dropping the FKs, the benchmark's `TRUNCATE … CASCADE` left old match rows; the next run 1 hit a duplicate key | resolved | > 1 h |
| [J-013](#j-013-the-invoice-generators-answer-key-had-invoices-with-two-problems) | 2026-12-08 | 4 | datagen | Invoice generator answer key: a duplicate could carry a second problem, a line-sum shift broke whole-rupee totals, and one duplicate overwrote another's source | resolved | 15–30 min |
| [J-014](#j-014-anthropic-2x-is-built-on-httpx2-not-httpx) | 2026-12-08 | 4 | extractor | `ModuleNotFoundError: No module named 'httpx'`: anthropic 2.18 uses its own `httpx2`, and its exceptions take `httpx2` objects | resolved | 15–30 min |
| [J-015](#j-015-the-outbox-would-have-dropped-every-approved-payable-on-a-404) | 2026-12-08 | 4 | extractor | The outbox treated recon-engine's 404 as permanent: every approved payable would have been dropped; now only 400/409/422 are final | resolved | < 15 min |
| [J-016](#j-016-a-missing-api-key-gave-a-bare-http-500) | 2026-12-08 | 4 | extractor | No API key: anthropic 2.18 raises a plain `TypeError`, which escaped the error mapping as a bare 500; now a `config` error (502) | resolved | < 15 min |
| [J-017](#j-017-vitest-failed-every-suite-from-a-lowercase-drive-path) | 2026-12-09 | 5 | web | vitest 5: `Cannot read properties of undefined (reading 'config')` from `c:\…`, fine from `C:\…` | worked around (cause unconfirmed) | < 15 min |
| [J-018](#j-018-at-5-invoice-density-combined-payments-stopped-matching) | 2026-12-08 | 5 | matcher | Stress set at 5× density: combined payments 72.7% (69 over the cap, 9 ambiguous), 71 false exceptions, 0 wrong matches | documented (fails safe) | 15–30 min |
| [J-019](#j-019-no-api-budget-the-extraction-eval-moved-to-a-local-model) | 2026-12-09 | 4 | extractor | No budget for any paid API: the week 4 accuracy report couldn't run on Claude; added Ollama and Gemini free-tier providers and measured a local 7B model | resolved (decision 38) | 30–60 min |
| [J-020](#j-020-the-local-models-two-systematic-slips-sent-95-of-invoices-to-review) | 2026-12-09 | 4 | extractor | Two systematic slips (dates as printed, CGST/SGST on inter-state invoices) sent 95% of invoices to review; a deterministic normalisation step, checked on a new seed first | resolved (decision 39) | 1–2 h |

## Session log

| Date | What got done | Blockers | Next step |
|---|---|---|---|
| 2026-12-07 | Week 0 complete: repo + public GitHub remote, Postgres 16 + API in compose, `/health` with DB check, startup migrations, uv workspace, CI green on first run. Added `docs/daily-reports/` (entry 001) and made `/session-end` write a daily report. | sqlx-cli vs rustc 1.91 (J-001); `gh` not on PATH in the VS Code terminal until VS Code restarts | Week 1: define the three input formats (orders, gateway settlement, bank statement), then start `tools/datagen` |
| 2026-12-07 (2) | Week 1 complete: datagen (formats, 7 anomaly types, ground truth, malformed rows), ingestion schema, float-free Rust parsers, idempotent `POST/GET /imports`, 100k benchmark (orders 21,490 rows/s, settlements 19,050 rows/s; 0 rows on re-import; 203/203 malformed rows reported). Pushed; CI green. Journal J-002 to J-005. | sqlx 0.9 `SqlSafeStr` (J-003); unexplained server-vs-curl clock gap (J-004) | Week 2: agree the matching approach (stages 1–3, exceptions) before implementing |
| 2026-12-07 (3) | Week 2 complete: matching schema, pure matcher (stages 1–3, 9 exception kinds), runs API, `recon-eval`, CI eval job (DoD). Measured: 100% precision/recall on synthetic data (small, half-UTR, 100k); 100k run 6.31 s, ~95% of it writing matches. Pushed; CI green. Journal J-006 to J-008. | FK write cost (J-006, deferred); `now()` timestamp bug (J-007) | Week 3: many-to-one matching (stage 4), job runner, 1M benchmark; decide the FK question |
| 2026-12-08 | Week 3 complete (commits `d2d73f9` … `9d6f052`): generator payout cycles and sweeps, Stage 4 many-to-one matching, background jobs with leases, exception workflow, matches and daily report, COPY import, 1M benchmark and checkpoint decisions 23–26. Measured at 1M: run 96.2 s → 11.9 s; imports 67.8 / 77.9 s → 39.0 / 42.1 s; accuracy 17,109 / 17,109. A harder eval found and fixed a real matcher defect (J-010). Kill test: takeover after the 60 s lease. Pushed; CI [run 48022895742](https://github.com/Rikacious/ledgerloop/actions/runs/48022895742) green. | The collation fix moved nothing end to end; `ON CONFLICT` was the real cost (J-011). Dropping the FKs broke the bench reset's cascade (J-012). | Week 4: the GST invoice extractor (agree the test-set approach and the LLM provider interface first) |
| 2026-12-08 (2) | Week 4 steps 1–3 and half of step 4 (commits `5bb818a` … `12dd9de`, not pushed): synthetic GST invoice generator (5 layouts, JPEG scans, 6 problems at exact counts, truth JSONL); hand-written GST rules and paise parser with hypothesis tests; LLM extraction pipeline (provider interface, Anthropic provider with structured output, effort and fallbacks, evidence check, cache, rate limit, micro-USD cost, review decision); FastAPI service with `extractor` schema, duplicate-bill unique index, review queue, approve + outbox in one transaction, outbox sender. Decisions 27–31. Tests: 268 Python (14 against a real Postgres), no API key needed. | Answer-key bugs in the generator (J-013); anthropic 2.x uses `httpx2` (J-014). No `ANTHROPIC_API_KEY` on this machine yet: the paid eval (step 6) waits for it and for a spend approval. | Finish step 4: Dockerfile, compose `extractor` service on :8090, end-to-end check. Then step 5 (recon-engine `POST /payables`) and step 6 (eval). |
| 2026-12-08 (3) – 2026-12-09 | Week 4 steps 4–5 and step 6 part 1; week 5 complete (commits `ddf6a91` … this commit). Extractor in compose; `POST/GET /payables`; payables generator, stage 5 payable matching and `payables-eval` (2,297 / 2,301 on three 1,000-payable sets, 0 wrong debits; 72.7% combined at 5× density, J-018); `invoice-eval` built and tested offline; `GET /summary`; React dashboard behind nginx; `scripts/demo.sh` (37 s, 24 s with `--reset`); DOCUMENTATION TODOs filled; Top 5 interview stories; CV bullets. Journal J-015 to J-018. Pushed up to `debc678`; CI green. | No API credentials: the paid invoice-eval run (week 4 DoD) can't start (J-016's error is what the SDK raises). vitest's drive-letter problem on Windows (J-017). | Week 4 DoD: sign in (`ant auth login` or `ANTHROPIC_API_KEY` in `.env`), then the free dry run, the approved $2 pilot, and the full-run estimate for approval |
| 2026-12-09 (2) | Week 4 DoD met with a local model (commit `96354ab` and this session-end commit, not pushed). No API budget (J-019): Ollama provider (`qwen2.5vl:7b`, JSON-schema output, temperature 0, text layer + page images) and a Gemini free-tier provider for synthetic data only, behind the existing interface (decision 38). Full held-out run, 60 invoices: 88.5% of fields, review rate 95%, slip-through 0, p50 113 s, ₹0. Both systematic errors (printed date formats, CGST/SGST filled on inter-state invoices) were caught by review. | Ollama's CUDA 13 runner crashed on this GPU (worked around with `OLLAMA_LLM_LIBRARY=cuda_v12`, §10). The laptop slept for 92 min mid-run; that invoice was re-run. | The build plan is complete. Next: a deterministic date and tax-head normalisation step validated on a new seed, real masked invoices, the README GIF |
| 2026-12-09 (3) – 2026-12-10 | Normalisation step (commit `d2c7ce1`, results `fc78efa`, pushed; CI green). `normalize.py` between the model and the GST rules: dates read day first, a tax head cleared when its label isn't in the PDF text; raw output kept, changes recorded (decision 39, J-020). `invoice-eval reassess`. New seed 2028 first: 87.4% → 96.6% of fields; then the held-out set re-scored once: 88.5% → 99.3%, review 95.0% → 56.7%, slip-through 0. | The report's per-field table read the raw extraction (fixed in one attempt, J-020). | The README demo GIF (recorded by the developer); optionally, ignoring low confidence on unprinted null heads, checked on a new seed |
| 2026-12-12 | Week 5 dashboard follow-up (`f743c88`–`c742e26`, decisions 40–43). Added routed views and review panels, nginx sign-in and actor history, CSV imports, reconciliation job tracking, and sequential invoice uploads. `--no-load` prepares the demo for browser-driven loading. [Daily report 009](daily-reports/009-2026-12-12-dashboard-workflows.md) cross-references the commits and checks. [CI run 50234248283](https://github.com/Rikacious/ledgerloop/actions/runs/50234248283) passed. | nginx returned HTTP `413` for a 1.6 MB settlements file at its default 1 MB limit. `f3496d6` set per-service upload limits and a longer invoice read timeout. | Record the README demo GIF using `--no-load`. Masked real-invoice evaluation remains open. |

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
- **Time spent:** < 15 min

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
- **Time spent:** < 15 min (both bugs below)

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

**Second bug in the same test run: `parse_rupees` accepted `"--5"`**
- **Problem:** the list of inputs that must be rejected caught it:
  ```
  test_parse_rupees_rejects_malformed[--5]
  E       Failed: DID NOT RAISE ValueError
  ```
- **Root cause:** `cleaned.lstrip("+-")` strips *every* leading `+` or `-` character, not one prefix, so `"--5"` parsed as −5.
- **Resolution:** strip exactly one sign (`if cleaned[:1] in ("+", "-"): cleaned = cleaned[1:]`). The Rust `parse_rupees` has the same case in its `rejects_malformed` test. Commit `537422d`.
- **Verification:** the test failed before the fix and passes after it.
- **Lesson:** for a parser, the inputs that must be rejected matter as much as the ones that must parse. `lstrip` takes a set of characters, not a prefix.

### J-003: sqlx 0.9 refused SQL built with format!

- **Date:** 2026-12-07
- **Build-plan week:** 1
- **Component:** ingestion
- **Severity:** minor
- **Time spent:** < 15 min

**Context**
Writing `importer.rs` for the Step 5 import API. Several queries return the same `imports` columns, so the column list was kept in one `const RECORD_COLUMNS: &str` and spliced in with `format!`, so it couldn't drift between queries.

**Problem**
The crate stopped compiling:

```
error[E0277]: dynamic SQL strings should be audited for possible injections
   --> src\importer.rs:251:20
251 |       sqlx::query_as(&format!(
252 | |         "SELECT {RECORD_COLUMNS} FROM imports WHERE kind = $1 AND file_sha256 = $2"
253 | |     ))
    | |_____^ dynamic SQL string
    = help: the trait `sqlx::SqlSafeStr` is not implemented for `&std::string::String`
    = note: prefer literal SQL strings with bind parameters or `QueryBuilder` to add dynamic data to a query.
            To bypass this error, manually audit for potential injection vulnerabilities and wrap with `AssertSqlSafe()`.
    = note: this trait is only implemented for `&'static str`, not all `&str` like the compiler error may suggest
```

**Investigation**
1. sqlx 0.8 took any `&str`. sqlx 0.9 (adopted in [J-001](#j-001-sqlx-cli-refused-to-install-on-rustc-191)) added the `SqlSafeStr` trait. `query`/`query_as` now accept only `&'static str`, or a string wrapped in `AssertSqlSafe`.
2. The interpolated part was a compile-time constant, so there was no actual injection risk. The type system can't see that, though: `format!` produces a runtime `String`.
3. `const` concatenation isn't possible with `&str` constants in stable Rust (`concat!` only accepts literals), so `concat!(RECORD_COLUMNS, …)` with a `const` doesn't work either.

**Root cause**
A deliberate API change in sqlx 0.9: SQL text must be static unless you explicitly assert it's safe. Any SQL built at runtime, even from constants, is rejected.

**Options considered**

| Option | Pros | Cons |
|---|---|---|
| Wrap with `AssertSqlSafe(format!(…))` | Smallest change | Teaches the codebase that the bypass is normal; a later edit could slip real dynamic input into an "asserted" string |
| Repeat the column list literally in each query | Plain static strings | Lists can drift apart; a mismatch only shows up at runtime as a decode error |
| `macro_rules! record_columns` expanding to a string literal, combined with `concat!` | Static `&'static str`, one source of truth, checked at compile time | A macro just for a string is slightly unusual |
| `QueryBuilder` | Designed for dynamic SQL | Overkill for fixed queries; still builds the SQL at runtime |

**Resolution**
Chose the `record_columns!()` macro with `concat!`, so every query stays a `&'static str` and the injection check stays meaningful. No `AssertSqlSafe` anywhere in the code. File: `services/recon-engine/src/importer.rs`. Commit `ff428c9`.

**Verification**
`cargo build`: the E0277 errors are gone. `cargo clippy --all-targets -- -D warnings` is clean, and `cargo test` passes 32/32.

**Lesson / interview takeaway**
sqlx 0.9 makes "SQL text is static, data goes through bind parameters" a compile-time rule. Work with it, using a macro that still yields a literal, rather than turning it off with the escape hatch; otherwise the guarantee is lost for the whole codebase.

**AI assistance**
Claude Code first wrote the `format!` version, then read the compiler note and replaced it with the `concat!` macro instead of using `AssertSqlSafe`.

### J-004: Server import time was longer than curl's end-to-end time

- **Date:** 2026-12-07
- **Build-plan week:** 1
- **Component:** ingestion
- **Severity:** minor
- **Time spent:** < 15 min

**Context**
Week 1 baseline benchmark: the 100k files were imported 3 times into the release API running in Docker. Both the server's `elapsed_ms` and curl's `%{time_total}` on the Windows host were recorded.

**Problem**
In all 6 runs, the time the server measured inside the request was *longer* than the time curl measured for the whole request:

| Run | orders: server / curl | settlements: server / curl |
|---|---|---|
| 1 | 4,866 ms / 4.794 s | 5,501 ms / 5.444 s |
| 2 | 4,694 ms / 4.658 s | 5,371 ms / 5.293 s |
| 3 | 4,708 ms / 4.654 s | 5,493 ms / 5.387 s |

**Investigation**
A part can't take longer than the whole, so the two numbers aren't on the same clock. The server times with `Instant` inside the Docker Desktop VM (WSL2); curl runs on the Windows host. The gap is a steady 1–2% in every run, which points to the clocks running at slightly different rates rather than to random noise. **I did not test this further.**

**Root cause**
Suspected, not confirmed: the guest and host clocks run at different rates.

**Options considered**

| Option | Pros | Cons |
|---|---|---|
| Report server `elapsed_ms` | Excludes network and upload | Its clock is the questionable one |
| Report curl end-to-end time | Host clock; what a user actually waits | Includes upload time over localhost |
| Investigate the VM clock first | Finds the real cause | Not needed for a baseline |

**Resolution**
The curl times are the primary numbers, and the discrepancy is recorded in DOCUMENTATION §13. Commit `84b5179`. Still open: confirm the cause, for example by timing a fixed `sleep` inside the container against the host.

**Verification**
None yet. The cause is unconfirmed.

**Lesson / interview takeaway**
Check measurements for plausibility. When two timers disagree in a way that can't happen, you're comparing two clocks, and you should say so rather than quietly picking one.

### J-005: PowerShell broke git commit messages twice

- **Date:** 2026-12-07
- **Build-plan week:** 0–1
- **Component:** infra
- **Severity:** minor
- **Time spent:** < 15 min

**Problem**
1. A `git commit -m` message containing double quotes was split into separate arguments, so the commit failed:
   ```
   error: pathspec 'stop' did not match any file(s) known to git
   ```
2. Later, a message file written with `Set-Content -Encoding utf8` started with a UTF-8 BOM. The BOM became an invisible first character of commit `0fc4742`'s subject.

**Root cause**
Windows PowerShell 5.1 passes quotes inside native-command arguments through incorrectly, and its `utf8` encoding always writes a BOM.

**Resolution**
Commit messages always go through `git commit -F <file>`, with the file written as UTF-8 *without* a BOM. The commit with the BOM was mine and not yet pushed, so I amended it to `13e8c01`.

**Verification**
`git cat-file -p HEAD`: the first byte of the subject is `0x64` (`d`), not `EF BB BF`.

**Lesson / interview takeaway**
On Windows, don't pass free text to a native command as an argument. Write it to a file, and check the bytes when the output looks wrong.

### J-006: Foreign keys made writing a run's matches 30 times slower

- **Date:** 2026-12-07
- **Build-plan week:** 2
- **Component:** matcher (run storage)
- **Severity:** major (performance)
- **Time spent:** > 1 h

**Context**
First 100k reconciliation run (`POST /recon-runs` on bench-100k, release API in compose). The plan expected the matcher to dominate.

**Problem**
Runs took 6.30–6.99 s end to end. After adding per-phase timing to the run log (runs 4–6):

```
load_ms=239 match_ms=153 write_ms=6869 total_ms=7273
load_ms=219 match_ms=110 write_ms=6226 total_ms=6560
load_ms=226 match_ms=99  write_ms=6223 total_ms=6569
```

Loading 200k rows and matching them takes about 0.35 s; writing the results takes about 6.2 s. The write is almost all `order_settlement_matches` (99,515 rows; there are only 36 batch matches and 1,715 exceptions).

**Investigation**
1. Hypothesis: per-row foreign-key checks. `order_settlement_matches` has three FKs (`run_id`, `order_id`, `settlement_line_id`), so 99,515 rows means ~300k RI trigger calls.
2. `EXPLAIN ANALYZE` of the same insert (in a rolled-back transaction):
   ```
   Trigger for constraint order_settlement_matches_run_id_fkey: time=1936.528 calls=99515
   Trigger for constraint order_settlement_matches_order_id_fkey: time=1997.361 calls=99515
   Trigger for constraint order_settlement_matches_settlement_line_id_fkey: time=1989.816 calls=99515
   Execution Time: 8294.032 ms
   ```
3. First comparison into a **temp** table without FKs: 151 ms. Rejected as unfair: temp tables skip the WAL and use local buffers.
4. Fair comparison: a regular (logged) table created with `LIKE … INCLUDING INDEXES` (same unique indexes, no FKs), versus the real table; 2 runs each, rolled back, `\timing` in psql:

   | Insert of 99,515 rows | Run 1 | Run 2 |
   |---|---|---|
   | without FKs | 257.6 ms | 269.0 ms |
   | with the 3 FKs | 8,111.9 ms | 8,013.1 ms |

**Root cause**
Each FK check is a trigger that looks up the referenced row with `SELECT … FOR KEY SHARE`, once per inserted row per constraint. At ~20 µs per check (≈ 2 s / 99,515 calls), three FKs cost ~6 s for 100k matches. The snapshot-per-run model (decision 13) writes one match row per order on every run, so this cost repeats on every run and grows linearly (≈ 60 s at 1M orders, if it scales linearly; not measured).

**Options considered**

| Option | Pros | Cons |
|---|---|---|
| Keep the FKs | The database guarantees every match points at real rows | ~6 s per 100k matches, on every run |
| Drop the FKs on the per-run match tables (keep UNIQUE constraints) | ~30× faster insert (measured); ids come from the same snapshot the run read, and imported rows are never deleted | Integrity by construction, not enforced; `ON DELETE CASCADE` from runs must be done by the app |
| Don't store per-order matches; store exceptions, batch matches and counts only | Removes ~99% of the write volume | Changes the snapshot model; "which line settled this order" must be recomputed by join |
| Defer to week 3's profiling work | No change now | Week 3's 1M-order benchmark inherits it |

**Resolution**
**Deferred by the developer's choice (2026-12-07):** keep the FKs for now; week 3's profiling and 1M-order benchmark decide between dropping the FKs and not storing per-order matches. Recorded as DOCUMENTATION §14 decision 17; measured numbers are in §13.

**Week 3 (2026-12-08): FKs dropped on `order_settlement_matches`** (decision 23; migrations `20261208160000_checkpoint.sql` and `20261208170000_order_matches_run_fk.sql`). The 1M benchmark made the cost concrete: 89.4 s of a 96.2 s run was the write. It went in two steps:
1. Drop the FKs to orders and settlement lines: 36.2 s (write 30.1 s).
2. `EXPLAIN ANALYZE` then showed the remaining run-id FK at 27.0 s of the 30.7 s insert (995,151 rows; 3.2 s without it), so it went too.

The FKs on `batch_bank_matches` and `exceptions` stay (hundreds to thousands of rows per run).

**Verification**
1M-order run (§13): **96.2 s → 11.9 s** median of 3 (11.1 / 11.9 / 13.1 s); write 89.4 s → 5.2–5.9 s; accuracy unchanged (17,109 / 17,109). Schema test `order_matches_have_no_foreign_keys`. The first run after the change exposed a side effect, recorded as J-012.

**Lesson / interview takeaway**
Measure before guessing: the "expensive" matcher took 0.1 s; the cost was in writing the results, and specifically in referential-integrity checks. Correctness features have a price that only shows up at volume, so make the trade-off on purpose.

**AI assistance**
Claude Code added the phase timings, ran the EXPLAIN ANALYZE and both comparisons, threw out the unfair temp-table result, and listed the options.

### J-007: finished_at recorded when the write started, not when it ended

- **Date:** 2026-12-07
- **Build-plan week:** 2
- **Component:** API
- **Severity:** minor
- **Time spent:** > 1 h

**Problem**
In a 100k run summary, `started_at` and `finished_at` were 135 ms apart, but `elapsed_ms` was 6,711 and curl measured 6.45 s:
```
"started_at":"2026-12-07T13:23:40.199787Z","finished_at":"2026-12-07T13:23:40.334796Z","elapsed_ms":6711
```

**Root cause**
`finished_at = now()` ran inside the write transaction. In Postgres, `now()` is the **start time of the current transaction**, so it recorded when the write began, not when the run finished. The 135 ms was really load-to-write-start.

**Resolution**
`finished_at = clock_timestamp()` (the actual time of the statement) in both the success and failure updates (`src/recon/store.rs`), with a comment explaining why.

**Verification**
Run 6 after the fix: `started_at` 13:26:00.528, `finished_at` 13:26:06.868 (6.34 s apart), consistent with `elapsed_ms` 6,566.

**Lesson / interview takeaway**
`now()` = `transaction_timestamp()` is stable within a transaction (useful for consistency, wrong for measuring durations). Use `clock_timestamp()` for "when did this actually happen".

### J-008: recon-eval crashed printing "₹" on Windows

- **Date:** 2026-12-07
- **Build-plan week:** 2
- **Component:** eval
- **Severity:** minor
- **Time spent:** ~15–30 min

**Context**
First local run of `scripts/eval_smoke.sh` (generate, import, reconcile, score).

**Problem**
Everything up to scoring worked; printing the table crashed:
```
UnicodeEncodeError: 'charmap' codec can't encode character '\u20b9' in position 73: character maps to <undefined>
```

**Investigation**
The pytest tests for the table passed. `capsys` captures output as text without encoding it, so it never touches the console's code page.

**Root cause**
On Windows, Python's stdout uses the console code page (cp1252), which has no "₹".

**Resolution**
`cli.py` calls `sys.stdout.reconfigure(encoding="utf-8")` before printing, with a comment explaining why. Commit `61e6f66`.

**Verification**
Re-scoring the same run printed the full table; CI (Linux) prints the identical table.

**Lesson / interview takeaway**
A test that captures output doesn't test the terminal: any non-ASCII output needs an explicit encoding.

---

### J-009: COPY made imports only 2–5% faster; the time was in an FK check and a collation-aware index

- **Date:** 2026-12-08
- **Build-plan week:** 3
- **Component:** ingestion (`importer.rs`), schema
- **Severity:** major (performance)
- **Time spent:** < 15 min

**Context**
Week 3 step 5 replaced the batched `UNNEST` inserts (decision 9) with `COPY` into a temp staging table followed by `INSERT … SELECT … ON CONFLICT DO NOTHING` (decision 21). The expectation was a clear speed-up for the 100k import.

**Problem**
Same protocol as week 1 (`scripts/bench_import.sh`: release image, dedicated `ledgerloop_bench` database, empty tables before each of 3 runs, curl `time_total`), measured on the same day for both methods:

| 100k file | UNNEST (median of 3) | COPY (median of 3) |
|---|---|---|
| orders (100,100 rows) | 5.84 s (6.12, 5.69, 5.84) | 5.72 s (6.43, 5.72, 5.60) |
| settlements (102,633 rows) | 6.87 s (6.87, 6.52, 7.01) | 6.56 s (6.56, 6.60, 6.42) |

The new parse/write split in the import log showed parsing at 53–140 ms and the write transaction at 5.8–6.7 s. The insert method was never the bottleneck.

Today's UNNEST numbers are also about 25% slower than week 1's recorded 4.66 s and 5.39 s, with the same code path. That's why both methods were measured on the same day rather than against the old baseline.

**Investigation**
1. `EXPLAIN ANALYZE` of the orders `INSERT … SELECT` (in a rolled-back transaction, after `DELETE FROM orders`):
   ```
   Trigger for constraint orders_import_id_fkey: time=2550.898 calls=100000
   Execution Time: 6197.676 ms
   ```
   The FK on `import_id` is one cost (~25 µs per row). **Dead end:** the remaining 3.6 s was inflated, because the `DELETE` in the same transaction left 100k dead entries in the unique index for `ON CONFLICT` to check.
2. A fresh logged copy (`CREATE TABLE o2 (LIKE orders INCLUDING ALL)`, no FK): 3.5–4.2 s. Adding the FK: 6.5–7.7 s, with the trigger at 3.1–3.2 s. So even without the FK the insert took ~35 µs per row, while J-006 measured ~2.6 µs per row for match rows.
3. Building up the table one piece at a time (`EXPLAIN ANALYZE`, 100k rows, one run each):

   | Table | Execution time |
   |---|---|
   | no indexes, no constraints | 425 ms |
   | + primary key (`id`) | 613 ms |
   | + `UNIQUE (order_id)`, database collation `en_US.utf8` | 3,184 ms |
   | the same unique index with `COLLATE "C"` instead | 637 ms |

**Root cause**
Two per-row costs, both inside Postgres and both independent of how the rows arrive:
- **The unique index on a text natural key compares with the database collation** (`en_US.utf8`). Each B-tree comparison goes through locale-aware string collation instead of a byte comparison. Over ~17 comparisons per insert, that is ~2.6 s per 100k rows. The `postgres:16-alpine` image uses musl libc; whether its collation implementation is especially slow wasn't checked.
- **The FK `import_id → imports(id)`** runs a trigger per row (`SELECT … FOR KEY SHARE` on the one `imports` row): 2.5–3.2 s per 100k rows, the same mechanism as J-006.

**Options considered** (for the week 3 checkpoint; nothing changed yet)

| Option | Pros | Cons |
|---|---|---|
| `COLLATE "C"` on the natural-key text columns (`order_id`, `txn_id`, …), or on the whole database | Byte comparison is the right semantics for machine ids, and it was measured ~5× faster for this index | Changes sort order for those columns (irrelevant for ids); needs a migration that rebuilds the indexes |
| Drop the `import_id` FK | Removes ~2.5–3 s per 100k rows | Integrity by construction (the `imports` row is created in the same transaction); same trade-off as J-006 |
| Keep both | Database-enforced integrity, locale-aware text everywhere | ~6 s per 100k rows: about 60 s per 1M-order file if it scales linearly (not measured) |

**Resolution**
COPY stays (decision 21, all import tests pass on it), and the parse/write split is now logged on every import. At the week 3 checkpoint the developer chose `COLLATE "C"` on the id columns (decision 24) and to keep the `import_id` FK.

**Verification**
`COLLATE "C"` made no measurable end-to-end difference: 100k orders 5.73–5.94 s against 5.72 s, and 1M orders 66.7 s against 67.8 s. The diagnosis above was incomplete; J-011 has the follow-up that found the real cost and the fix (decision 25).

**Lesson / interview takeaway**
Profile before optimising. The change that "obviously" mattered (the wire protocol: COPY vs parameter arrays) moved the numbers by 2–5%. The real costs were per-row work inside the database: an FK trigger and locale-aware string comparison in a unique index. Building the table up one index and constraint at a time found that second cost in four queries.

### J-010: A sweep member hid a batch mismatch from the tolerance pass

- **Date:** 2026-12-08
- **Build-plan week:** 3
- **Component:** matcher
- **Severity:** major (correctness: wrong exception kinds and wrong ₹ at stake)
- **Time spent:** > 1 h

**Context**
Week 3 step 6, the accuracy re-run. The planned scenarios (defaults; `--cycles-per-day 3 --sweep-rate 0.2`) scored 100%. A harder one was added on purpose: more no-UTR rows and many more sweeps (`--cycles-per-day 3 --utr-missing-rate 0.3 --sweep-rate 0.5`; 5,000 orders / 60 days, seed 11; 189 batches, 28 sweeps).

**Problem**
```
| batch_mismatch     | 18 | 16 | 16 | 0 | 2 | 100.0% |  88.9% |
| orphan_bank_credit | 19 | 21 | 19 | 2 | 0 |  90.5% | 100.0% |
| all payouts        | 139 | 137 exact | 0 wrong | 2 unmatched |
```
Two injected batch mismatches (`setl_20261123_01`, Δ ₹15.01; `setl_20261208_02`, Δ ₹157.48) came out as a `missing_payout` for the whole batch plus an `orphan_bank_credit` for the whole credit. The ₹ at stake was reported as about ₹25,000 and ₹40,000 each way, instead of ₹15 and ₹157.

**Investigation**
1. Both differences are far inside the tolerance (0.06% and 0.39% against 1%), so pass C should have paired them.
2. Pass C accepts a pair only when the batch has one candidate row *and* the row has one candidate batch (decision 14). The candidates of each credit, from `settlements.csv` and `payouts.csv`:

   | No-UTR credit | Real batch | Second batch within 1% | Who really pays the second batch |
   |---|---|---|---|
   | 2026-11-23, ₹25,395.57 | `setl_20261123_01`, ₹25,380.56 | `setl_20261123_02`, ₹25,650.71 (Δ ₹255.14, limit ₹256.50) | the 11-24 sweep of ₹78,860.24 |
   | 2026-12-08, ₹40,946.76 | `setl_20261208_02`, ₹40,789.28 | `setl_20261208_03`, ₹41,292.64 (Δ ₹345.88, limit ₹412.92) | the 12-08 sweep of ₹1,23,910.03 |

3. Stage 4 ran after pass C. When pass C looked, the sweep members were still unclaimed, so each credit had two candidates and was correctly left alone as ambiguous. Stage 4 then matched the sweeps (exactly) but never revisits single credits.

**Root cause**
Pass order. The approximate pass (C) ran before an exact one (Stage 4), so a batch that exact evidence would have assigned elsewhere still counted as a competing candidate.

**Options considered**

| Option | Pros | Cons |
|---|---|---|
| Run Stage 4 before pass C (A → B → Stage 4 → C) | All exact evidence before any approximate evidence; a one-line move; no new rule | Stage 4 also sees mismatched single credits and their batches; it can only take them on a unique exact sum (a coincidence to the paisa) |
| Keep the order, document the miss | No code change; "ambiguous → report" is still honest | A real batch mismatch is reported as two large false alarms with the wrong ₹ |
| Tie-break pass C by the closest amount | Simple | A guess; breaks decision 14's "never guess" rule |

**Resolution**
Moved the `match_many_to_one` call between pass B and pass C in `match_batches` (`services/recon-engine/src/recon/matcher.rs`). Decision 22; DOCUMENTATION §7.2 and §7.3 updated. New unit test `a_sweep_member_does_not_make_a_short_payment_ambiguous` uses the real amounts from the 11-23 case.

**Verification**
- The new unit test fails on the old order and passes on the new one (checked by swapping the order back temporarily).
- Sweep-heavy eval: 119 / 121 → **121 / 121**, batch_mismatch 16 / 18 → **18 / 18**, orphans 21 raised → **19**, groupings 137 / 139 → **139 / 139**.
- Defaults (96 / 96) and `--cycles-per-day 3 --sweep-rate 0.2` (121 / 121, groupings 183 / 183) are unchanged. 93 Rust tests pass.

**Lesson / interview takeaway**
"Unambiguous from both sides" depends on what's still in the pool. When passes have different strengths of evidence, run them strongest first, so weaker passes only see what stronger ones couldn't explain. The bug only appeared when the eval was deliberately made harder than the plan asked: a 100% score on the planned scenarios had hidden it.

**AI assistance**
Claude Code found the two competing candidates from the CSVs and proposed the three options. The developer chose to reorder the passes.

### J-011: COLLATE "C" changed nothing end to end; ON CONFLICT was the real cost

- **Date:** 2026-12-08
- **Build-plan week:** 3
- **Component:** ingestion (`importer.rs`), schema
- **Severity:** major (performance)
- **Time spent:** > 1 h

**Context**
The week 3 checkpoint applied J-009's preferred fix: `COLLATE "C"` on the natural-key columns (decision 24), with the `import_id` FK kept. J-009 had measured the unique index at 3,184 ms with `en_US.utf8` against 637 ms with `"C"` per 100k rows, so a gain of about 2.5 s was expected.

**Problem**
None appeared. `scripts/bench_import.sh` at 100k gave orders 5.79 / 5.73 / 5.94 s, against 5.72 s before. The 1M import took 66,743 ms server-side (`elapsed_ms`), against 67,821 ms before. sqlx's slow-statement log showed the settlements `INSERT … SELECT` at `elapsed=71.058712348s` of a 74.7 s write, so the time was in that one statement.

**Investigation**
1. **The importer's exact statement**, by `EXPLAIN (ANALYZE, BUFFERS)`, 100k orders from a temp staging table into an emptied `orders` (rolled back): insert node 3,582 ms, FK trigger 361 ms, `Buffers: shared hit=903453` (about 9 page hits per row).
2. **One clause at a time**, same data, 2 runs each:

   | Variant | Execution time |
   |---|---|
   | `ORDER BY ord` + `ON CONFLICT (order_id) DO NOTHING` (the importer) | 3,800 / 3,675 ms |
   | `ON CONFLICT` only | 3,846 / 3,508 ms |
   | `ORDER BY ord` only | 1,093 / 973 ms |
   | neither | 857 / 838 ms |

   `ON CONFLICT` alone added ~2.7 s per 100k rows. With `ON CONFLICT`, Postgres inserts each row speculatively: it checks the arbiter index, inserts the heap tuple with a speculative token, inserts the index entry, then confirms the tuple. That is extra work and an extra lock per row.
3. **Dead end: the staging column's collation.** The staging `order_id` used the default collation while the index used `"C"`. A staging column declared `COLLATE "C"` gave 3,734 / 3,704 ms, so collation was not the cause.
4. **The alternative**, an anti-join (`SELECT DISTINCT ON (order_id) … WHERE NOT EXISTS (…) ORDER BY ord`): 1,222 / 1,139 ms on an empty table. When all 100k rows already exist (a re-import of an overlapping file), it took 245 ms against `ON CONFLICT`'s 2,690 ms.
5. **At 1M orders** (FK still on): `ON CONFLICT` 59,260 ms (FK trigger 29,257 ms); anti-join 32,578 ms (FK trigger 25,779 ms).
6. **Dead end: buffer cache.** The 1M table (180 MB) is bigger than `shared_buffers` (128 MB). With `shared_buffers=1GB` (temporary compose override): `ON CONFLICT` 56,341 ms (FK 27,355 ms) and anti-join 32,021 ms. No real change.
7. **The FK trigger's cost per row:** 2.9 s at 100k, 7.2 s at 250k, 14.3 s at 500k, 25.8–29.3 s at 1M. That is linear, about 26–29 µs per row, as J-009 found.
   - **Unexplained:** in the first 8 runs of this investigation (steps 1–3), the trigger took only 350–410 ms per 100k. Later the same queries on freshly imported 100k data gave 2.7–3.1 s, with both 128 MB and 1 GB `shared_buffers`, and with a fresh `imports` row.
   - The 0.36 s readings never came back, and the cause wasn't found. Only the reproducible numbers are used.

**Root cause**
At this scale the import's cost is per-row work that is independent of the collation:
- the speculative insertion behind `ON CONFLICT DO NOTHING`: ~2.5–3 s per 100k rows, ~25–30 s per 1M;
- the `import_id` FK trigger: ~26–29 µs per row.

J-009's build-up measured plain `INSERT`s, so it saw the collation cost but not the `ON CONFLICT` cost.

**Options considered**

| Option | Pros | Cons |
|---|---|---|
| Anti-join (`DISTINCT ON` + `NOT EXISTS`) under a per-kind `pg_advisory_xact_lock` | Measured −45% on the 1M imports; much cheaper on overlapping re-imports; same counts and first-occurrence-wins | Imports of one kind run one at a time; correctness now depends on the lock, so it needs a concurrency test |
| Keep `ON CONFLICT` | Race-free under any concurrency, no lock | ~3 s per 100k rows |
| Also drop the `import_id` FK | A further ~26 s per 1M rows | Loses a database-enforced guarantee; declined by the developer |

**Resolution**
Decision 25: `importer.rs` takes `pg_advisory_xact_lock(<namespace>, <kind>)` after claiming the file and deduplicates with the anti-join; `ImportKind::lock_key` gives the kind number. `COLLATE "C"` stays for correctness (decision 24). The `import_id` FK stays.

**Verification**
- New test `concurrent_overlapping_imports_both_succeed` (two overlapping order files uploaded at the same time). With the lock replaced by a no-op it failed 3 of 5 runs (duplicate key); with the lock it passed 5 of 5. All 96 Rust tests pass, including the week 1 idempotency and overlap tests, unchanged.
- 100k, `bench_import.sh`, 3 runs: orders 5.72 → **3.29 s** median, settlements 6.56 → **4.15 s**.
- 1M, server `elapsed_ms`: orders 66.7 → **39.0 s**, settlements 76.3 → **42.1 s** (before any week 3 schema change: 67.8 / 77.9 s).

**Lesson / interview takeaway**
Measure the statement you actually run, not a simplified version of it. J-009 took the table apart index by index with plain `INSERT`s and found a real cost (collation). But the importer's `ON CONFLICT` hid a bigger one, and the fix based on J-009 alone moved nothing. Also: when a number won't reproduce (the 0.36 s trigger), say so instead of building on it.

**AI assistance**
Claude Code ran the clause-by-clause comparison, the buffer-cache test and the size sweep. It proposed the anti-join plus lock. The developer chose it and kept the `import_id` FK.

### J-012: A dropped foreign key also dropped the cascade the bench reset relied on

- **Date:** 2026-12-08
- **Build-plan week:** 3
- **Component:** matcher (run storage), scripts
- **Severity:** minor (test tooling; production never deletes runs)
- **Time spent:** > 1 h

**Context**
First 1M benchmark after decision 23 removed every FK from `order_settlement_matches`. The benchmark resets the database with `TRUNCATE imports, …, recon_runs, jobs, … RESTART IDENTITY CASCADE`.

**Problem**
The job's first attempt failed:
```
job attempt failed; will retry job_id=1 attempt=1 error=database error: error returned from database:
duplicate key value violates unique constraint "order_settlement_matches_run_order_key"
```
Attempt 2 succeeded as run 2. That attempt's peak memory (1,304,416 kB) was the high-water mark of a process that had already done one whole attempt, so it was discarded.

**Investigation**
`TRUNCATE … CASCADE` follows foreign keys. With them gone, `order_settlement_matches` was no longer truncated. `RESTART IDENTITY` reset `recon_runs` to id 1, and the new run 1 collided with the old run 1's rows.

**Root cause**
Dropping an FK removes the cascade as well as the check. Any code that relied on the cascade has to delete the rows itself.

**Resolution**
- `scripts/bench_import.sh` and the benchmark scripts now name `order_settlement_matches` in their `TRUNCATE`.
- DOCUMENTATION §6 and §16 say that resets must name the table.
- The app never deletes runs, and run ids are never reused outside a reset, so no production path is affected.

**Verification**
Three clean 1M runs afterwards, each `attempts: 1` (11.1 / 11.9 / 13.1 s).

**Lesson / interview takeaway**
"Integrity by construction" has to cover every writer and every deleter, test scripts included. The job queue's retry also turned a crash into a slower success, which is what it is for, but it hid the cause behind a successful job. Read the attempt count, not just the final status.

### J-013: The invoice generator's answer key had invoices with two problems

- **Date:** 2026-12-08
- **Build-plan week:** 4
- **Component:** datagen
- **Severity:** major (a wrong answer key would make every extractor score wrong)
- **Time spent:** 15–30 min

**Context**
Building `datagen-invoices`: GST invoices with exactly `--per-problem` of each of 6 injected rule violations, at most one per invoice, so each review flag has one cause. The test checks every invoice with an independent checker (`_broken_rules` in `tools/datagen/tests/test_invoices.py`).

**Problem**
The first test run failed three ways, one after another:
- `AssertionError: assert 50 <= 49`: a clean invoice's round off was +0.50, outside the range my docstring claimed (−0.50 … +0.49). The docstring was wrong, not the code: half-up rounding sends .50 up, so the range is −0.49 … +0.50.
- `assert {'duplicate_i...ng_tax_split'} == {'duplicate_invoice'}` (invoice_003): a duplicate also charged CGST + SGST on an inter-state supply. `assert (169978567 % 100) == 0`: a `line_sum_mismatch` grand total was no longer whole rupees.
- After those fixes, `assert set() == {'duplicate_invoice'}` (invoice_010): an invoice labelled duplicate whose bill key appeared nowhere earlier.

**Investigation**
- Duplicate + wrong split: `_inject` copied the source's supplier and *then* compared `source.inter_state != inv.inter_state`. That compared the invoice with its own new supplier, so it was always equal, and the lines were never regenerated.
- Whole rupees: the mismatch delta was random paise (`randrange(1_000, 500_000)`), added to both the taxable total and the grand total.
- invoice_010: printing every invoice with number `000003` showed only one. Problems were assigned one at a time, and the second duplicate picked as its *target* the invoice the first duplicate had copied, rewriting its number.

**Root cause**
Order-dependent injection. Each problem was applied as it was assigned, so later choices could change invoices that earlier ones depended on. Two smaller slips came with it: a check made after the state it was meant to inspect had changed, and paise-level noise on a total that must be whole rupees.

**Options considered**

| Option | Pros | Cons |
|---|---|---|
| Choose all problem invoices first, then inject; duplicates copy only invoices outside that set; invoice 0 never chosen | No injection can touch another's source; every duplicate always has a clean source | Needs `count ≥ 6 × per_problem + 1` (now an explicit error) |
| Keep sequential injection and exclude "sources" from later picks | Small change | Easy to break again; the order still matters |
| Let the checker tolerate extra problems | — | Defeats the point: one flag per cause |

**Resolution**
- Problem invoices are chosen up front.
- The supply type is captured before the supplier changes.
- The delta is whole rupees (`randrange(10, 5_000) * 100`).
- The docstring states the round-off range correctly.
- Asking for more problems than `count − 1` invoices can hold is an error. Before, `count=18, per_problem=3` silently dropped one, which the seed sweep exposed.

Commit `5bb818a`.

**Verification**
- A sweep of 300 seeds × 2 configurations (600 datasets) found 0 invoices whose checked problems differ from their labels.
- `test_flags_are_exact_for_any_seed` keeps 40 seeds, including the tightest configuration (every invoice but the first carries a problem), in the suite.
- The extractor's GST rules then reproduced exactly the injected flags on 5 seeds × 50 invoices (`test_generated_invoices_get_exactly_their_injected_flags`).

**Lesson / interview takeaway**
An answer key needs its own tests, written independently of the generator. Here an independent checker over many seeds found three bugs in minutes that would otherwise have shown up later as "extractor errors". Make the selection step pure and complete before any mutation, so mutations can't interact.

**AI assistance**
Claude Code wrote the generator and the checker, and the checker caught Claude's own bugs. The developer chose to record it.

### J-014: anthropic 2.x is built on httpx2, not httpx

- **Date:** 2026-12-08
- **Build-plan week:** 4
- **Component:** extractor
- **Severity:** minor
- **Time spent:** 15–30 min

**Context**
Testing how `AnthropicProvider` maps API errors (400/401/404/429/500, connection) to `ProviderError` kinds. The test builds the SDK's exception objects, which need an HTTP request/response.

**Problem**
```
ImportError while importing test module '...\tests\test_extract.py'.
E   ModuleNotFoundError: No module named 'httpx'
```
I had assumed the SDK depends on `httpx`, as 0.x versions did.

**Investigation**
- `uv pip list` showed `anthropic 2.18.0` and `httpx2 2.18.1`, with no `httpx`.
- `uv.lock` lists anthropic's dependencies as `anyio, docstring-parser, httpx2, jiter, …`.
- `anthropic/_exceptions.py` does `import httpx2`, and `APIConnectionError(*, request: httpx2.Request)`.

**Root cause**
The SDK's 2.x line ships its own HTTP client package, `httpx2`. Anything that constructs SDK exception objects has to use its types.

**Options considered**

| Option | Pros | Cons |
|---|---|---|
| Build the test errors with `httpx2` | Exactly the SDK's own types | The tests import a transitive dependency |
| Add `httpx` and hope the SDK accepts its objects | — | Different classes; wrong |
| Mock the exceptions | No HTTP types at all | The `except` clauses wouldn't be exercised with real classes |

**Resolution**
The tests import `httpx2`, with a comment saying why. The service's own HTTP (the outbox sender, the test client) uses plain `httpx`, added as an explicit dependency in step 4. Commit `2410632`.

**Verification**
The 6 error-mapping cases pass with real SDK exception classes. 25 extraction tests pass.

**Lesson / interview takeaway**
Check the installed SDK, not memory. The same rule made me inspect `beta.messages.create`'s signature (`betas`, `fallbacks`, `output_config`) and the `usage.iterations` types before writing the provider.

**AI assistance**
Claude Code's assumption from older SDK versions; the fix came from reading the installed package.

---

### J-015: The outbox would have dropped every approved payable on a 404

- **Date:** 2026-12-08
- **Build-plan week:** 4
- **Component:** extractor
- **Severity:** major (silent data loss, caught before it shipped)
- **Time spent:** < 15 min

**Context**
Week 4 step 4: the first end-to-end check of the extractor in compose. An approved invoice writes an outbox row in the same transaction; a sender loop then delivers it to recon-engine's `POST /payables`. recon-engine had no `POST /payables` yet (that was step 5).

**Problem**
Every delivery got `404 Not Found`. The sender treated any 4xx as permanent, so it would have marked each approved payable `failed` for good. Nothing would retry it once the endpoint existed: the approval would be lost silently.

**Investigation**
- Read the sender's status handling: `4xx → failed`, `5xx / connection → retry`.
- Asked which 4xx actually mean "this request can never succeed": 400 (malformed), 409 (a different payable already holds the bill key) and 422 (invalid). A 404 means the receiver isn't there *yet*, which is also what an older recon-engine returns during a rolling deploy. 401 and 429 are transient too.

**Root cause**
"4xx = client error = don't retry" is a rule of thumb for a client sending a fixed request to a stable API. Between two services deployed independently, a 404 is a deployment state, not a verdict on the request.

**Options considered**

| Option | Pros | Cons |
|---|---|---|
| An allow-list of permanent statuses (400, 409, 422); retry everything else | A new or unexpected status errs on the safe side (retry) | A truly broken request retries until the attempt cap |
| A deny-list of retryable 4xx (404, 401, 429) | Fails fast on unknown 4xx | Any status not foreseen drops a payable |
| Retry everything forever | Never loses a payable | A 409 conflict would retry forever and hide a real problem |

**Resolution**
`PERMANENT = frozenset({400, 409, 422})` in `outbox.py`; everything else retries with equal-jitter backoff. Commit `ddf6a91`. New test `test_outbox_retries_404_but_gives_up_on_409`.

**Verification**
In compose, the waiting row kept retrying the 404, survived an extractor restart (attempt 4 before, attempt 5 after), and was delivered with a `201` on attempt 10 once step 5's endpoint existed. recon-engine stored exactly one payable for it.

**Lesson / interview takeaway**
In an outbox, the failure classification is the design: list the statuses that are *permanently* wrong and retry the rest. Run the end-to-end check before the receiving side exists; that's exactly when this shows up.

**AI assistance**
Claude Code wrote the original 4xx rule and found it in the compose check it ran.

### J-016: A missing API key gave a bare HTTP 500

- **Date:** 2026-12-08
- **Build-plan week:** 4
- **Component:** extractor
- **Severity:** minor
- **Time spent:** < 15 min

**Context**
The same compose check (J-015), first with no `ANTHROPIC_API_KEY` set. `AnthropicProvider` maps SDK errors to `ProviderError` kinds (`config`, `unavailable`, …), which the API turns into clear 4xx/5xx responses.

**Problem**
Uploading an invoice returned `500 Internal Server Error` with no body, and the log showed an unhandled exception. Reproduced offline today with the installed SDK:
```
TypeError: "Could not resolve authentication method. Expected one of api_key, auth_token, or credentials to be set. Or for the `Authorization` header to be explicitly omitted"
```

**Investigation**
- The provider caught `anthropic.APIConnectionError`, `anthropic.APIStatusError` and `anthropic.AnthropicError`.
- anthropic 2.18 resolves credentials lazily, when the request is built, and raises a plain `TypeError`, which isn't an `AnthropicError`, so it escaped every handler.

**Root cause**
An assumption that the SDK reports all its failures through its own exception hierarchy.

**Options considered**

| Option | Pros | Cons |
|---|---|---|
| Catch `TypeError` whose message mentions "authentication method" and map it to `config` | Precise; any other `TypeError` (a real bug) still propagates | Depends on the message text |
| Check for credentials at startup | Fails early | The SDK has several credential sources (key, token, `ant auth login` profile); re-implementing its lookup would drift |
| Catch every `TypeError` | Simple | Hides programming errors |

**Resolution**
The first option, with a comment explaining it (`anthropic_provider.py`). The upload now returns `502` with `no API credentials: set ANTHROPIC_API_KEY or run ant auth login`. Commit `ddf6a91`, new test `test_missing_credentials_is_a_config_error`.

**Verification**
The new test passes with a real SDK client and no credentials.

**Lesson / interview takeaway**
Test the unconfigured path end to end. A library's error hierarchy isn't a promise that all its failures use it.

**AI assistance**
Claude Code found it in the compose check; the fix keeps the narrow match so real bugs still surface.

### J-017: vitest failed every suite from a lowercase drive path

- **Date:** 2026-12-09
- **Build-plan week:** 5
- **Component:** web
- **Severity:** minor
- **Time spent:** < 15 min

**Context**
The first `npx vitest run` of the new dashboard's money tests, from Git Bash in `c:\ledgerloop\web` (VS Code opens the workspace with a lowercase drive letter).

**Problem**
```
FAIL  src/money.test.ts [ src/money.test.ts ]
TypeError: Cannot read properties of undefined (reading 'config')
 ❯ src/money.test.ts:4:1
```
No test ran. The error points at the first `describe`, as if the test runner wasn't initialised.

**Investigation**
- `npm ls` showed one copy each of vitest 5.1.2 and vite 8.4.2, so not a duplicate install.
- vitest's banner printed the root as `C:/ledgerloop/web` (uppercase), while the shell's directory was `c:\ledgerloop\web`.
- The same command from PowerShell in `C:\ledgerloop\web` ran all 13 tests.

**Root cause**
Not confirmed. The likely cause is that the two spellings of the path load vitest's runner module twice, so `describe` talks to an instance that was never set up. The evidence is only that the drive letter's case is the one difference between failing and passing.

**Resolution**
Run vitest from the uppercase path. CI (Linux) is unaffected. Documented in DOCUMENTATION §10.

**Verification**
13 / 13 tests pass from `C:\ledgerloop\web`; the CI job `web` runs them on Linux.

**Lesson / interview takeaway**
When a test framework fails before any test runs, suspect the environment before the code. Compare the paths the tool prints with the ones you gave it.

**AI assistance**
Claude Code spotted the case difference in the banner and confirmed it with one re-run.

### J-018: At 5× invoice density, combined payments stopped matching

- **Date:** 2026-12-08
- **Build-plan week:** 5
- **Component:** matcher
- **Severity:** moderate (a scale limit; fails safe)
- **Time spent:** 15–30 min

**Context**
Week 5 step 5: measuring payable matching with `payables-eval`. Three 1,000-payable sets scored 2,297 / 2,301. A stress set was added: 5,000 payables, about 5 invoices per supplier per day over 90 days, five times the default density.

**Problem**
Combined payments (one debit paying several invoices) fell to **435 / 598 (72.7%)**. The 163 unmatched payables then caused **17 false `overdue_payable`** and **54 false `unexplained_debit`** exceptions. The reference, amount and TDS rules stayed at 100% (1,659 / 874 / 690), and no payable was matched to a wrong debit.

**Investigation**
- Split the misses by cause: **69** combined debits had more than 30 open payables of their supplier inside the 120-day window, so the subset search was skipped (the cap); **9** more had more than one subset summing to the debit (ambiguous).
- The false exceptions are knock-on effects of those 78 debits: the unpaid members age past 45 days (overdue), and the debits themselves are unexplained.

**Root cause**
The combined rule searches every open payable of the supplier. Its cost (meet-in-the-middle, 2^(n/2) per side) is why it's capped at 30, and with many invoices the candidate set both exceeds the cap and admits more coincidental sums.

**Options considered**

| Option | Pros | Cons |
|---|---|---|
| Raise the cap (say to 40) | Small change | Each extra 2 candidates doubles the work; ambiguity grows with n anyway |
| Narrow candidates to invoices dated shortly before the debit | Smaller n, fewer coincidences | A new parameter to tune; misses late payments of old bills |
| Use remittance advice (the supplier's list of invoices paid) | Exact | Needs a new input the project doesn't have |
| Leave it and document | No risk of wrong matches | Reviewers see more exceptions at high density |

**Resolution**
Not changed in code. It **fails safe**: more exceptions for a person, never a payment booked against the wrong invoice. Documented with the measurements in DOCUMENTATION §13 and §16, which name narrowing and remittance advice as the fixes.

**Verification**
The numbers come from `payables-eval` on the stress set (seed 7, ×5 density; M1, 2026-12-08; DOCUMENTATION §13).

**Lesson / interview takeaway**
Build a test set designed to break the algorithm, not just to confirm it. An exact search with a cap degrades by refusing to answer, which is the right failure mode for money.

**AI assistance**
Claude Code built the stress set and split the misses by cause. The fix is left open (§16): narrowing the candidates is the developer's call once there is real data to tune it on.

### J-019: No API budget: the extraction eval moved to a local model

- **Date:** 2026-12-09
- **Build-plan week:** 4
- **Component:** extractor
- **Severity:** major (blocked the week 4 Definition of Done)
- **Time spent:** 30–60 min

**Context**
Week 4's Definition of Done is an accuracy report for invoice extraction: field accuracy, % sent to review, cost and latency per invoice. The plan (§12.5) was a paid Claude run: a free token-count dry run, a $2 pilot, then the full set after a spend approval.

**Problem**
The developer can't pay for any API. With no credentials, `invoice-eval run` stops at the first call with a `config` error (the missing-key path of J-016), so the report could not be produced at all.

**Investigation**
- The pipeline only talks to the model through the `Provider` interface (decision 28). Validation, the evidence check, the review decision, cost accounting and `invoice-eval` itself don't know which model they call. So the question was only which free model to put behind it.
- Ollama's API reference: `POST /api/chat` takes a JSON schema in `format` and constrains decoding to it, but it takes images, not PDFs.
- Gemini's free tier: its terms say prompts may be used to improve Google's products. Fine for synthetic invoices, not for real ones.
- The GPU has 6 GB. `qwen2.5vl:7b` (5.7 GB at Q4_K_M) doesn't fit with a 16k context, so Ollama put about half on the CPU.
- A 2-invoice smoke test: 78 / 80 fields. Both misses were the invoice date returned as printed (`02/11/2026`), and the pipeline sent both to review.

**Root cause**
A budget constraint, not a bug: the measurement plan assumed a paid API.

**Options considered**

| Option | Pros | Cons |
|---|---|---|
| Wait for credits | Measures the model the service defaults to | Week 4's DoD blocked indefinitely |
| Local model through Ollama (`qwen2.5vl:7b`) | ₹0; no key; invoices never leave the machine | Much smaller model; ~2 min per invoice on this laptop |
| Gemini free tier | A larger model, ₹0 | Prompts may be used by Google: synthetic data only; rate limits |
| The existing fake provider | Free, already built | Reads the answer key: measures nothing |

**Resolution**
Ollama for the measurement, with Gemini built but not run (it needs a free key). Decision 38, commit `96354ab`:
- `OllamaProvider`: the same system prompt and JSON schema, temperature 0, seed 0; a PDF goes as its text layer plus each page as a PNG (pypdfium2).
- `GeminiProvider` (google-genai), free tier only; `invoice-eval` refuses the paid tier.
- `make_provider` chooses from `LLM_PROVIDER`; `ollama/` and `gemini-free/` models cost 0.
- No change to the pipeline, the rules, the review decision or the scorer. The prompt was not tuned on the held-out set after the smoke test showed the date problem.

**Verification**
The full held-out set (seed 2027, 60 invoices; M1; DOCUMENTATION §13):
- **88.5%** of fields (4,575 / 5,172); key fields 80.7%;
- review rate 95.0%, recall 100%, **slip-through 0**;
- p50 113.1 s, p95 400.4 s per invoice; **₹0**; 0 refused, truncated or invalid.

Two systematic errors account for most misses:
- all 44 wrong dates are the right date in its printed format;
- on inter-state invoices the model filled CGST and SGST, which aren't printed, 245 lines with the IGST amount.

The review rules caught both.

**Lesson / interview takeaway**
Putting the LLM behind an interface turned a budget problem into a one-file addition. And the review layer is what made a weaker model safe: 11.5% of its fields were wrong, but no wrong invoice was marked ready to approve.

**AI assistance**
Claude Code checked Ollama's and Gemini's APIs against their docs and SDK, built both providers and ran the eval. The developer chose the model and the PDF input mode, and asked for Gemini as well.

### J-020: The local model's two systematic slips sent 95% of invoices to review

- **Date:** 2026-12-09
- **Build-plan week:** 4 (follow-up)
- **Component:** extractor, invoice-eval
- **Severity:** moderate (safe, but the extractor automated almost nothing)
- **Time spent:** 1–2 h (including the 69-minute dev run)

**Context**
The held-out run in J-019 met week 4's Definition of Done: 88.5% of fields, slip-through 0. But 95.0% of invoices went to review, so a person would still have checked almost every invoice.

**Problem**
Most misses came from two systematic errors, not random ones:
- all 44 wrong dates were the right date in its printed format (`02/11/2026` instead of `2026-11-02`);
- on inter-state invoices the model filled CGST and SGST, whose labels aren't printed, with the IGST amount: 245 lines.

**Investigation**
- The generator's layouts print only the tax heads an invoice charges, so an inter-state PDF has no `CGST` or `SGST` label anywhere in its text layer.
- The generator's `wrong_tax_split` problem prints CGST and SGST on an inter-state supply. Any fix must still let `tax_heads` fail on those.
- The prompt already says "never correct a value", so the fix couldn't be "let the model guess better".

**Root cause**
A small model's systematic slips. The review rules caught every one, but those catches were most of the review queue.

**Options considered**

| Option | Pros | Cons |
|---|---|---|
| Change the prompt | No new code | Model-specific; each try needs a new 1–2 hour run; can't be tested offline |
| Clear CGST/SGST when CGST = SGST = IGST on a line (a pattern check) | Works on scans too | Rewrites amounts from arithmetic alone; could hide a real double charge |
| **Clear a head whose label isn't in the PDF text (a label check), chosen** | Can't hide `wrong_tax_split`, because the supplier printed those labels | Does nothing for scans |
| Read dates day first only when unambiguous (a day above 12, or a month name) | Never misreads a date | About 40% of dates (days 1–12) would still go to review |
| **Read dates day first, strictly, chosen** | The Indian convention; testable with every generator layout | Wrong for a supplier who prints month first, which the generator never does |

**Resolution**
`normalize.py` runs between the model and the GST rules (decision 39, commit `d2c7ce1`):
- The model's raw output is kept unchanged (it is also the cache). The normalised copy becomes the invoice's `fields`, and every change goes into the `uploaded` or `corrected` event.
- Fields a reviewer corrected are never touched.
- `invoice-eval reassess` re-runs everything after the model call on saved extractions, so the held-out set could be re-scored without a model call.

Dead end: the first re-score still showed `invoice_date` at 0%. `invoice-eval`'s report built its per-field table from the raw `extraction` in a second place, apart from `score`. The fix was one shared `scored_extraction` helper that both paths use, plus a test that `reassess` reproduces a run.

**Verification**
The step was written from the held-out errors, so it was checked on a new seed before the held-out set was touched again (DOCUMENTATION §13, M1):
- **New seed 2028** (30 invoices, a new Ollama run): field accuracy 87.4% → **96.6%**, PDFs 87.8% → **100%**, slip-through 0.
- **Held-out set, re-scored once:** fields 88.5% → **99.3%**, key fields 80.7% → 98.8%, review 95.0% → **56.7%**, slip-through 0 → 0.
- 8 new tests in `test_normalize.py`, including `wrong_tax_split` still failing `tax_heads`; 328 Python tests pass.

**Lesson / interview takeaway**
Fix a model's systematic slips in deterministic code that is testable offline and applies to every provider, and keep the raw output so the fix is auditable. Validate on data you haven't looked at, then touch the held-out set once.

**AI assistance**
Claude Code analysed the errors, proposed the options, built the step and ran both evaluations. The developer chose the label check and strict day-first dates.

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
- **What I'd do differently:** nothing significant; the setup went as planned.

### Week 1 review (2026-12-07)
- **Planned:** three input formats; `tools/datagen` with anomalies and `ground_truth.csv`; schema and migrations with money in `BIGINT` paise; an idempotent import endpoint; malformed rows reported; baseline import speed.
- **Done:** everything planned, in 6 steps (commits `537422d` … `84b5179`).
  - datagen: clean data, then 7 anomaly types at exact counts, with ground truth and malformed copies of rows.
  - Schema: a typed table per source, with natural keys.
  - Float-free parsers, `POST /imports` and `GET /imports/{id}`.

  DoD met, on 100k orders (seed 42, 30 days), 2026-12-07:
  - all 3 files imported: 100,000 orders, 102,530 settlement lines, 48 bank rows;
  - re-importing them creates **0 new rows** (`duplicate_file: true`);
  - **203 / 203** malformed rows are reported, with line numbers identical to `malformed.csv`;
  - CI [run 47798182355](https://github.com/Rikacious/ledgerloop/actions/runs/47798182355) is green.
- **Slipped (and why):** nothing.
- **Metrics snapshot:**
  - import throughput (median of 3, end to end): orders 21,490 rows/s, settlements 19,050 rows/s;
  - 100k dataset generated in 1.9 s;
  - tests: 32 Rust, 51 Python.
- **Biggest problem this week:** [J-002](#j-002-refund-only-batches-at-the-end-of-the-window-had-no-bank-row). An invariant test exposed refund-only batches with no bank row, which would have shown up as false exceptions in Week 2.
- **Not done / carried over:**
  - the cause of the server-vs-curl clock gap is unconfirmed ([J-004](#j-004-server-import-time-was-longer-than-curls-end-to-end-time));
  - there are only ~36 settlement batches at 100k/30 days, so `batch_mismatch` (3) and `orphan_bank_credit` (4) have very few samples for Week 2 scoring.
- **What I'd do differently:** nothing significant.

### Week 2 review (2026-12-07)
- **Planned:** stage 1 (orders ↔ settlements), stage 2 (batches ↔ bank, UTR then amount + date window), stage 3 (fee check, written rounding rule), exceptions with kind, severity and ₹ delta, and an eval script printing precision/recall per anomaly type.
- **Done:** everything planned, in 5 steps (commits `f4c9526` … `b3216f7`):
  - matching schema: runs, per-run match tables, exceptions with stable keys;
  - a pure Rust matcher, with unit tests, proptests and a fixture test reproducing `ground_truth.csv`;
  - the runs API with keyset-paged exceptions;
  - `tools/eval` (`recon-eval`);
  - the CI `eval` job.

  DoD met: CI [run 47840387246](https://github.com/Rikacious/ledgerloop/actions/runs/47840387246) is green, and the eval job prints the precision/recall table for 5,000 synthetic orders (96 / 96 found, 0 false positives).
- **Slipped (and why):** nothing from the plan. The write-cost fix ([J-006](#j-006-foreign-keys-made-writing-a-runs-matches-30-times-slower)) was deliberately deferred to week 3 (decision 17).
- **Metrics snapshot** (M1, 2026-12-07):
  - accuracy: 96 / 96 (small), 96 / 96 with half the UTRs missing, 1,715 / 1,715 on 100k in 6 runs; 0 false positives; ₹ exact everywhere;
  - 100k run: 6.31 s median (load ~0.23 s, match ~0.1 s, write ~6.2 s);
  - match insert of 99,515 rows: 8.0–8.1 s with FKs vs 0.26–0.27 s without;
  - tests: 61 Rust, 60 Python.
- **Biggest problem this week:** [J-006](#j-006-foreign-keys-made-writing-a-runs-matches-30-times-slower). The matcher was fast; writing its results was not, because of per-row FK checks.
- **Not done / carried over:**
  - the FK write cost (decide in week 3, with the 1M benchmark);
  - harder accuracy cases: several batches per day, many-to-one (week 3);
  - the `order_ref` fallback is covered only by unit tests (generated data always has matching `payment_id`s).
- **What I'd do differently:** time each phase of a run from the first version, so the write cost shows up immediately.


### Week 3 review (2026-12-08)
- **Planned:** Stage 4 many-to-one matching (day totals, then a capped meet-in-the-middle subset-sum); a job runner (`SKIP LOCKED`, leases, retries with backoff) running reconciliations; REST endpoints for jobs, matches, exceptions (status and notes) and a daily report; performance (`COPY`, indexes, matcher batching, a 1M-order benchmark).
- **Done:** everything except matcher batching, which was declined on measurement (decision 26). 9 commits (`d2d73f9` … `9d6f052`):
  - the generator gained payout cycles, sweeps and the `payouts.csv` answer key;
  - Stage 4 (decision 18) and the pass reorder (decision 22);
  - jobs with leases, heartbeats, a fencing token and crash recovery (decision 19);
  - the exception workflow keyed by `exception_key` (decision 20);
  - `COPY` import (decision 21), then the anti-join under a lock (decision 25);
  - FKs dropped on `order_settlement_matches` (decision 23); `COLLATE "C"` (decision 24).

  DoD met (DOCUMENTATION §13):
  - **the 1M benchmark:** M1 (Ryzen 7 7840HS, 15.3 GB, Docker Desktop WSL2), release image, 2 workers;
    - imports: orders 39.0 s (25,700 rows/s), settlements 42.1 s (24,400 rows/s);
    - reconciliation: 11.9 s median (84,000 orders/s);
    - peak memory: ~980 MB `VmHWM`;
  - **the accuracy re-run including batch mismatches:**
    - three 5,000-order scenarios: batch_mismatch 6/6, 18/18 and 18/18; everything else 100%; groupings exact;
    - 1M: 17,109 / 17,109 with 10/10 batch mismatches.
- **Slipped (and why):**
  - matcher batching was not built: peak memory grows linearly, ~1 KB per order, so 1M orders a month fits in ~1 GB (decision 26, future work);
  - nothing else: pushed, and CI [run 48022895742](https://github.com/Rikacious/ledgerloop/actions/runs/48022895742) is green (Rust 1 m 48 s, Python 8 s, Eval 58 s).
- **Metrics snapshot** (M1, 2026-12-08):
  - 1M run: 96.2 s → 11.9 s (write 89.4 s → 5.2–5.9 s);
  - 1M imports: 67.8 / 77.9 s → 39.0 / 42.1 s; 100k imports: 5.72 / 6.56 s → 3.29 / 4.15 s;
  - kill test: takeover 60.03 s after the claim, job succeeded on attempt 2;
  - list endpoints at 1M: 4–19 ms, except a late-day order-matches filter (230–320 ms) and `/reports/daily` (405–527 ms);
  - tests: 96 Rust, 79 Python.
- **Biggest problem this week:** [J-011](#j-011-collate-c-changed-nothing-end-to-end-on-conflict-was-the-real-cost). A fix chosen from an incomplete diagnosis moved nothing. Measuring the exact statement found that `ON CONFLICT` was the real cost. Close second: [J-010](#j-010-a-sweep-member-hid-a-batch-mismatch-from-the-tolerance-pass), the first real matcher defect, found only because the eval was made harder than planned.
- **Not done / carried over:**
  - the two slow read paths (per-run totals at write time would fix both, §16);
  - imports of one kind are serialised: a lock per (kind, merchant) once there are merchants;
  - the unexplained 0.36 s FK readings (J-011).
- **What I'd do differently:**
  - profile the exact production statement before choosing a fix;
  - when dropping a foreign key, search for every path that relied on its cascade, scripts included.

### Week 4 review (2026-12-08 – 2026-12-09)
- **Planned:** a synthetic GST invoice test set (plus about 10 masked real invoices); LLM extraction with vision and JSON-schema output behind an interface, key from the environment; GST validation rules; a review queue and an approve endpoint that sends the payable to recon-engine; cost controls (cache, rate limit, tokens and ₹ per invoice).
- **Done:** commits `5bb818a` … `96354ab`:
  - the invoice generator: 5 layouts, JPEG scans, 6 injected problems with an answer key (decision 27);
  - hand-written GST rules and a paise parser;
  - the extraction pipeline: provider interface, structured output, evidence check, cache, rate limit, micro-USD cost, review decision (decisions 28–29);
  - the service: review queue, approve plus outbox in one transaction, duplicate-bill index (decisions 30–31); `POST /payables` in recon-engine;
  - `invoice-eval` with a spend cap, then the Ollama and Gemini providers (decision 38).

  **DoD: met, with a local model** (DOCUMENTATION §13):
  - field accuracy 88.5%, key fields 80.7%;
  - 95.0% sent to review, slip-through 0;
  - ₹0 per invoice, p50 113.1 s, p95 400.4 s.
- **Slipped (and why):**
  - **no real invoices:** all test data is synthetic (decision 27), so nothing is known yet about real layouts, stamps or handwriting;
  - **Claude's accuracy is unmeasured:** there is no API budget (J-019). The service still defaults to Claude, so the numbers describe the local model only.
- **Metrics snapshot** (M1): 60 held-out invoices, 5,172 fields; 0 refused, truncated or invalid; tests: 319 Python.
- **Biggest problem this week:** [J-019](#j-019-no-api-budget-the-extraction-eval-moved-to-a-local-model). The measurement plan assumed a paid API. The provider interface meant the fix touched no pipeline code. Runner-up: [J-013](#j-013-the-invoice-generators-answer-key-had-invoices-with-two-problems), an answer key that was wrong before any model saw it.
- **What I'd do differently:**
  - budget the eval before designing it: the free local path should have been the first plan, not the fallback;
  - keep a separate tuning seed next to the held-out one, so a fix for the two systematic errors can be tested now without spending the held-out set.

### Week 5 review (2026-12-08 – 2026-12-09)
- **Planned:** match approved payables against bank debits, reusing the matcher; a minimal React dashboard (match rate, open exceptions by kind and ₹, invoice review queue); finalise both reports, a README demo GIF and CV bullets.
- **Done:** 10 commits (`b5b89ef` … this commit):
  - payable matching as stage 5 of the run (decisions 32–35): a payables generator with a second bank account, `taxable_paise` for TDS, the rule cascade (reference, amount, TDS, combined) and four exception kinds, `payables-eval`;
  - `GET /summary` (decision 36), the dashboard behind an nginx same-origin proxy (decision 37), `scripts/demo.sh`;
  - DOCUMENTATION: §1, §2, §4, §5, §7.10, §7.11, §10 demo, §15, §16; no TODO left for a built feature;
  - the Top 5 interview stories, `docs/CV_BULLETS.md`.

  DoD:
  - **one-command demo: met.** `bash scripts/demo.sh` on a fresh volume, 37 s (24 s with `--reset`), identical results both times;
  - **no TODOs for built features: met.** The one left (§12) is for the paid invoice-eval run, which isn't done;
  - **Top 5 interview stories: met.**
- **Slipped (and why):**
  - **the README GIF:** a static screenshot (`docs/img/dashboard.png`, taken with headless Edge) is in the README instead. A GIF needs a screen recording, which the developer has to make;
  - **week 4's DoD is still open:** the invoice extraction accuracy report needs API credentials and a spend approval. Week 5 was done first at the developer's request.
- **Metrics snapshot** (M1):
  - payable matching: 2,297 / 2,301 on three 1,000-payable sets, 0 wrong debits, 240 / 240 exceptions; 159–162 ms per run;
  - stress (5,000 payables, 5× density): combined 72.7%, 0 wrong debits, 71 false exceptions;
  - demo: orders 4,976 / 5,000, batches 35 / 35, payables 93 / 122; 109 open exceptions (₹44,52,367.24); 12 of 30 invoices in review, exactly the injected problems;
  - tests: 130 Rust, 300 Python, 13 web.
- **Biggest problem this week:** [J-018](#j-018-at-5-invoice-density-combined-payments-stopped-matching). The exact subset-sum stops answering at high invoice density. It fails safe, but a real ledger with many small invoices per supplier would need narrower candidates or remittance advice.
- **What I'd do differently:**
  - build the stress dataset at the same time as the normal one, not after the results looked good;
  - give the dashboard's panels component tests; today only the money formatting is tested automatically.

## Top 5 interview stories

> Fill this in at the end. Pick the five entries that best show debugging skill, design judgement and business impact.

| # | Journal entry | Situation | Task | Action | Result (measured) |
|---|---|---|---|---|---|
| 1 | [J-006](#j-006-foreign-keys-made-writing-a-runs-matches-30-times-slower), [J-011](#j-011-collate-c-changed-nothing-end-to-end-on-conflict-was-the-real-cost) | A reconciliation of 1M orders took 96.2 s; imports of 1M rows took 67.8 / 77.9 s | Make both fast enough for a month of a busy seller, without losing correctness | Timed each phase: the matcher took ~3 s, writing took 89.4 s. `EXPLAIN ANALYZE` on the exact statements: FK triggers (~20 µs per row per FK) and `ON CONFLICT`'s speculative insertion. A first fix (`COLLATE "C"`) moved nothing end to end, so I measured again rather than stacking guesses. Dropped the FKs on the match table (decision 23) and replaced `ON CONFLICT` with an anti-join under an advisory lock (decision 25), proven by a concurrency test that fails without the lock | Run **96.2 s → 11.9 s** (write 89.4 → 5.2–5.9 s); imports **39.0 / 42.1 s**; accuracy unchanged at 17,109 / 17,109 |
| 2 | [J-010](#j-010-a-sweep-member-hid-a-batch-mismatch-from-the-tolerance-pass) | The eval was at 100% on the default data | Make the eval harder than planned (sweeps paying several batches) to find what it was hiding | A sweep-heavy dataset dropped `batch_mismatch` to 16 / 18. Traced both misses to the pass order: the approximate tolerance pass ran before the exact many-to-one pass, so a batch that an exact sum would claim still made a short payment ambiguous. Moved the exact pass first (decision 22) and wrote a unit test from the real amounts, checked to fail on the old order | **121 / 121** exceptions and **139 / 139** groupings on the sweep set; other datasets unchanged |
| 3 | [J-015](#j-015-the-outbox-would-have-dropped-every-approved-payable-on-a-404) | Approved invoices go from the extractor to recon-engine through a transactional outbox | Run the first end-to-end check in compose before the receiving endpoint existed | Every delivery got a 404, and the sender treated any 4xx as final, so every approved payable would have been dropped silently. Replaced it with an allow-list of permanent statuses (400, 409, 422) and retry with jittered backoff for everything else | The waiting row survived a restart and was delivered on **attempt 10**, exactly once; a test covers 404 (retry) vs 409 (give up) |
| 4 | [J-018](#j-018-at-5-invoice-density-combined-payments-stopped-matching) | Payable matching scored 2,297 / 2,301 on three normal datasets | Find where the exact subset-sum for combined payments breaks | Built a stress set at 5× invoice density and split the misses by cause: 69 debits over the 30-candidate cap, 9 ambiguous. Kept the cap and the refusal to guess, and documented the limit and the fixes (narrower candidates, remittance advice) | Combined **72.7%**, 71 extra exceptions for a reviewer, and **0 payments matched to a wrong invoice** |
| 5 | [J-007](#j-007-finished_at-recorded-when-the-write-started-not-when-it-ended) | A run's `finished_at` was 135 ms after `started_at`, but the run took 6.7 s | Make run timestamps trustworthy for benchmarks and job monitoring | Compared the timestamps with the server's `elapsed_ms` and curl's time. Found that `now()` in Postgres is the transaction's start time, so it recorded when the write began. Switched to `clock_timestamp()` in both the success and failure paths | `finished_at − started_at` = **6.34 s**, consistent with `elapsed_ms` 6,566 |
