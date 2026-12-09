# Daily report 006: Payables end to end, payable matching, the dashboard and the demo

- **Date:** 2026-12-08 – 2026-12-09
- **Build-plan week:** 4 (steps 4–5, step 6 part 1) and 5 (complete)
- **Commits:** `ddf6a91` … `8aa959b`, plus this session-end docs commit
- **CI:** pushed up to `debc678`; [run 48222586891](https://github.com/Rikacious/ledgerloop/actions/runs/48222586891) green (Rust, Python, Eval). The commits after it (dashboard, demo, docs) aren't pushed yet.

# What was built, and why

## The big picture

Week 4 left the invoice extractor able to approve a bill. This session closed the loop: the bill reaches recon-engine, gets matched to the bank debit that paid it, and everything shows up on a dashboard that one command brings up.

```
invoice ─► extractor ─► approve ─► outbox ─► POST /payables ─┐
                                                              ▼
orders, settlements, bank CSVs ─► POST /imports ─► run: stages 1–4 (money in)
                                                       stage 5 (payables vs bank debits)
                                                              │
                                    GET /summary ◄────────────┘
                                         │
browser :3000 ─► nginx ─► /api/recon ─► recon-engine
                       └► /api/extractor ─► review queue
```

## The extractor in compose, and two bugs it found ([Dockerfile](../../services/invoice-extractor/Dockerfile), [outbox.py](../../services/invoice-extractor/src/invoice_extractor/outbox.py))

- **What:** the extractor runs as a compose service on :8090. `EXTRACTOR_FAKE_DIR` answers from the generator's answer key, so the whole stack can be checked with no key and no cost.
- **Why the end-to-end check mattered:** it found two bugs the unit tests couldn't.
  - The outbox treated every 4xx as final. recon-engine's `POST /payables` didn't exist yet, so each delivery got a 404 and would have been dropped for good ([J-015](../ENGINEERING_JOURNAL.md#j-015-the-outbox-would-have-dropped-every-approved-payable-on-a-404)). Now only 400, 409 and 422 are permanent. The rejected alternative was a deny-list of retryable codes, which drops anything not foreseen.
  - A missing API key gave a bare 500, because the SDK raises a plain `TypeError` ([J-016](../ENGINEERING_JOURNAL.md#j-016-a-missing-api-key-gave-a-bare-http-500)). It's now a `config` error, returned as 502 with a clear message.
- **Measured:** the waiting row was delivered on attempt 10, exactly once, after surviving an extractor restart.

## `POST /payables`: idempotent on the bill key ([payables.rs](../../services/recon-engine/src/payables.rs))

- **What:** `INSERT … ON CONFLICT DO NOTHING`, then compare with the stored row. The result is `201` created, `200` the same payable again, or `409` with the differing fields.
- **Why:** an outbox delivers *at least once*, so the receiver has to make a repeat harmless. The key (supplier GSTIN, financial year, invoice number) is the same one the extractor's duplicate check uses, so both sides agree on what "the same bill" means.
- **Rejected for the handoff** (decision 31): calling recon-engine synchronously inside approve (blocks approval when recon-engine is down, or loses the payable if the call fails after commit), reading the extractor's tables directly (couples two schemas), and a message broker (one more system to run for a few messages a day).

## Payable matching, stage 5 ([payable_match.rs](../../services/recon-engine/src/recon/payable_match.rs))

- **What:** a rule cascade over bank *debits*, run inside the reconciliation (decision 33):
  1. **reference:** the supplier's name key and the invoice number in the narration;
  2. **amount:** the exact total;
  3. **TDS:** the total minus TDS at 0.1/1/2/10% of the taxable value, within ₹1 (decision 34);
  4. **combined:** one debit paying several invoices, by an exact subset-sum that must have exactly one solution.

  Leftovers become `overdue_payable`, `payment_mismatch`, `duplicate_payment` or `unexplained_debit`.
- **Why a cascade:** each rule is explainable on its own, and the strongest evidence is used first. Rejected (decision 32): amount and date only, which misses TDS-deducted and combined payments; and a global min-cost assignment (Hungarian) over amount, date and name similarity, which needs hand-tuned weights, can't say *why* a pair was chosen, and is O(n³).
- **Why inside the run:** one snapshot explains the whole statement, and a debit can't be claimed by two processes that disagree.
- **Measured:** 2,297 of 2,301 on three 1,000-payable sets, with no wrong debit. The one systematic miss is a genuinely ambiguous sum, where the matcher declines to guess.
- **A stress set at 5× density** broke combined payments (72.7%), but every match it made was still right ([J-018](../ENGINEERING_JOURNAL.md#j-018-at-5-invoice-density-combined-payments-stopped-matching)).

## `invoice-eval`: an LLM eval that can't overspend ([invoices.py](../../tools/eval/src/recon_eval/invoices.py))

- **What:** `dry-run` counts input tokens for free; `run` saves each result as it returns; `score` reads only saved results.
- **Why three steps:** a paid call is never repeated. A crash keeps everything paid for (`--resume`), and re-scoring is free and deterministic.
- **The budget guard:** before each call, it reserves that call's worst case (input counted, all 16,000 output tokens, plus a fallback hop at the most expensive model). It starts the call only if everything spent and reserved stays under `--max-usd`. Reservations are made inside a concurrency slot, so earlier calls settle first.
- **Status:** tested offline (8 tests; a fake run on the held-out set scores 100% with review flags exactly on the 18 injected problems). The paid run waits for credentials and your approval.

## `GET /summary` ([reports.rs](../../services/recon-engine/src/recon/reports.rs))

- **What:** whole-run totals in one call. Match counts are sent as integer `{matched, eligible}` pairs, and exceptions are grouped by kind and *current* workflow status.
- **Why an endpoint, not browser maths** (decision 36): the daily report groups by business date, so exceptions without one would vanish, and `/recon-runs/{id}` ignores status. One tested query keeps the business rules in one place. Integer pairs leave rounding to the display.

## The dashboard ([web/src](../../web/src), [nginx.conf](../../web/nginx.conf))

- **What:** Vite, React and TypeScript with plain CSS and three read-only panels.
- **Same origin through nginx** (decision 37): the browser never makes a cross-origin call, so neither API needs CORS. The rejected alternative was CORS on both services, which means two allowed-origin settings to keep in step.
- **Per-request DNS** (`resolver 127.0.0.11`): with a fixed upstream, nginx won't start if the extractor is down. With it, only that panel shows "not reachable".
- **Money:** formatted from integer paise with integer arithmetic only, and above 2^53 − 1 it throws rather than show a wrong figure. 13 vitest tests.
- **Read-only on purpose:** there's no authentication yet, so there's no write path to get wrong.

## The one-command demo ([demo.sh](../../scripts/demo.sh))

- **What:** it generates data, starts everything (extractor in fake mode), loads it, approves two invoices, waits for the outbox, reconciles and prints the totals.
- **Isolation:** it runs as its own compose project with its own volume, so `--reset` can never delete development data. It refuses ports held by another stack.
- **Measured:** 37 s (24 s with `--reset`), with identical figures both times. 12 of 30 invoices went to review: exactly the 2 × 6 injected problems.

# What an interviewer might ask

**Design**
1. *Why a transactional outbox instead of calling recon-engine from the approve handler?* The approval and the "send it" record commit together, so a crash can't approve without sending or send without approving. Delivery is at least once, so the receiver is idempotent on the bill key.
2. *How do you decide which HTTP errors to retry?* By an allow-list of permanent ones (400, 409, 422). A 404 between independently deployed services is a deployment state, not a verdict (J-015). The trade-off: a truly broken request retries until the cap.
3. *Why does the payable matcher refuse ambiguous subset sums instead of picking one?* A wrong match books money against the wrong invoice and hides the real problem. An unmatched one costs a reviewer a minute. At 5× density this produced 71 extra exceptions but 0 wrong matches.

**Testing**
4. *How do you know the matcher is right?* Synthetic generators with exact answer keys, scored per exception kind with ₹ checked exactly; a stress set designed to break it; and proptests on invariants. **Weak spot to own:** it's all synthetic, and the generator shares the matcher's rules, so real narrations and bank formats are untested.
5. *How do you test an LLM pipeline without paying?* A `FakeProvider` built from the answer key, a mock HTTP transport for SDK error paths, and an eval with a free dry run, a $2 pilot and a hard cap before any full run.

**Operations**
6. *What happens if the extractor is down?* nginx resolves per request, so only the review-queue panel shows "not reachable". Approved payables wait in the outbox and are delivered after a restart.
7. *Why does the demo run as a separate compose project?* So `--reset` deletes only demo data, never a development database. It's the same reason the benchmark script refuses the main database.

**Process**
8. *What would you change in the dashboard?* Component tests for the panels (only money formatting is tested), authentication before any write action, and history across runs. These are recorded in §16.
9. *Where did measuring change your mind?* The 1M run: the matcher took ~3 s and the write 89 s, and the first fix didn't help (J-006, J-011, the Top 5 stories in the journal).
