# LedgerLoop

Automated bookkeeping for Indian small businesses: **payment reconciliation** and **GST invoice extraction**.

> **Status:** in development. See [docs/BUILD_PLAN.md](docs/BUILD_PLAN.md).

## Why

Small businesses and online sellers get paid through UPI, payment gateways and marketplaces. Those payments rarely line up neatly with orders and bank credits. Staff match them by hand, so missing settlements, fee overcharges and duplicate refunds often go unnoticed. Supplier invoices are typed into accounting software by hand, and duplicate bills get paid. LedgerLoop automates both jobs and shows the rupee value of every discrepancy.

## Components

| Component | What it does | Stack |
|---|---|---|
| `services/recon-engine` | Matches orders, gateway settlements and bank statements; raises exceptions with ₹ impact | Rust, axum, PostgreSQL |
| `services/invoice-extractor` | Extracts and validates GST invoices; sends approved payables to the recon engine | Python, FastAPI, LLM |
| `tools/datagen` | Generates realistic synthetic data with injected anomalies and ground truth | Python |
| `web` | Dashboard: match rate, open exceptions, invoice review queue | React |

## Documentation

- [Technical documentation](docs/DOCUMENTATION.md)
- [Engineering journal: problems and how they were solved](docs/ENGINEERING_JOURNAL.md)
- [Build plan](docs/BUILD_PLAN.md)

## Quick start

<!-- TODO: fill in once Week 0 is done -->
