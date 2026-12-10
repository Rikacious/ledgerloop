# Daily report 007: No API budget, so a local model measures the extractor

- **Date:** 2026-12-09
- **Build-plan week:** 4 (step 6, the Definition of Done)
- **Commits:** `96354ab`, plus this session-end docs commit
- **CI:** pushed; [run 48323026602](https://github.com/Rikacious/ledgerloop/actions/runs/48323026602) green

# What was built, and why

## The big picture

Week 4's last box was an accuracy report for invoice extraction, planned as a paid Claude run. There is no budget for any API, so the same pipeline now runs on a **local vision model through Ollama**, and the report was produced from it. Only the box that turns a document into JSON changed. The rules, the evidence check, the review decision, the cost accounting and the scorer are the same code that serves Claude.

```
invoice PDF / scan ─► Provider ─────────────► extraction JSON ─► GST rules ─► review decision
                      ├ AnthropicProvider (paid, default; unmeasured)          (unchanged)
                      ├ OllamaProvider    (local, ₹0)  ◄── measured today
                      └ GeminiProvider    (free tier, synthetic data only)
                      chosen by make_provider(LLM_PROVIDER)
```

## The Ollama provider ([ollama_provider.py](../../services/invoice-extractor/src/invoice_extractor/extract/ollama_provider.py))

- **What:** plain HTTP to Ollama's `POST /api/chat`.
  - **Request:** the same system prompt as Claude, with `format` set to the extraction JSON schema, so decoding is constrained to it. Temperature 0 and seed 0, so a re-run gives the same answer.
  - **Errors:** mapped to the pipeline's existing kinds. A 404 is `config`, with the `ollama pull` command to run. Timeouts and 5xx are `unavailable`, an output-length stop is `truncated`, and a schema-invalid reply is `invalid_output`.
- **PDF input:** Ollama takes images, not PDFs, so a PDF goes as its **text layer plus each page rendered to PNG** (pypdfium2, 110 dpi). The text gives exact characters; the image gives the layout (which number sits in which column).
  - **Rejected:** text only, which loses the table structure.
  - **Rejected:** images only, which makes a 7B model read every digit off pixels.
  - The chosen mode is also closest to what Claude receives for a PDF.
- **The model:** `qwen2.5vl:7b` (Q4_K_M, 5.7 GB). It's the strongest of the small vision models at documents and following a schema. It doesn't fit the 6 GB GPU with a 16k context, so Ollama runs half of it on the CPU. That costs latency, not accuracy.
  - **Rejected:** 3–4B models that would fit in VRAM. They're faster, but weaker at exactly what is being measured.

## The Gemini provider, free tier only ([gemini_provider.py](../../services/invoice-extractor/src/invoice_extractor/extract/gemini_provider.py))

- **What:** google-genai with `response_json_schema`. Errors map like the others: a 429 is `unavailable`, a safety block is `refused`, a `MAX_TOKENS` stop is `truncated`.
- **Why it's restricted:** Gemini's free-tier terms say prompts may be used to improve Google's products. So it's allowed for this synthetic set only, and `invoice-eval` refuses `--gemini-tier paid`.
- **Not run:** it needs a free `GEMINI_API_KEY` in `.env`.

## Choosing a provider, and zero cost ([providers.py](../../services/invoice-extractor/src/invoice_extractor/extract/providers.py), [cost.py](../../services/invoice-extractor/src/invoice_extractor/extract/cost.py))

- **Choosing:** `make_provider(settings)` picks from `LLM_PROVIDER` and imports each SDK lazily. A service that runs Ollama doesn't load the Anthropic or Google SDK.
- **Zero cost:** a hop whose model starts with `ollama/` or `gemini-free/` costs 0. The prefix is set by the provider, not typed by a user. A paid Gemini model (`gemini/…`) has no price, so it shows as *unknown* instead of silently as free.

## Running the eval ([invoices.py](../../tools/eval/src/recon_eval/invoices.py))

- **New options:** `invoice-eval run --provider ollama`. The spend cap applies only to the paid provider. Concurrency defaults to 1 for Ollama, because one local GPU gains nothing from parallel calls.
- **The run:** 60 held-out invoices took 254 minutes of wall time, but that includes a 92-minute laptop sleep. Windows' power log shows the lid closed during `invoice_039.pdf`, which read 5,644 s. Its line was deleted and the file re-run with `--resume`. It took 144 s and gave an identical extraction, so every latency in the report is a real one.
- **Not done on purpose:** the 2-invoice smoke test had already shown the date problem, but the prompt was **not** changed before the full run. Tuning on the held-out set would make the number meaningless.

## The results (DOCUMENTATION §13)

| Metric | Value |
|---|---|
| Field accuracy | 88.5% (4,575 / 5,172); key fields 80.7% |
| Sent to review | 95.0% (57 / 60); recall 100% |
| Slip-through (wrong field, marked ready) | **0** |
| Latency per invoice | p50 113.1 s, p95 400.4 s |
| Cost | ₹0 |

**What the misses are.** A script compared the raw output with the answer key. Two patterns explain most of them:
- **Dates:** all 44 wrong dates are the right date, copied in its printed format (`02/11/2026`, `02 Nov 2026`) instead of YYYY-MM-DD. The pipeline doesn't guess what `02/11` means, so each went to review as `unreadable_value`.
- **Tax heads:** on inter-state invoices the model filled the CGST and SGST columns, which aren't printed, on 245 lines with the IGST amount itself. All 141 intra-state lines are right. The GST rules (intra-state means CGST + SGST, inter-state means IGST) flagged it.

**So:** the safety layer worked, and no wrong invoice was marked ready to approve. But 95% going to a person means this model automates almost nothing as it stands.

# What an interviewer might ask

**Design**
1. *How did a budget change not turn into a rewrite?* The LLM sits behind a `Provider` interface with one method and a fixed set of error kinds. Adding Ollama was a new class plus a factory. The pipeline and the scorer didn't change, so the numbers are comparable to a future Claude run.
2. *Why send a PDF as text plus images instead of one or the other?* The text layer gives exact characters with no OCR errors. The image gives the table structure the text dump loses. A 7B model is weakest at reading digits off pixels, so giving it the text plays to its strengths.
3. *Why is Gemini allowed for synthetic invoices only?* Its free tier may use prompts to improve the vendor's products. Real invoices carry supplier GSTINs, names and amounts, which is personal and commercial data, so they can't go there.

**Testing**
4. *Your model gets 11.5% of fields wrong. Why is that acceptable?* It isn't acceptable for automation, but it's safe. Slip-through is 0: every invoice with a wrong field went to review, because dates must parse and tax heads must match the supply type. **Trade-off to own:** a 95% review rate means a person still reads nearly every bill. And Claude's accuracy, which the service defaults to, is unmeasured ([J-019](../ENGINEERING_JOURNAL.md#j-019-no-api-budget-the-extraction-eval-moved-to-a-local-model)).
5. *You knew about the date problem after two invoices. Why not fix the prompt?* Those two invoices are part of the held-out set. Changing the prompt after looking at them is tuning on the test set. Both errors are systematic, and a deterministic step (parse day-first dates; zero a head the invoice doesn't print) would fix them, but it has to be validated on a new seed.
6. *How do you know the date misses aren't wrong dates?* A script parsed each of the 44 strings as day-first and compared it with the answer key: 44 of 44 equal, 0 different. Measured, not assumed.

**Operations**
7. *Is ~2 minutes per invoice usable?* For a nightly batch of a small business's bills, yes. For an interactive upload, no. Half the model runs on the CPU of a 6 GB laptop GPU; a GPU that holds the whole model would cut it, but that isn't measured here.
8. *Something went wrong mid-run. How did you notice and handle it?* Progress slowed to 3 invoices in 98 minutes. One latency read 5,644 s against ~100 s for the rest, and Windows' power log showed the lid had closed. That one invoice was re-run with `--resume`: 144 s, identical extraction. Separately, Ollama's default CUDA 13 runner crashed on this GPU, and forcing the CUDA 12 runner fixed it (DOCUMENTATION §10).

**Process**
9. *How do you keep an eval honest when you can't run the real thing?* Say exactly what was measured: model, quantisation, runner, machine, dataset seed and date. Keep "Claude: unmeasured" in the docs, and don't put a number where there isn't one.
