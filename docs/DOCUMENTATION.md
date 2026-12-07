# LedgerLoop — Technical Documentation

> **Report 2 of 2.** Describes the system **as built**. Plans are in `BUILD_PLAN.md`; problems and fixes are in `ENGINEERING_JOURNAL.md`.
>
> **Version:** 0.1 · **Last updated:** YYYY-MM-DD

<!-- HOW TO MAINTAIN THIS FILE
- Update a section in the same change that alters the behaviour it describes.
- Each section starts with a TODO comment saying what belongs there. Delete the TODO once the section is filled; leave TODOs for parts not built yet.
- Results (section 13) contain measured numbers only, each with its command, dataset, machine and date.
-->

## Contents

1. [Overview](#1-overview)
2. [Business problem and value](#2-business-problem-and-value)
3. [Features](#3-features)
4. [Architecture](#4-architecture)
5. [Tech stack and why](#5-tech-stack-and-why)
6. [Data model](#6-data-model)
7. [Components](#7-components)
8. [API reference](#8-api-reference)
9. [Configuration](#9-configuration)
10. [Setup and running](#10-setup-and-running)
11. [Testing strategy](#11-testing-strategy)
12. [Evaluation methodology](#12-evaluation-methodology)
13. [Results](#13-results)
14. [Design decisions](#14-design-decisions)
15. [Security and privacy](#15-security-and-privacy)
16. [Limitations and future work](#16-limitations-and-future-work)
17. [Glossary](#17-glossary)

---

## 1. Overview

<!-- TODO: One paragraph. What LedgerLoop does, who it is for (small businesses, D2C sellers, CA firms), and the two components. -->

## 2. Business problem and value

<!-- TODO:
- How reconciliation and invoice entry are done manually today.
- What goes wrong: missed or short settlements, fee overcharges, duplicate refunds, duplicate supplier bills, hours of manual matching.
- How LedgerLoop addresses each one.
- Which metrics (section 13) show the value. Measured numbers only; label simulated data.
-->

## 3. Features

<!-- TODO: Bullet list of SHIPPED features only. Move items here from BUILD_PLAN.md as they are completed. -->

## 4. Architecture

<!-- TODO:
- Mermaid diagram of the system as built.
- One paragraph per component.
- Data flow: file upload → import → match → exceptions → report; invoice → extract → validate → review → payable.
-->

## 5. Tech stack and why

<!-- TODO: Fill as choices are made. -->

| Layer | Choice | Why this over alternatives |
|---|---|---|
| Recon service | | |
| Database | | |
| Background jobs | | |
| Extractor service | | |
| LLM provider | | |
| Dashboard | | |
| CI | | |

## 6. Data model

<!-- TODO:
- Mermaid `erDiagram`.
- A table per entity with its key columns.
- Money is stored as BIGINT paise; say so explicitly.
- List the constraints and indexes that enforce idempotency (file hash, natural keys) and the ones added for performance.
-->

## 7. Components

### 7.1 Ingestion

<!-- TODO: Supported formats (with a sample row each), validation rules, normalisation (dates, amounts, UTR), idempotency (file SHA-256 + natural keys), how rejected rows are reported. -->

### 7.2 Matching engine

<!-- TODO: Stages in order. For each: the rule, tolerances, how multiple candidates and ties are resolved, time and space complexity. -->

### 7.3 Many-to-one settlement matching

<!-- TODO: Problem statement (one bank credit = several settlements, no UTR), algorithm (day-batch totals first, then bounded subset-sum / meet-in-the-middle), caps and why, complexity, a worked example. -->

### 7.4 Fee validation

<!-- TODO: Formula (gross × MDR + 18% GST on fee), where rounding happens and which rule, tolerance, a worked example in paise. -->

### 7.5 Exceptions workflow

<!-- TODO: Exception kinds (map each to an anomaly type), severity rules, ₹ delta, statuses (open / in review / resolved / ignored), how a user resolves one. -->

### 7.6 Background jobs

<!-- TODO: Jobs table, how workers claim jobs (SELECT … FOR UPDATE SKIP LOCKED), leases and heartbeats, retries and backoff, what happens when a worker crashes. -->

### 7.7 Invoice extractor

<!-- TODO: Pipeline steps, model and provider interface, JSON schema of extracted fields, prompt design, caching by file hash, rate limiting, token and cost logging. -->

### 7.8 GST validation rules

<!-- TODO: Complete the table as rules are implemented. -->

| Rule | Why it matters | How it is checked |
|---|---|---|
| GSTIN format and check character | | |
| State code valid | | |
| CGST + SGST vs IGST by place of supply | | |
| Line items sum to total | | |
| Tax = taxable value × rate (± tolerance) | | |
| Invoice number ≤ 16 chars, unique per supplier per FY | | |

### 7.9 Payables integration

<!-- TODO: How approved invoices become payables in the recon engine, and how payables are matched against bank debits. -->

## 8. API reference

<!-- TODO: One row per implemented endpoint. Add request/response examples below the table for the important ones. -->

| Service | Method | Path | Purpose | Request | Response |
|---|---|---|---|---|---|
| | | | | | |

## 9. Configuration

<!-- TODO: Every environment variable. Never put real secrets here. -->

| Variable | Service | Default | Description |
|---|---|---|---|
| | | | |

## 10. Setup and running

<!-- TODO: Prerequisites, clone, `.env` from `.env.example`, `docker compose up`, run migrations, generate data, import, run a reconciliation, open the dashboard. Copy-pasteable commands. -->

## 11. Testing strategy

<!-- TODO: Unit tests, property-based tests (e.g. matcher invariants), integration tests against Postgres, the eval suite against ground truth, what runs in CI. -->

## 12. Evaluation methodology

<!-- TODO:
- How the synthetic data generator works and its parameters.
- Anomaly catalogue and injection rates.
- Ground-truth file format.
- Metric definitions (match the Metrics table in BUILD_PLAN.md).
- How the invoice test set was built (synthetic + masked real).
-->

## 13. Results

<!-- MEASURED NUMBERS ONLY. Label simulated datasets as simulated. -->

| Metric | Value | Dataset | Command | Machine | Date |
|---|---|---|---|---|---|
| | | | | | |

## 14. Design decisions

<!-- TODO: One row per significant decision, added when it is made. -->

| # | Decision | Alternatives considered | Why | Date |
|---|---|---|---|---|
| 1 | Money stored as integer paise | f64, decimal type | Exact arithmetic; matches how gateways round | |

## 15. Security and privacy

<!-- TODO: Secrets handling, API keys, masking of real invoices and statements, what data is logged, what is never stored. -->

## 16. Limitations and future work

<!-- TODO: Honest limits (CSV only, synthetic data, single tenant…) and next steps (live gateway APIs, double-entry ledger, Tally export…). -->

## 17. Glossary

| Term | Meaning |
|---|---|
| Reconciliation | Checking that money recorded in one system (orders) matches money in others (gateway settlements, bank) and explaining every difference |
| UTR | Unique Transaction Reference: the reference number banks assign to a NEFT / RTGS / IMPS / UPI transfer; appears in bank statements and settlement reports |
| MDR | Merchant Discount Rate: the fee a payment gateway charges the merchant, as a % of the transaction amount |
| Settlement (T+1 / T+2) | The gateway paying collected money, minus fees, into the merchant's bank account one or two working days after the transaction |
| GSTIN | 15-character GST identification number: 2-digit state code, 10-character PAN, entity number, the letter Z, and a check character |
| CGST / SGST / IGST | Intra-state supply: tax split equally into Central and State GST. Inter-state supply: Integrated GST |
| Place of supply | The location that decides whether a supply is intra-state or inter-state |
| Payable | Money the business owes a supplier |
| Paise | 1/100 of a rupee; all money in LedgerLoop is stored as integer paise |
