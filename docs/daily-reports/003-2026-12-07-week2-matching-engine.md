# Daily report 003: Week 2, the matching engine

- **Date:** 2026-12-07 (third session)
- **Build-plan week:** 2
- **Commits:** `f4c9526` … `b3216f7`, plus this session-end docs commit
- **CI:** [run 47840387246](https://github.com/Rikacious/ledgerloop/actions/runs/47840387246), green (Rust 41 s, Python 9 s, Eval 1 m 23 s)

# What Week 2 built, and why

## The big picture

Week 1 stored the data; Week 2 explains it. A reconciliation run answers one question: *does every rupee in the order book, the gateway report and the bank statement line up, and if not, where is the gap and how big is it?*

```
POST /recon-runs
  └─ load orders, settlement lines, bank rows   (one REPEATABLE READ snapshot)   ~0.23 s
  └─ reconcile(input) -> matches + exceptions   (pure Rust function)             ~0.1 s
  └─ write run, matches, exceptions             (one transaction)                ~6.2 s   <- J-006
                                                        times: 100k orders, measured

CI:  datagen (5,000 orders) -> import -> POST /recon-runs -> recon-eval -> precision/recall table
```

Four decisions were agreed with you before any code was written; they're recorded as §14 decisions 12–15:
- a pure in-memory matcher;
- a snapshot per run;
- a tolerance pass that only accepts unambiguous pairs;
- the eval reads exceptions through the API.

## The schema ([migration](../../services/recon-engine/migrations/20261207130140_matching.sql))

- **`recon_runs`:** status, `as_of`, timings and counts. CHECK constraints enforce "finished exactly when not running" and "an error only when failed", so a half-recorded run can't exist.
- **Per-run match tables** (`order_settlement_matches`, `batch_bank_matches`) have a `UNIQUE` constraint on *both* sides within a run, so the database itself enforces that each row is matched at most once.
- **`exceptions`:** kind, severity, `delta_paise ≥ 0`, and a stable **`exception_key`** such as `excess_fee:pay_…`.
  - **Why stable keys:** every run is a fresh snapshot, so "is this the same problem as yesterday?" has to be answerable by key. Week 3 needs that to carry a "resolved" status from one run to the next.
  - **Rejected:** incremental state, where matches persist and only new rows are processed. It's cheaper, but a fix to the matcher would never re-check old matches.

## The matcher ([matcher.rs](../../services/recon-engine/src/recon/matcher.rs), [rules.rs](../../services/recon-engine/src/recon/rules.rs), [model.rs](../../services/recon-engine/src/recon/model.rs))

`reconcile(input, tolerances) -> output` does no I/O, reads no clock and never depends on HashMap iteration order. A test reverses the input and checks that the output is identical.
- **Why pure:** it can be unit-tested and property-tested without Postgres.
- **Rejected:** set-based SQL. The one-to-one assignment in the fallback passes ("each bank row used once, nearest date wins") is natural in a loop and awkward in SQL.

**Stage 1, orders ↔ payment lines:**
- Match by `payment_id` first, then by `order_ref`, in **two passes**. With a single pass, an early order's fallback match could take the line that a later order matches exactly.
- Checks on each matched order:
  - partial payment: gross < amount;
  - delay: settled more than T+3 after the business date;
  - missing settlement, raised **only once `business_date + 3 ≤ as_of`**. Without that cut-off, every order from the last three days would be falsely reported as missing.

**Refunds:**
- Refund lines are taken in time order; anything past the order's refunded total is a duplicate refund.
- **Known limitation:** this trusts the orders export to be current.

**Fee check:**
- The same half-up, per-transaction rounding rule as the generator (§7.4), with a 1-paisa tolerance.
- The tolerance can't hide a real overcharge: the smallest one the generator injects is 24 paise.

**Stage 2, settlement batches ↔ bank rows:**
- **Pass A, UTR:** the UTR is authoritative. If the amounts differ, it's a batch mismatch.
- **Pass B, no UTR:** exact amount within a 2-day window.
- **Pass C, tolerance:** a difference of at most max(1%, ₹1), accepted **only if the pairing is unique from both sides**. Ambiguous cases stay unmatched and are reported, never guessed.
  - **Rejected:** greedy nearest-amount matching. It would quietly pair an orphan credit with the wrong batch and hide two real problems.
- A bank row whose UTR matches no batch is never used by passes B or C: a reference pointing nowhere is unexplained money.

**Severity:** high from ₹10,000; medium from ₹500, and always for orphan credits and missing payouts (money with no explanation is an audit risk); low otherwise.

## Runs and the API ([store.rs](../../services/recon-engine/src/recon/store.rs), [recon_runs.rs](../../services/recon-engine/src/routes/recon_runs.rs))

- **One `REPEATABLE READ, READ ONLY` snapshot:** if an import commits halfway through loading, the run still sees all three tables at a single point in time.
- **Matching runs in `spawn_blocking`:** it's CPU work and shouldn't stall the async runtime.
- **If anything fails** after the run row exists, the run is marked `failed` with its error instead of being left as `running`.
- **Keyset pagination** (`after_id` / `next_after_id`) for exceptions: unlike `OFFSET`, page 1,000 costs the same as page 1.
- **Per-phase timing in the log** (load / match / write). This is what found the write cost in J-006.

## Eval and CI ([tools/eval](../../tools/eval/src/recon_eval/), [eval_smoke.sh](../../scripts/eval_smoke.sh))

- **Matching an exception to an anomaly:** same type and same *identity*, meaning the reference that names the entity: `payment_id`, the refund's `txn_id`, `settlement_id`, or (date, amount, reference) for an orphan.
- **Scoring:**
  - per type: TP, FP, FN, precision, recall and **₹ exact** (does the amount also match?);
  - an undefined score shows as **n/a, never 100%**;
  - the right entity with the wrong kind counts as both an FP and an FN.
- **The smoke script refuses to score** if the run saw more orders than it generated, because a non-empty database would distort the result.

## Measured results (M1, 2026-12-07; DOCUMENTATION §13)

| What | Result |
|---|---|
| Accuracy, 5,000 orders / 60 days (also in CI) | 96 / 96 found, 0 false positives, ₹ exact 96 / 96 |
| Same, half the UTRs missing | 96 / 96; batch matches: 38 by UTR, 23 by exact amount, 4 by tolerance |
| Accuracy, 100k orders (6 runs) | 1,715 / 1,715, 0 false positives, ₹ exact 1,715 / 1,715 |
| 100k run, end to end | 6.31 s median (6.99 / 6.31 / 6.30 s) |
| Split | load 219–239 ms, match 99–153 ms, write 6,223–6,869 ms |
| 99,515 match rows: with FKs vs without | 8.01–8.11 s vs 0.26–0.27 s |

**Why 100% is expected here:** the generator and the matcher share the contract rules, each entity has at most one anomaly, and there's one batch per day. The scores prove the wiring and the money are right, not that the matcher would score this on real bank data.

---

# What an interviewer might ask

**Design**
1. *"Why is the matcher a pure function instead of SQL?"*
   - It's testable without a database: unit tests, proptests, and a fixture test that reproduces the answer key exactly.
   - The output is deterministic.
   - The one-to-one assignment logic is clearer in code.
   - Cost: the run's data must fit in memory. Measured load is 0.23 s for 100k orders.
2. *"Bank credits without a reference: how do you match them safely?"*
   - First an exact amount within a date window. Then a tolerance pass that only accepts a pairing that's unique from both sides.
   - Ambiguous cases become exceptions for a human; the matcher never guesses.
   - Evidence: with half the UTRs missing, all 4 batch mismatches were still caught, through the tolerance pass.
3. *"Why snapshot-per-run instead of incremental matching?"*
   - Reproducibility, and a matcher fix re-checks everything.
   - Stable `exception_key`s link runs together.
   - **Trade-off to own:** every run rewrites ~100k match rows, which led directly to J-006.
4. *"How do you avoid flagging orders that just haven't settled yet?"*
   - The `as_of` cut-off: an order is only "missing" after its T+3 grace period.
   - `as_of` defaults to the latest bank date, so it means "as far as the data goes".

**Testing**
5. *"Your eval shows 100%. Isn't that suspicious?"* **The most important one to answer honestly.**
   - Yes, on this generator 100% is the *expected* result, and the docs say so next to the numbers.
   - It proves the stages are wired correctly and the ₹ amounts are exact. It doesn't prove real-world accuracy.
   - The next steps are harder cases: several batches per day and many-to-one credits (Week 3).
   - The half-UTR run was my attempt to stress the fallback passes.
6. *"What do your property tests check?"*
   - Consistent random data raises zero exceptions.
   - On randomly damaged data, nothing is matched twice, every delta is ≥ 0, and the counts add up.
   - These are invariants that hold whatever the input, so they catch bugs no hand-written example thought of.

**Performance and operations**
7. *"Your 100k run takes 6.3 s. Where does the time go?"* [J-006](../ENGINEERING_JOURNAL.md#j-006-foreign-keys-made-writing-a-runs-matches-30-times-slower)
   - Measured per phase: matching takes 0.1 s, writing about 6.2 s.
   - EXPLAIN ANALYZE showed three foreign-key triggers at about 2 s each for 99,515 rows: each check is a `SELECT … FOR KEY SHARE` on the referenced row.
   - The same insert without the FKs took 0.26 s. I also threw out an unfair first comparison against a temp table, which has no WAL.
   - **Own the decision:** keep the FKs for now (database-enforced integrity) and decide in Week 3 with the 1M benchmark.
8. *"Any timestamp bugs?"* [J-007](../ENGINEERING_JOURNAL.md#j-007-finished_at-recorded-when-the-write-started-not-when-it-ended)
   - `finished_at = now()` recorded the write transaction's *start*, because Postgres `now()` is fixed for the whole transaction.
   - Spotted because `started_at` and `finished_at` were 135 ms apart in a 6.7 s run.
   - Fixed with `clock_timestamp()`.

**Process**
9. *"How did you decide the matching approach?"*
   - Options with trade-offs were agreed *before* coding: execution model, run model, the no-UTR rule, and how the eval gets its data. Each is recorded as a design decision.
   - The one deferred question (the FK cost) is written down with measured numbers for each option.
10. *"Something that broke only on one platform?"* [J-008](../ENGINEERING_JOURNAL.md#j-008-recon-eval-crashed-printing--on-windows)
    - The eval crashed printing "₹" on a Windows console (cp1252), while the tests passed because pytest captures output without encoding it.
    - Lesson: a captured-output test doesn't test the terminal.
