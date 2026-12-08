# Daily report 005: Week 4, the GST invoice extractor (steps 1–4a)

- **Date:** 2026-12-08
- **Build-plan week:** 4 (in progress)
- **Commits:** `5bb818a` … `12dd9de`, plus this session-end docs commit
- **CI:** not pushed this session

# What was built, and why

## The big picture

recon-engine reconciles money coming **in**. Week 4 adds money going **out**: suppliers' GST purchase invoices. The core idea is a strict division of labour: **the LLM only reads; code decides.**

```
datagen-invoices ──► PDFs / JPEG scans + invoices_truth.jsonl (answer key)
                                │
POST /invoices ── sha256 ── cache? ── Claude (structured JSON, every value as printed)
                                │
             parse to paise ── GST rules ── evidence vs PDF text ── confidence
                                │
              extracted ─── or ─── needs_review (reasons) ◄── PATCH (reviewer)
                                │
     approve ── same transaction ──► outbox row ── sender ──► recon-engine POST /payables
```

Five design choices were agreed with you before any code (decisions 27–31): model, storage, handoff, confidence and data. Everything runs and is tested **without an API key**. The paid evaluation (step 6) waits for your key and your approval of the estimated spend.

## The invoice generator ([generate.py](../../tools/datagen/src/datagen/invoices/generate.py), [render.py](../../tools/datagen/src/datagen/invoices/render.py), [writer.py](../../tools/datagen/src/datagen/invoices/writer.py))

