# LedgerLoop — Engineering Journal

> **Report 1 of 2.** A running record of every significant problem hit while building LedgerLoop: how it showed up, how it was investigated, and how it was solved. It is also the source for interview stories.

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
| | | | | | | |

## Session log

| Date | What got done | Blockers | Next step |
|---|---|---|---|
| | | | |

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

<!-- ====== EXAMPLE ENTRY: shows the expected depth. DELETE before the first real entry. ====== -->

### J-000 (EXAMPLE, delete): False mismatches from floating-point money

- **Date:** YYYY-MM-DD
- **Build-plan week:** 2
- **Component:** fee-check
- **Severity:** major
- **Time spent:** [h]

**Context**
Running the first fee check over a full month of synthetic settlements.

**Problem**
About [n] settlements were flagged as "excess fee" although the generator had injected none of them. Every flagged delta was ₹0.01–₹0.03.

**Investigation**
1. Suspected the tolerance was too tight; widening it hid the errors but would also hide real small overcharges (dead end).
2. Compared per-row fees: the generator computed fees in `f64` rupees, while the gateway file rounded each fee to paise.
3. Summing 10k `f64` values drifted from the paise-rounded total.

**Root cause**
Money was held as binary floating point, and rounding happened at a different step from the gateway's.

**Options considered**

| Option | Pros | Cons |
|---|---|---|
| Widen tolerance | One-line change | Hides real overcharges |
| `rust_decimal` | Exact decimal maths | Extra dependency; slower in hot loops |
| `i64` paise + explicit per-transaction rounding | Exact, fast, matches the gateway | Have to convert at the I/O boundary |

**Resolution**
Switched every money field to `i64` paise (`BIGINT` in Postgres). Fees are now rounded once per transaction (half-up), the same way the gateway does it. Commit `[hash]`.

**Verification**
False "excess fee" exceptions: [before] → 0. Recall on injected fee overcharges was unchanged at [x]%.

**Lesson / interview takeaway**
Money is never a float. Decide where rounding happens and copy the counterparty's rule; otherwise reconciliation reports noise instead of real losses.

<!-- ====== END OF EXAMPLE ====== -->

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
