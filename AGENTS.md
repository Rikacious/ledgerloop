# LedgerLoop contributor guide

LedgerLoop automates bookkeeping for Indian small businesses and D2C sellers. The reconciliation engine flags settlement, fee, refund, and bank discrepancies with their monetary impact. The LLM-backed invoice extractor validates GST purchase invoices and sends approved payables to the reconciliation engine. It is a backend and systems portfolio project. Favor clear, correct designs the developer can explain in an interview.

## Where to start

- Read [the build plan](docs/BUILD_PLAN.md) for scope, week order, and each week's Definition of Done. Check the [journal session log and week reviews](docs/ENGINEERING_JOURNAL.md#session-log) against recent Git history before choosing the next task. Meet a week's Definition of Done and record its review before moving on, unless the developer directs otherwise.
- Use the [technical documentation](docs/DOCUMENTATION.md) for the system as built, the [README](README.md) for quick start and demo instructions, and the [CI workflow](.github/workflows/ci.yml) for the current checks.
- `services/recon-engine` is the Rust reconciliation API and worker (axum, Tokio, sqlx, serde, thiserror/anyhow, tracing). `services/invoice-extractor` is the Python FastAPI/Pydantic v2 extractor. `tools/datagen` generates synthetic data and ground truth. `tools/eval` scores reconciliation, payables, and extraction. `web` is the React/TypeScript dashboard behind nginx.

## Project conventions

- Represent money in integer paise (`i64` / PostgreSQL `BIGINT`). Never use floating point for money. Document every rounding rule in `docs/DOCUMENTATION.md`.
- Store timestamps in UTC (`timestamptz`). Use IST calendar days (`Asia/Kolkata`) for business dates and settlement windows.
- Use PostgreSQL 16 via Docker Compose. Keep reconciliation migrations in `services/recon-engine/migrations` and manage them with sqlx-cli.
- Read LLM API keys from environment variables. Keep local secrets in the ignored `.env` and update `.env.example` when configuration changes. Get approval before spending on a paid model evaluation.
- Use synthetic test data from `tools/datagen` unless the developer directs otherwise. Mask personal data in any real invoice or statement before use. Never commit unmasked real data.
- Work in small steps with passing checks and clear commits. For non-trivial schema, matching, concurrency, or library decisions, present two or three options with trade-offs and let the developer choose. Agree on core matching changes before implementation, briefly explain non-obvious code as you write it, and record decisions in the Design decisions section of `docs/DOCUMENTATION.md`.
- Use measured results only. Record the command, dataset size, machine, and date in the Results section before citing benchmark or accuracy figures in docs or CV bullets. Label synthetic results and identify the model used for extraction results.
- Push only with explicit developer approval.

## Verification

- Rust (stable, minimum 1.94), from `services/recon-engine`: use `cargo fmt` to format changes. A Rust step is complete once `cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings`, and `cargo test --locked` pass. Set `DATABASE_URL` to a development PostgreSQL instance for integration tests.
- Python (3.11+, uv workspace), from the repository root: `uv sync --locked`, `uv run ruff check .`, `uv run ruff format --check .`, and `uv run pytest`. Set `TEST_DATABASE_URL` for the extractor's PostgreSQL integration tests.
- Web (Node 22 in CI), from `web`: `npm ci`, `npm run lint`, `npm test`, and `npm run build`.
- CI runs `scripts/eval_smoke.sh` against a running reconciliation API and prints precision and recall per anomaly type. For an end-to-end synthetic demo, use `bash scripts/demo.sh` or `bash scripts/demo.sh --no-load` to exercise the dashboard's Data page. On Windows, use Git Bash for the demo.

## Documentation and session wrap-up

Maintain all three documentation deliverables throughout development.

- **Engineering journal.** Draft an entry for a bug or failing test that took longer than about 15 minutes or needed more than one attempt, a changed design or approach, a performance/correctness/data-quality issue, or unexpected tool/library/API behavior. Use the journal template, assign the next J-number, quote exact errors where present, include dead ends and alternatives, and use measured before/after figures. Ask the developer for missing facts and get approval before saving a new entry. Update the index with each entry.
- **Technical documentation.** Update `docs/DOCUMENTATION.md` in the same change as a completed feature or a change to an API, schema, configuration value, or algorithm. For a documentation sync, compare recent code history with the last documentation update and review the relevant diffs. Update affected sections and the last-updated date. Remove TODO comments when their sections are complete and keep TODOs for unbuilt work. Keep Results limited to measurements from commands actually run.
- **Session close.** Review any unrecorded journal issues, add a session log row with the date, work done, blockers, and next task, and sync the technical documentation. If a build-plan week ended, check its Definition of Done and write a Week review with any carryover.
- **Daily report.** At the end of each work session, including multiple sessions on the same day, add the next `NNN-YYYY-MM-DD-<topic>.md` under `docs/daily-reports/` and update its index. Include date, build-plan week, commit range, and the CI run link when changes were pushed. Explain the system context, what was built, why each choice was made, and the alternatives considered. Link to relevant files with relative paths. Include 6–10 interview questions with short answers, grouped by theme, and at least one trade-off or weak spot with relevant journal links. For planning-only or similarly light sessions, ask whether to write a short report or skip it.
- Run `uv run ruff format --check .` during wrap-up, commit the session documentation, and report the next build-plan task. When the developer requests review before committing, leave the changes uncommitted until approved. Follow the same workflow for requests such as “wrap up” or “let's stop here.”
- The original Claude command recipes are in [`.claude/commands`](.claude/commands) for reference. In Codex, follow the workflows above when asked to journal an issue, sync docs, or close a session.
