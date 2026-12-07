# Daily report 002: Week 1, synthetic data and idempotent ingestion

- **Date:** 2026-12-07 (second session)
- **Build-plan week:** 1
- **Commits:** `537422d` … `13e8c01`, plus this session-end docs commit
- **CI:** [run 47798182355](https://github.com/Rikacious/ledgerloop/actions/runs/47798182355), green (Python 8 s, Rust 58 s)

# What Week 1 built, and why

## The big picture

Week 1 builds the data the rest of the project runs on, and the path that gets it into Postgres safely:

```
uv run datagen ──► orders.csv, settlements.csv, bank.csv     (what a merchant would download)
               └─► ground_truth.csv, malformed.csv           (the answer key, for the Week 2 eval)

curl POST /imports ──► SHA-256 seen before? ── yes ──► 200, duplicate_file, nothing parsed
                              │ no
                              ▼
       parse + validate (spawn_blocking) ──► typed rows ──► UNNEST batch insert, ON CONFLICT DO NOTHING
                              └─► row errors (line, raw text, reason) ──► import_errors
```

The key property is **idempotency**. A merchant will upload the same statement twice, or a statement that overlaps last week's. Either way, nothing gets counted twice.

## The data generator, piece by piece ([tools/datagen](../../tools/datagen/src/datagen/))

**Three realistic files, one per source**
- Orders come from the store, settlements from the payment gateway ("DemoPG", fictional), and the statement from the bank.
- Each uses its own conventions: ISO timestamps with a `+05:30` offset; one settlement row per transaction, with refunds as negative amounts; and in the bank statement, DD/MM/YYYY dates, Indian digit grouping (`1,46,362.40`) and separate Debit/Credit columns.
- **Why:** the parsing difficulty *is* the real problem. A single clean format would have made ingestion trivial and the project less believable.

**Integer paise, one rounding rule** ([money.py](../../tools/datagen/src/datagen/money.py), [rules.py](../../tools/datagen/src/datagen/rules.py))
- `fee = round_half_up(gross × mdr_bps / 10000)`, then `gst = round_half_up(fee × 18 / 100)`, both in integer arithmetic.
- **Why:** floats can't represent 0.10 exactly, and a reconciliation that is off by one paisa produces false exceptions. The rule is written down once (DOCUMENTATION §7.4) and the generator and the Week 2 fee check both use it.

**Anomalies at exact counts, at most one per entity** ([anomalies.py](../../tools/datagen/src/datagen/anomalies.py))
- 7 types: missing settlement, excess fee, duplicate refund, delayed settlement, orphan bank credit, batch mismatch, partial payment. Each count is `round(rate × population)`, not a coin flip per row.
- **Why:** precision and recall need an exact answer key. With random flips, the number of injected anomalies varies between runs. With two anomalies on one order, a single exception can't be attributed to either.
- **Rejected:** independent random flips (simpler, but noisy counts and overlaps).

**Malformed rows are extra copies, not corruptions** ([writer.py](../../tools/datagen/src/datagen/writer.py))
- A corrupted copy of a real row goes right after the original and is listed in `malformed.csv`.
- **Why:** if a real row were corrupted, the importer would reject it, and the reconciliation would then report a "missing settlement" that ground truth doesn't list. Using copies keeps the two tests independent: "malformed rows are reported" and "anomalies are found".

**Refund-recovery debit** ([J-002](../ENGINEERING_JOURNAL.md#j-002-refund-only-batches-at-the-end-of-the-window-had-no-bank-row))
- A batch whose net is negative (refunds only) now produces a bank *debit*. An invariant test caught that such batches had no bank row at all, which would have become false exceptions in Week 2.

## Storage ([migration](../../services/recon-engine/migrations/20261207092929_ingestion.sql))

- **A typed table per source** (`orders`, `settlement_lines`, `bank_transactions`), plus `imports` and `import_errors`. Money is `BIGINT` paise. Enum-like columns are `text` with a `CHECK`, because Postgres enums are awkward to change later.
- **Constraints carry the business rules:** `net = gross − fee − gst`; refunds are negative; each bank row has exactly one of debit or credit. A bug in the importer then fails loudly instead of storing bad money.
- **Two levels of idempotency:**
  - `UNIQUE (kind, file_sha256)` catches an exact re-upload;
  - natural keys catch overlapping files: `order_id`, `txn_id`, and `(account_ref, row_fingerprint)` for bank rows.
- **Bank fingerprint** ([bank.rs](../../services/recon-engine/src/ingest/bank.rs)): a bank statement has no row id, so the key is a SHA-256 over the length-prefixed fields, *including the running balance*.
  - **Why the balance:** two identical ₹500 rent debits on the same day are different transactions. Only the balance after each one tells them apart.
  - **Why length-prefixed:** with plain concatenation, `"AB"+"C"` and `"A"+"BC"` would hash the same.

## Parsing ([money.rs](../../services/recon-engine/src/money.rs), [ingest/](../../services/recon-engine/src/ingest/))

- `parse_rupees` turns `"1,46,362.40"` into `14636240` paise using only string and integer operations. It rejects 3+ decimals, exponents, bad comma grouping and overflow.
- A **proptest** checks the round trip `paise → formatted string → paise` on random values, in both the plain and Indian formats.
- A bad header rejects the whole file (422). A bad row is collected as a `RowError { line_no, raw_line, reason }` and the import continues, so one typo never loses a 100k-row file.
- Rows containing NUL bytes are rejected, because Postgres `text` can't store NUL.

## The import API ([importer.rs](../../services/recon-engine/src/importer.rs), [routes/imports.rs](../../services/recon-engine/src/routes/imports.rs))

1. **Look up the hash first.** A re-upload returns `200 duplicate_file: true` in milliseconds and is never parsed.
2. **Parse in `spawn_blocking`.** Parsing is CPU-bound; running it on the async runtime would stall every other request.
3. **One transaction per file.** The hash is claimed with `INSERT … ON CONFLICT DO NOTHING RETURNING id`, so if the same file is uploaded twice at once, only one upload wins. Then come the rows, the errors and the counts. A crash part-way through leaves nothing behind.
4. **UNNEST batches of 5,000 rows.** One round trip per batch, with an explicit `ON CONFLICT (natural key) DO NOTHING`. `rows_affected` gives the number inserted, and `valid − inserted` gives the overlap duplicates.
   - **Rejected for now:** row-by-row inserts (one round trip per row) and `COPY`. COPY is faster, but it has no `ON CONFLICT`, so it needs a staging table. Week 3 measures COPY against this baseline.
5. **Static SQL only.** sqlx 0.9 refuses SQL built with `format!` ([J-003](../ENGINEERING_JOURNAL.md#j-003-sqlx-09-refused-sql-built-with-format)). A shared column list is spliced in with `concat!`, so the injection check stays on.
- The upload limit (`MAX_UPLOAD_MB`, default 200) applies only to this route. Every other route keeps axum's 2 MB default.

## Measured results (100k orders, seed 42, 30 days; DOCUMENTATION §13)

| What | Result |
|---|---|
| Import orders, end to end | 21,490 rows/s (median 4.66 s for 100,100 rows; 3 runs) |
| Import settlements, end to end | 19,050 rows/s (median 5.39 s for 102,633 rows; 3 runs) |
| Re-import all 3 files | 0 new rows |
| Malformed rows reported | 203 / 203, line numbers identical to `malformed.csv` |
| Generate 100k dataset | 1.9 s |

---

# What an interviewer might ask

**Design**
1. *"How do you make imports idempotent?"*
   - Two levels: the file hash catches an exact re-upload, and natural keys catch overlapping files.
   - The hash is claimed inside the transaction with `ON CONFLICT`, so a double-click can't create two imports.
   - Measured: re-importing all 3 files of the 100k dataset created 0 rows.
2. *"A bank statement has no transaction id. How do you deduplicate it?"*
   - A fingerprint of the row, including the running balance, so two identical same-day debits stay distinct.
   - **Trade-off to own:** if the bank re-issues a statement with corrected balances, the fingerprints change, and overlapping rows would be stored twice. Fixing that would need fuzzy matching on (date, amount, ref).
3. *"Why integer paise? Why not `Decimal`?"*
   - Integer addition is exact and fast, and `i64` paise covers about ₹9×10¹⁶.
   - Rounding happens only at the fee step, with one documented rule.
   - `Decimal` would also work. Integers make "no floats" something you can check by searching the code.
4. *"Why not `COPY`? It's the fastest way into Postgres."*
   - COPY can't do `ON CONFLICT`, so idempotency would need a staging table plus `INSERT … SELECT`.
   - I wanted a simple, correct baseline first. Week 3 measures COPY against it, so the comparison is honest.

**Testing**
5. *"How do you know the importer reports every malformed row?"*
   - The generator writes the answer key (`malformed.csv`). At 100k, all 203 reported line numbers matched it exactly.
   - Small committed fixtures check the same thing in CI.
6. *"What did property-based testing give you?"*
   - The money round trip on random amounts, in both formats. Plus a must-reject list (`"--5"`, `"1e5"`, `"433.005"`); that kind of list caught a real bug in the Python generator ([J-002](../ENGINEERING_JOURNAL.md#j-002-refund-only-batches-at-the-end-of-the-window-had-no-bank-row)).

**Operations and performance**
7. *"Where does the import time go?"*
   - **Weak spot to own:** I haven't profiled it yet. The baseline is end to end (21,490 rows/s for orders); the parse-versus-insert split is Week 3's work.
   - Also own the measurement caveat. The server timer read 1–2% *longer* than curl's time for the whole request, which is impossible on one clock. I reported the curl number and logged the discrepancy as unresolved ([J-004](../ENGINEERING_JOURNAL.md#j-004-server-import-time-was-longer-than-curls-end-to-end-time)).
8. *"What happens if two uploads of the same file arrive at once?"*
   - Both compute the hash, but only one `INSERT … ON CONFLICT DO NOTHING RETURNING id` returns an id. The other sees no id and returns the existing import.
   - The unique constraint is what makes it safe, not a check in the code.

**Process**
9. *"Tell me about a library surprise."* [J-003](../ENGINEERING_JOURNAL.md#j-003-sqlx-09-refused-sql-built-with-format):
   - sqlx 0.9 made static SQL a compile-time rule.
   - I kept the rule rather than bypassing it with `AssertSqlSafe`, by using a macro that still produces a string literal.
10. *"A known limitation?"*
    - Re-imported rows are never updated (`DO NOTHING`). If an order later becomes refunded in a fresh export, the stored status stays stale.
    - It's documented. A real fix needs an upsert with rules about which source wins.
