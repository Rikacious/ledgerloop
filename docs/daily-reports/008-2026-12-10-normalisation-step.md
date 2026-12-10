# Daily report 008: A normalisation step for the model's systematic slips

- **Date:** 2026-12-09 to 2026-12-10
- **Build-plan week:** 4 (follow-up to the Definition of Done)
- **Commits:** `d2c7ce1` (code), `fc78efa` (results), plus this session-end docs commit
- **CI:** pushed; [run 48370149099](https://github.com/Rikacious/ledgerloop/actions/runs/48370149099) green

# What was built, and why

## The big picture

Report 007 measured a local 7B model: 88.5% of fields right and slip-through 0, but 95% of invoices sent to a person. Two systematic slips caused most of it: dates copied as printed, and CGST/SGST filled on inter-state invoices. This session added one deterministic box between the model and the GST rules:

```
file ─► model (any provider) ─► raw output (kept, cached)
                                   │
                                   ▼
                            normalise ─► fields ─► GST rules ─► confidence / evidence ─► review?
                            (dates day first; heads whose label
                             isn't printed are cleared; every
                             change recorded)
```

It was checked on a new seed first, and only then was the held-out set re-scored, once: **88.5% → 99.3%** of fields, review **95.0% → 56.7%**, slip-through **0 → 0**.

## The normalisation step ([normalize.py](../../services/invoice-extractor/src/invoice_extractor/extract/normalize.py))

- **Dates, read day first, strictly.** `02/11/2026`, `02-11-2026`, `02.11.2026` (the same separator twice), `02 Nov 2026` and `2 November, 2026` become ISO dates. A 2-digit year, an unknown month or an impossible date stays as it is, so parsing still flags it as unreadable.
  - *Why day first:* it's the Indian convention, and every layout the generator prints passes once read day first (a test checks that).
  - *Rejected:* reading only unambiguous dates (a day above 12, or a month name). It never misreads, but about 40% of dates (days 1–12) would still go to review.
- **Tax heads, by a label check.** With a PDF text layer, a head whose label (`CGST`, `SGST`/`UTGST`, `IGST`) appears nowhere in the text can't have been charged. The step clears it in the totals and on every line.
  - *Why it's safe:* a supplier who wrongly charged CGST + SGST on an inter-state supply printed those labels, so the `tax_heads` rule still fails. A test checks this on the generator's `wrong_tax_split` invoices.
  - *Rejected:* a pattern check (clear CGST/SGST when CGST = SGST = IGST on a line). It would also work on scans, but it rewrites amounts from arithmetic alone and could hide a real double charge.
  - *Limit:* a scan has no text layer, so its heads are never changed.
- **Reviewer corrections win.** A field a person corrected is skipped, so normalisation never undoes a correction.
- **Why code, not the prompt:** both slips are systematic, so code fixes them the same way for every provider. Code is also testable offline. A prompt change is model-specific, and each try needs a new 1–2 hour run.

## Keeping it auditable ([pipeline.py](../../services/invoice-extractor/src/invoice_extractor/extract/pipeline.py), [app.py](../../services/invoice-extractor/src/invoice_extractor/api/app.py))

- The model's raw output is stored unchanged, in the extractions table, which is also the cache. The normalised copy becomes the invoice's `fields`, which is what the rules, the evidence check and approval use.
- Every change (field, before, after, why) goes into the invoice's `uploaded` or `corrected` event. A reviewer or auditor can see that `02/11/2026` became `2026-11-02` and why.
- This fits the prompt's rule, "never correct a value". A wrong *printed* amount still reaches the rules unchanged. The step only re-spells a date, and drops a value the page provably doesn't carry.

## Re-scoring without the model ([invoices.py](../../tools/eval/src/recon_eval/invoices.py))

- Everything after the model call is deterministic. So `invoice-eval reassess` re-runs it on saved extractions with the current code: no model call, and the seconds it takes replace a 2-hour run.
- A record now keeps `extraction` (the model's output) as well as `fields` and `changes` (the pipeline's result). `score` reads `fields`, so the score measures what the system stores.
- **A bug on the way:** the first re-score still showed `invoice_date` at 0%. The report built its per-field table from the raw extraction in a second place. One shared `scored_extraction` helper now serves both paths, and a test checks that `reassess` reproduces a run ([J-020](../ENGINEERING_JOURNAL.md#j-020-the-local-models-two-systematic-slips-sent-95-of-invoices-to-review)).

## The results (DOCUMENTATION §13, machine M1)

The step was written from the held-out set's errors, so it was validated on data it had never seen:

| Metric | New seed 2028, 30 invoices: without → with | Held-out seed 2027, 60 invoices: without → with |
|---|---|---|
| Field accuracy | 87.4% → **96.6%** | 88.5% → **99.3%** |
| PDFs | 87.8% → **100%** | 88.4% → **99.9%** |
| Key fields | 79.2% → 94.4% | 80.7% → **98.8%** |
| Sent to review | 63.3% (with the step) | 95.0% → **56.7%** |
| Slip-through | **0** | **0 → 0** |

- The seed-2028 run was a new Ollama run with the step in place (69 minutes, 0 errors). The held-out set was re-scored once with `reassess`, which changed 49 of the 60 invoices.
- **What still goes to review needlessly:** 13 of the held-out set's 34 reviews had nothing wrong.
  - 10 are `low_confidence` on a tax head the model correctly left null but rated `medium` or `low`.
  - 3 have a bare label as evidence instead of the printed amount.
  - A rule for the first group is possible, but it was found by reading the held-out results, so it needs another new seed first.
- **Scans stay weak:** on seed 2028, scan CGST totals were 40% right (4 / 10). All of those went to review.

# What an interviewer might ask

**Design**
1. *Isn't post-processing the model's output just hiding its mistakes?* No, because the raw output is kept and every change is recorded with a reason. The step also only does two narrow things: re-spell a date and drop a head the page doesn't print. A wrong printed amount still reaches the rules, which is the point of the "never correct a value" prompt rule.
2. *Why a label check rather than spotting CGST = SGST = IGST?* The pattern check infers that an amount is fake from arithmetic, so a supplier who really double-charged would have the evidence erased. The label check uses a fact from the page: a head that isn't printed wasn't charged. **Trade-off to own:** it needs a text layer, so scans get no help (scan CGST totals 40% on seed 2028).
3. *What if a supplier prints dates month first?* Strict day-first would misread `03/04/2026`. The step accepts that risk because Indian invoices print day first, and every generator layout does. A per-supplier date format would be the fix if real data showed it.

**Testing**
4. *How do you know the improvement isn't overfitting to the test set?* The step was designed from the held-out errors, so it was checked first on a new seed, 2028, with a new model run: 87.4% → 96.6% of fields. Only then was the held-out set re-scored, once, with no further changes.
5. *How did you test the safety property?* `test_normalize.py` runs the step on generated PDFs. On a `wrong_tax_split` invoice the printed CGST/SGST stays and `tax_heads` still fails. A made-up IGST is cleared. Scans and reviewer corrections are left alone. A hypothesis test round-trips dates through many printed formats.
6. *You found a bug in your own scorer. How?* The re-score showed `invoice_date` at 0%, which contradicted a step that had just been shown to fix dates. The report read the raw extraction in a second place. The fix was one shared helper plus a test that `reassess` reproduces a run ([J-020](../ENGINEERING_JOURNAL.md#j-020-the-local-models-two-systematic-slips-sent-95-of-invoices-to-review)).

**Operations**
7. *Why is 56.7% review still high, and what would you do next?* 13 of the 34 reviews were needless. 10 are the model's low confidence on a correctly empty, unprinted head. A rule to ignore those looks easy, but it was found by reading held-out results, so it must be validated on another new seed before it counts (DOCUMENTATION §16).
8. *What did re-scoring cost?* Seconds and ₹0, because `reassess` reuses the saved model output. A new model run of the 60 invoices took about 2 hours on this laptop.

**Process**
9. *How did you choose between the options?* I compared them side by side with their trade-offs (prompt, pattern check, label check; unambiguous versus strict day-first dates) and picked the label check and strict day-first. The choice is recorded as decision 39 with the measured numbers.
