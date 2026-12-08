# Daily report 004: Week 3, hard cases, background jobs and scale

- **Date:** 2026-12-08
- **Build-plan week:** 3
- **Commits:** `d2d73f9` … `9d6f052`, plus this session-end docs commit
- **CI:** [run 48022895742](https://github.com/Rikacious/ledgerloop/actions/runs/48022895742), green (Rust 1 m 48 s, Python 8 s, Eval 58 s)

# What Week 3 built, and why

## The big picture

Week 2's matcher scored 100% on easy data: one batch per day, every bank credit paying exactly one batch, synchronous runs, 100k orders at most. Week 3 made each of those harder and measured the result.

```
datagen --cycles-per-day 3 --sweep-rate 0.2      3 batches a day; some credits pay 2-4 batches, no UTR
     │                                           payouts.csv = answer key for which batches each credit pays
     ▼
POST /imports      COPY -> staging -> INSERT … NOT EXISTS (per-kind advisory lock)   1M orders: 39.0 s
POST /reconciliations -> jobs table -> worker (SKIP LOCKED, 60 s lease, heartbeats)
     matcher: A (UTR) -> B (exact) -> Stage 4 (many-to-one, exact) -> C (tolerance)   1M orders: 11.9 s
GET /exceptions, PATCH /exceptions/{id}, GET /matches, GET /reports/daily
```

Before any code, four design choices were agreed with you (decisions 18–21). Four more were taken at the checkpoint, once the 1M numbers were in (decisions 23–26). A harder eval found the first real matcher defect (decision 22).

## Payout cycles and sweeps in the generator ([generate.py](../../tools/datagen/src/datagen/generate.py))

- `--cycles-per-day N` splits each day into N batches by time of day.
- `--sweep-rate R` turns a share of the no-UTR credits into **sweeps**: one credit paying 2–4 batches settled within 2 days, equal to their summed net.
- `payouts.csv` records which batches each bank row pays. It's the answer key that lets the eval score Stage 4 grouping, not just anomalies.
- **Why the defaults stay at 1 cycle and no sweeps:** week 1–2 fixtures and numbers still reproduce byte for byte, which a test checks. A separate random generator for sweeps keeps the main sequence unchanged.

## Stage 4: many-to-one matching ([matcher.rs](../../services/recon-engine/src/recon/matcher.rs), [subset.rs](../../services/recon-engine/src/recon/subset.rs))

For a no-UTR credit still unmatched, the candidates are the leftover batches in its date window:
1. **Day totals:** if exactly one day's batches add up to the credit, it pays that day. This is the common real case, and it costs O(k).
2. **Subset-sum, meet-in-the-middle:** list the subset sums of each half of the candidates, sort one list, and binary-search for complements. At the 30-candidate cap that is 2 × 2^15 sums instead of 2^30.
   - A match needs **exactly one** solution. Zero or several leave the row unmatched, and it's counted.
   - **Rejected:** greedy accumulation by date, which guesses; a global assignment over all rows, which is NP-hard and buys nothing measurable.

A proptest cross-checks MITM against brute force for up to 12 candidates.

**The defect a harder eval found** ([J-010](../ENGINEERING_JOURNAL.md#j-010-a-sweep-member-hid-a-batch-mismatch-from-the-tolerance-pass)):
- The planned scenarios scored 100%. A sweep-heavy one (`--utr-missing-rate 0.3 --sweep-rate 0.5`) found 16 of 18 batch mismatches.
- A sweep member happened to be within 1% of a short-paid single credit, so the tolerance pass saw two candidates and correctly refused to guess.
- The fix is pass order: **exact evidence before approximate**, so A → B → Stage 4 → C (decision 22). Scores went from 119/121 to 121/121.

## Background jobs ([queue.rs](../../services/recon-engine/src/jobs/queue.rs), [worker.rs](../../services/recon-engine/src/jobs/worker.rs))

- **Queue:** a Postgres `jobs` table, claimed with `UPDATE … WHERE id = (SELECT … FOR UPDATE SKIP LOCKED LIMIT 1)`.
  - **Rejected:** Redis or RabbitMQ. That's new infrastructure, where Postgres gives transactional enqueueing for free.
- **Leases and heartbeats:** a claim holds a 60 s lease, renewed every 20 s. An expired lease can be reclaimed.
- **`attempts` is the fencing token:** a worker that comes back after losing its lease can't heartbeat, complete or fail the job.
- **Retries:** backoff of 5 s × 2^(n−1), capped at 5 min, with ±20% jitter.
  - A reaper fails jobs whose last attempt was lost.
  - A reclaiming worker first marks the dead attempt's run `failed` ("abandoned").
- **One binary, three roles:** `ROLE=api|worker|all`. Compose runs the API plus 2 workers from one image.
- **Measured kill test at 1M:**
  - `docker kill` hit the worker holding the job, mid-run;
  - the other worker took over **60.03 s after the claim**;
  - the job succeeded on attempt 2.

## Exception workflow, matches, daily report ([workflow.rs](../../services/recon-engine/src/recon/workflow.rs), [reports.rs](../../services/recon-engine/src/recon/reports.rs))

- **Where status lives:** in `exception_states`, keyed by the stable `exception_key`, with an append-only `exception_events` history. A "resolved" status survives every later run with no copy step.
  - **Rejected:** a status column copied into each run, which could miss or duplicate a status.
- **`PATCH` concurrency:** it upserts the state row, then `SELECT … FOR UPDATE`, so two concurrent PATCHes serialise on one row.
- **Eval:** it now also scores batch → bank groupings against `payouts.csv` and prints the auto-match rate.

## Import and run write: where the time actually went ([importer.rs](../../services/recon-engine/src/importer.rs), [migrations](../../services/recon-engine/migrations/))

This is the week's main performance lesson: three fixes in a row didn't do what was expected.

| Change | Expected | Measured |
|---|---|---|
| `COPY` instead of `UNNEST` (decision 21) | a clear speed-up | 2–5% at 100k ([J-009](../ENGINEERING_JOURNAL.md#j-009-copy-made-imports-only-2-5-faster-the-time-was-in-an-fk-check-and-a-collation-aware-index)) |
| `COLLATE "C"` on ids (decision 24) | ~2.5 s per 100k, from `EXPLAIN` of a plain insert | nothing end to end ([J-011](../ENGINEERING_JOURNAL.md#j-011-collate-c-changed-nothing-end-to-end-on-conflict-was-the-real-cost)) |
| Anti-join instead of `ON CONFLICT`, under a per-kind lock (decision 25) | found by timing the importer's *exact* statement clause by clause | 1M orders 67.8 → **39.0 s**; 100k 5.72 → **3.29 s** |
| No FKs on `order_settlement_matches` (decision 23) | J-006's ~30× insert penalty | 1M run 96.2 → **11.9 s** (write 89.4 → 5.2–5.9 s) |

- **Why `ON CONFLICT` was slow:** every row is a speculative insertion, costing ~2.5–3 s per 100k rows here.
- **Why the anti-join needs the lock:** an anti-join only skips duplicates safely if nobody inserts the same keys meanwhile. A transaction-scoped `pg_advisory_xact_lock` per kind makes imports of one kind take turns. The new concurrency test failed 3 of 5 runs without the lock and passed 5 of 5 with it.
- **The side effect** ([J-012](../ENGINEERING_JOURNAL.md#j-012-a-dropped-foreign-key-also-dropped-the-cascade-the-bench-reset-relied-on)): dropping the FKs also dropped the cascade the benchmark reset relied on. Old rows survived, and the next run 1 hit a duplicate key. The job retried and succeeded, which hid the cause behind a green status.
- **Matcher batching was not built** (decision 26): peak memory is ~980 MB at 1M orders, ~1 KB per order and linear.
- **No index was added:** at 1M, the list endpoints answer in 4–19 ms. An index on `business_date` didn't help the one slow filter (510 ms with it).

## Measured results (M1, 2026-12-08; DOCUMENTATION §13)

| What | Number |
|---|---|
| 1M import, orders / settlements (server `elapsed_ms`) | 39.0 s / 42.1 s (25,700 / 24,400 rows/s) |
| 1M reconciliation, 3 runs | 11.1 / 11.9 / 13.1 s; load 3.0–4.5, match 2.9–3.2, write 5.2–5.9 s |
| Peak worker memory (`VmHWM`) | ~980 MB |
| 1M accuracy | 17,109 / 17,109, 0 FP, ₹ exact; groupings 107 / 107 |
| Eval, 5,000 orders × 3 scenarios | 96/96, 121/121, 121/121 (sweep-heavy: 119/121 before J-010's fix) |
| Kill test | takeover 60.03 s after claim; job succeeded on attempt 2 |
| Tests | 96 Rust, 79 Python |

# What an interviewer might ask

**Design**
1. *"How do you match one bank credit that pays several settlements, with no reference?"*
   - Day totals first, then an exact meet-in-the-middle subset-sum over at most 30 candidates in the date window.
   - Accept only a **unique** exact solution; zero or several become an exception.
   - Complexity O(2^(k/2) · k) per credit; normally k < 10.
2. *"Why Postgres as the job queue?"*
   - `SKIP LOCKED` makes it a correct multi-consumer queue.
   - Enqueueing is transactional with the rest of the data, and there's no new infrastructure.
   - Leases and heartbeats handle crashes; `attempts` as a fencing token stops a zombie worker from finishing a job someone else now owns.
   - Measured takeover: 60.03 s, which is the lease length. Tuning the lease trades takeover time against false takeovers during long pauses.
3. *"You dropped foreign keys. Isn't that dangerous?"* **A trade-off to own.**
   - Measured: the run-id FK alone took 27.0 s of a 30.7 s insert at 1M.
   - Integrity is by construction: one writer, one transaction, ids just read, nothing deleted.
   - The cost appeared within the hour ([J-012](../ENGINEERING_JOURNAL.md#j-012-a-dropped-foreign-key-also-dropped-the-cascade-the-bench-reset-relied-on)): the cascade went too, and a reset script broke.
   - The FKs stay on the small tables.
4. *"Why serialise imports with an advisory lock?"*
   - The anti-join is 45% faster than `ON CONFLICT` at 1M, but it isn't race-free on its own.
   - The lock is the price: one import per kind at a time. That's fine for a few uploads a day; per (kind, merchant) later.
   - The unique indexes remain the final guard.

**Testing**
5. *"Your eval said 100% again. What did you do about that?"* [J-010](../ENGINEERING_JOURNAL.md#j-010-a-sweep-member-hid-a-batch-mismatch-from-the-tolerance-pass)
   - I made a scenario harder than the plan asked for (more sweeps, fewer UTRs). It found a real defect: 16 of 18 batch mismatches.
   - Root cause: pass order. The fix: exact evidence before approximate.
   - A regression test uses the real amounts, and it fails on the old order.
6. *"How do you test the concurrency claims?"*
   - Four workers racing for 40 jobs never claim one twice.
   - A zero-length lease simulates a dead worker; its late heartbeat or complete is rejected.
   - Two overlapping imports run concurrently: they failed 3 of 5 runs without the lock and passed 5 of 5 with it. Then the real `docker kill` at 1M.

**Performance and operations**
7. *"Tell me about a performance fix that didn't work."* [J-011](../ENGINEERING_JOURNAL.md#j-011-collate-c-changed-nothing-end-to-end-on-conflict-was-the-real-cost)
   - `COLLATE "C"` was chosen from an `EXPLAIN` of a *plain* insert, and it moved nothing.
   - Timing the importer's exact statement clause by clause showed `ON CONFLICT` adding ~2.7 s per 100k.
   - Two hypotheses tested and rejected: the staging column's collation, and buffer cache size.
   - Lesson: profile the statement you actually run.
8. *"Is there anything in your measurements you can't explain?"*
   - Yes. For 8 runs the FK trigger cost 0.36 s per 100k, then 2.7–3.1 s in every later run.
   - I couldn't reproduce or explain it, so only the reproducible numbers are used, and the journal says so.
9. *"Why not process the matcher in batches?"*
   - Measured first: ~980 MB peak at 1M orders, linear at ~1 KB per order. That is far above a target merchant's monthly volume.
   - Day windows would add edge cases (settlement lag, sweeps crossing days) for no measured need. Recorded as future work.

**Process**
10. *"How did you decide what to optimise?"*
    - Each phase was timed from the start (load, match and write; parse and write), so the 1M benchmark pointed straight at the write.
    - Every option was decided with numbers, and each decision is a dated row in DOCUMENTATION §14.