- **Content:** fictional suppliers with GSTINs whose check character is computed by the real mod-36 algorithm. The algorithm is tested on 5 published GSTINs.
- **Tax:** intra-state supplies get CGST + SGST, inter-state supplies IGST. Tax is rounded per line, half up.
- **Layouts:** 5 of them, one spanning two pages. 20% of single-page invoices are delivered as degraded JPEG "scans": lower dpi, ±3° rotation, noise, blur, JPEG compression.
- **Problems:** six GST violations, injected at exact counts and at most one per invoice, so every flag has a single cause.
- **Answer key:** the truth file records every amount as the **printed text and integer paise**. On a problem invoice it records the wrong printed value, because that's what a correct reader returns.
- **Why synthetic only** (decision 27): it gives an exact answer key and needs no masking. The cost is that real-world mess (stamps, handwriting, odd templates) is unmeasured; this is recorded in §16.
- **Its own tests found three bugs in its answer key** ([J-013](../ENGINEERING_JOURNAL.md#j-013-the-invoice-generators-answer-key-had-invoices-with-two-problems)). The fix: choose all problem invoices before injecting any. A 40-seed test now guards it.

## GST rules in code, not in the prompt ([rules.py](../../services/invoice-extractor/src/invoice_extractor/gst/rules.py), [money.py](../../services/invoice-extractor/src/invoice_extractor/gst/money.py))

- **The rules:** GSTIN format and check character, state codes, tax heads by place of supply, lines vs totals (exact), tax vs rate (±1 paisa per head), grand total with round off ≤ ₹1, and the invoice-number format (≤ 16 characters, rule 46(b)).
- **Each rule is independent and returns `passed`, `detail` and the ₹ at stake.** The property test: random valid invoices pass every rule, and each single mutation fails **exactly** its own rule.
- **Why not let the model judge validity:** a model can't be unit-tested, and "tax = taxable × rate" has one right answer.
- **The parser mirrors the Rust one case for case,** so an amount means the same thing in both services.
- **GSTIN code is deliberately not shared with the generator:** a shared bug would make every test pass.
- **Checking the tests:** breaking the code on purpose (tolerance set to 10¹², or the check character ignored) fails 8 tests each.

## Extraction pipeline ([extract/](../../services/invoice-extractor/src/invoice_extractor/extract/))

- **Provider interface:** the pipeline depends on `Provider`, not on the SDK. `FakeProvider` answers by file hash, so tests and CI need no key or network.
- **The Anthropic call:** `beta.messages.create` with:
  - structured output: a JSON schema generated from pydantic, with `additionalProperties: false` everywhere;
  - `effort` sent explicitly, because Opus 5.5 always thinks and different models have different defaults;
  - `fallbacks="default"` for refusals.
- **Order of checks:** `stop_reason` is checked before reading the content. A refusal or truncation goes to review; outages and configuration errors raise.
- **SDK bindings were verified, not guessed:** I checked the installed SDK's signature and types (`usage.iterations` gives tokens per fallback hop). That is also how [J-014](../ENGINEERING_JOURNAL.md#j-014-anthropic-2x-is-built-on-httpx2-not-httpx) surfaced: SDK 2.x uses `httpx2`.
- **The prompt's one rule:** *report what is printed, never correct it*. A model that "fixes" a wrong total hides the error the rules exist to catch.
- **Evidence check** (decision 29): for PDFs, each key field's evidence must appear in the text layer, and the value must appear in its evidence. This catches values the model made up; both directions are tested on real generated PDFs. Scans have no text layer, so they rely on confidence.
- **Cost:** integer micro-USD. USD per million tokens is numerically micro-USD per token. Each fallback hop is priced at its own model's rate. ₹ comes from a configured `USD_INR`, which is labelled an assumption.
- **Cache and rate limit:** the cache key is (sha256, model, prompt version). The limiter is in-process: a concurrency cap plus a 60 s sliding window, tested with a fake clock.

## The service ([app.py](../../services/invoice-extractor/src/invoice_extractor/api/app.py), [store.py](../../services/invoice-extractor/src/invoice_extractor/db/store.py), [outbox.py](../../services/invoice-extractor/src/invoice_extractor/outbox.py), [0001_init.sql](../../services/invoice-extractor/migrations/0001_init.sql))

- **Storage** (decision 30): own schema `extractor` in the shared Postgres, plain SQL through psycopg 3, and a ~60-line migration runner with an advisory lock. The test races two runners on an empty database and each file is applied once.
- **A paid answer is never lost:** the extraction row commits before the invoice row.
- **Duplicate bills are the database's job:** a **partial unique index** on (GSTIN, FY, normalised number), for live invoices only.
  - A later upload of the same bill is stored with `duplicate_of` set and goes to review.
  - Rejecting the original frees the key.
  - Even a raw `INSERT` that skips the application's check fails with `UniqueViolation` (tested).
- **Approve = status change + outbox row in one transaction** (decision 31).
  - The sender claims rows with `FOR UPDATE SKIP LOCKED` and a lease, and POSTs outside the transaction.
  - It retries 5xx with jittered backoff and records an outcome only if its claim is still the latest.
  - Together with recon-engine's idempotent `POST /payables` (step 5), at-least-once delivery records each payable once. Tested with a mock recon-engine: down, then up, then a simulated crash-and-redeliver.
- **Windows detail:** psycopg's async mode can't use Windows' default event loop. The entry point and the tests use a Selector loop; Linux and Docker are unaffected.

## Measured this session

- Invoice generation, 50 invoices with the defaults: **2.06 s** wall time, including `uv run` startup (43 PDFs, 7 scans, 18 problems, 996 KB). Machine M1, recorded in DOCUMENTATION §13.
- Tests: **268 Python** (from 79) and 96 Rust; 14 of the Python tests run against a real Postgres.
- No accuracy, cost or latency numbers yet: those come from step 6's paid runs.

# What an interviewer might ask

**Design**
1. *Why not ask the LLM whether the invoice is valid?* Validity is arithmetic and lookup with one right answer. Code can be unit- and property-tested; a model can't. The model's job shrinks to reading, which is where it is strong. The prompt even forbids correcting values, so errors reach the rules.
2. *How do you know the model didn't hallucinate a value?*
   - For PDFs, the evidence check against the text layer.
   - Per-field confidence, with anything below `high` going to review.
   - The GST rules, which catch inconsistent numbers.
   - The weak spot to own: on scans only confidence protects you, and self-rated confidence may be miscalibrated. Step 6 measures calibration (decision 29).
3. *Why an outbox rather than calling recon-engine inside approve?* A synchronous call either blocks approval while recon is down or loses the payable if it fails after the commit. The outbox makes "approved" and "queued" one atomic fact. Delivery is at least once, and the idempotent receiver makes it a single payable (decision 31).
4. *Why is duplicate detection in the database?* Two concurrent uploads can both pass an application check. The partial unique index is the last word. It excludes rejected and already-flagged rows, so rejecting the original frees the key.

**Testing**

5. *How do you test LLM code without calling the LLM?*
   - A `Provider` protocol with `FakeProvider` built from the answer key.
   - A stub SDK client for every stop reason and HTTP error.
   - The real Anthropic call is exercised only by the eval, with a spend estimate first.
6. *How did you know your test data was right?* An independent checker over 40 seeds found three bugs in the generator's answer key ([J-013](../ENGINEERING_JOURNAL.md#j-013-the-invoice-generators-answer-key-had-invoices-with-two-problems)). The extractor's rules then reproduced exactly the injected flags.

**Operations**

7. *What does one invoice cost, and how do you keep it bounded?*
   - Cost is computed per call in integer micro-USD and logged; the cache means the same file is never paid for twice.
   - A rate limiter caps concurrency and requests per minute.
   - Real numbers come from step 6; quoting one now would be invented.
8. *What if the model refuses?* `stop_reason` is checked first. A server-side fallback retries on another model. A remaining refusal goes to review with its tokens still costed, and an outage returns 503 with `Retry-After` and stores nothing.

**Trade-offs to own**

9. *What's weak?*
   - The data is synthetic only.
   - Extraction runs inline in the upload request, so latency is the model's latency.
   - Rates aren't checked against HSN codes or the September 2025 slab changes, and the generator still uses 12% and 28% (§16).
   - Concurrent uploads of the *same* file can both call the model.
