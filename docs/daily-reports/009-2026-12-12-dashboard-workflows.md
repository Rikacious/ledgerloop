# Daily report 009 — From dashboard overview to reconciliation and review

- **Date** 2026-12-12, reconstructed from Git on 2026-12-30
- **Build-plan week** 5 follow-up
- **Commits** [`f743c88` through `c742e26`](https://github.com/Rikacious/ledgerloop/compare/07faf52...c742e26)
- **CI** Rust, reconciliation eval, Python, and web jobs passed. [Run 50234248283](https://github.com/Rikacious/ledgerloop/actions/runs/50234248283)

## What was built, and why

A reviewer can sign in, import orders, settlements, and bank statements, upload invoices, start a reconciliation, and then work through exceptions and invoice reviews. The dashboard uses the existing APIs through nginx and shows the history of review actions. The [dashboard documentation](../DOCUMENTATION.md#711-dashboard) already covers the finished workflow, and [design decisions 40–43](../DOCUMENTATION.md#14-design-decisions) record the alternatives considered.

| Work | Implementation and trade-off | Commits |
| --- | --- | --- |
| Lint and test the dashboard | TypeScript and oxlint check the frontend, with warnings treated as errors. ESLint's TypeScript parser was incompatible with the project's TypeScript version. [`useLoad`](../../web/src/useLoad.ts) now keys requests, derives loading state from the current key, and aborts superseded requests. Testing Library exercises pages against a fake of both APIs. | `f743c88` |
| Navigate and inspect problems | Overview links to filtered Exceptions, and Invoices shows suppliers and review reasons. Filters live in the URL, and native dialogs handle focus and Escape. React Router and plain CSS keep the added dependencies small. The UI translates stable API codes to readable labels and displays timestamps in IST. The APIs supply multiple exception statuses and review queue summaries. | `c4e3cf9`, `419e287`, `76a99b9`, `da6b9c8`, `d0eb1f0` |
| Review with a recorded actor | [nginx](../../web/nginx.conf) protects the dashboard and both proxied APIs with a shared Basic Auth account and overwrites `X-Reviewer` with the authenticated username. The invoice panel supports header corrections, approval, rejection with a reason, and history. The exception panel saves status, assignee, and notes, and displays the actor separately from the assignee. Proxy-supplied identity avoids trusting a reviewer name typed in the browser. The shared account has no roles, and directly exposed API ports sit outside this boundary. | `f7ea54a`, `91d1716`, `48ef698`, `1bd3c7e`, `57fb4dc` |
| Import and track reconciliations | The [Data page](../../web/src/pages/Data.tsx) accepts CSVs, requires an account for bank statements, reports duplicates and rejected rows, and lists recent imports and runs using newest-first keyset pagination. The job ID lives in the URL so polling resumes on refresh. Polling reuses the jobs endpoint and avoids adding a streaming connection. | `3961c67`, `9d11cad` |
| Upload invoices and prepare the demo | The [Invoices page](../../web/src/pages/Invoices.tsx) uploads files sequentially and reports each result. Extraction happens during each request, so serial uploads give clear per-file feedback and limit concurrent calls. The [demo script](../../scripts/demo.sh) with `--no-load` generates fixtures, starts the stack, seeds payables, and leaves CSV imports, invoice uploads, and the reconciliation run to the reviewer. | `f3496d6`, `9d11cad`, `c742e26` |

### The upload failure

A 1.6 MB settlements CSV received HTTP `413` from nginx at its default 1 MB request-body limit. The request never reached the recon-engine import handler. `f3496d6` configured a 200 MB limit on the reconciliation proxy and 10 MB on the extractor proxy, matching the application defaults. It also set the extractor proxy's read timeout to 180 seconds for synchronous model calls. The commit for `--no-load` records that loading the demo through nginx produced the same figures as the scripted load. [Session log](../ENGINEERING_JOURNAL.md#session-log) · [Decision 43](../DOCUMENTATION.md#14-design-decisions)

### Verification

- Local web checks passed with `npm run lint`, `npm test` (58 tests), and `npm run build`. [App tests](../../web/src/App.test.tsx) cover filters, review reasons, corrections and approval, rejected approvals, rejection, and exception history. [Data tests](../../web/src/Data.test.tsx) cover multipart imports, duplicate and failed imports, job polling and resumption, and sequential invoice outcomes.
- Local Rust formatting and Clippy passed. `cargo test --locked --lib --test matcher_fixtures --test matcher_props` passed 70 tests. Ruff lint and formatting passed. The Python generator and eval subset that could run locally passed 101 tests. Git Bash syntax checks passed for the demo and nginx startup scripts.
- The full local Rust suite stopped at the PostgreSQL health test because no test database was available. The full local Python run stopped during collection when Windows denied access to Pillow's `_imaging` DLL. The CI run above passed the PostgreSQL-backed suites for the same code. Their coverage includes [import pagination](../../services/recon-engine/tests/imports.rs), [run pagination](../../services/recon-engine/tests/recon_runs.rs), [exception actors](../../services/recon-engine/tests/workflow.rs), and [reviewer precedence and invoice history](../../services/invoice-extractor/tests/test_service.py).
- The sign-in behavior and demo parity were checked on the running stack during the original work, as recorded in `48ef698`, `1bd3c7e`, and `c742e26`. This review checked those claims against the proxy, service, and script code. Docker was unavailable for a fresh end-to-end run.

## What an interviewer might ask

**Design**

1. *Why keep filters in the URL?* Reviewers can bookmark a queue, share it, and use normal browser navigation. The API's keyset cursor handles paging through the current filter.
2. *Why use a separate actor field on exception events?* The assignee owns the work. The actor is the person who changed it. Storing both makes the history queryable and preserves each meaning.
3. *Why poll for reconciliation progress?* `GET /jobs/{id}` already exposes status, attempts, and the last failure. The URL stores the ID so a reload can resume polling without starting another job.

**Testing**

4. *How do you know corrections send the right data?* The fake API captures the PATCH payload. The test checks that it includes changed and flagged fields, with reviewer identity supplied by the proxy separately.
5. *What can the component tests tell you about uploads?* They check multipart fields, sequential requests, and how the UI presents duplicates and failures. Proxy size limits and authentication require the running stack.

**Operations and process**

6. *What stops a dashboard user from claiming another name?* nginx replaces the incoming reviewer header before forwarding the request. This protection depends on requests passing through nginx. The shared demo account and direct service ports are limits to own.
7. *How did you isolate the upload failure?* The commit records that nginx returned `413` before the request reached recon-engine. Compare the proxy and application limits when diagnosing an upload failure. [Journal session log](../ENGINEERING_JOURNAL.md#session-log)
8. *What does `--no-load` make possible?* It prepares repeatable synthetic fixtures and payables, leaving the browser workflow available for a demonstration or screen recording. The README GIF is still open.
