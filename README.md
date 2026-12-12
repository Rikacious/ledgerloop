# LedgerLoop

Automated bookkeeping for Indian small businesses: **payment reconciliation** and **GST invoice extraction**.

> **Status:** weeks 0–5 of the [build plan](docs/BUILD_PLAN.md) are built. The invoice extractor's accuracy on a real LLM hasn't been measured yet (it needs a paid run); everything else is measured in [Results](docs/DOCUMENTATION.md#13-results).

## Why

Small businesses and online sellers get paid through UPI, payment gateways and marketplaces. Those payments rarely line up neatly with orders and bank credits. Staff match them by hand, so missing settlements, fee overcharges and duplicate refunds often go unnoticed. Supplier invoices are typed into accounting software by hand, and duplicate bills get paid. LedgerLoop automates both jobs and shows the rupee value of every discrepancy.

## Components

| Component | What it does | Stack |
|---|---|---|
| `services/recon-engine` | Matches orders, gateway settlements and bank statements; raises exceptions with ₹ impact | Rust, axum, PostgreSQL |
| `services/invoice-extractor` | Extracts and validates GST invoices; sends approved payables to the recon engine | Python, FastAPI, LLM |
| `tools/datagen` | Generates realistic synthetic data with injected anomalies and ground truth | Python |
| `web` | Dashboard: overview figures, exceptions with filters and history, the invoice review queue with reasons | React |

## Documentation

- [Technical documentation](docs/DOCUMENTATION.md)
- [Engineering journal: problems and how they were solved](docs/ENGINEERING_JOURNAL.md)
- [Build plan](docs/BUILD_PLAN.md)

## Demo

One command, on synthetic data, with no API key (the invoice extractor runs in fake mode):

```sh
bash scripts/demo.sh             # then open http://localhost:3000
bash scripts/demo.sh --no-load   # or load it yourself, in the dashboard
```

On Windows, run it from Git Bash. In PowerShell, `bash` starts WSL, whose `docker` may not be connected to Docker Desktop (it failed with `Failed to initialize: protocol not available`); use `& "C:\Program Files\Git\bin\bash.exe" scripts/demo.sh` instead.

It generates orders, gateway settlements, bank statements, supplier payables and GST invoices; starts the whole stack; loads everything; approves two invoices; and runs a reconciliation. The dashboard asks for a sign-in: user `reviewer`, and the password the script prints at the end (or `DASHBOARD_PASSWORD` from `.env`). Signed in, you can approve, correct or reject invoices and work through exceptions; each action is recorded under your name. With `--no-load` the script stops after generating the files and starting the stack, and prints which files to import on the Data page, which invoices to upload, and when to run the reconciliation: the whole cycle in the browser, with the same result. About 40 s once the images are built. Details: [Setup and running](docs/DOCUMENTATION.md#10-setup-and-running).

![Dashboard overview: money at risk, match rates, and open problems grouped by area with the amount at stake](docs/img/dashboard.png)

## Quick start

Requires Docker Desktop. Development also needs Rust ≥ 1.94, sqlx-cli and uv; see [Setup and running](docs/DOCUMENTATION.md#10-setup-and-running).

```sh
docker compose up --build -d          # Postgres 16 + recon-engine API (migrations run on startup)
curl http://localhost:8080/health     # {"db":"ok","status":"ok"}
```

Run the tests:

```sh
cp .env.example .env
cd services/recon-engine && cargo test     # needs the db container running
cd ../.. && uv sync && uv run pytest
```
