# Daily report 001: Week 0 foundation

- **Date:** 2026-12-07
- **Build-plan week:** 0
- **Commits:** `9f8e95e` … `5198874`
- **CI:** [run 47763558288](https://github.com/Rikacious/ledgerloop/actions/runs/47763558288), green

# What Week 0 built, and why

## The big picture

Week 0 adds no business logic. It builds the foundation and proves that every connection works:

```
docker compose up ──► db (Postgres 16) ◄── healthcheck: pg_isready
                  └─► api (Rust) ──waits for db healthy──► connects ► runs migrations ► serves /health
git push ──► GitHub Actions ──► Rust job (fmt, clippy, tests vs a real Postgres) + Python job (ruff, pytest)
```

Each later week adds features on top of this. A broken foundation in Week 3 would be much harder to debug than one tested now.

## The Rust service, piece by piece

**Library plus binary split** ([lib.rs](../../services/recon-engine/src/lib.rs), [main.rs](../../services/recon-engine/src/main.rs))
- The router is built by `app(state)` in the library.
- `main.rs` only reads config, connects to the database and starts the server.
- **Why:** the tests build exactly the same router and call it in-process with `oneshot`. No port, no running server, no flaky network. What the tests check is what runs in production.

**`AppState { pool }`**
- Each handler gets a clone of the state. `PgPool` is a pointer to shared data internally (an `Arc`), so cloning it is cheap and every request shares one pool.
- A connection pool exists because opening a Postgres connection takes a TCP handshake, TLS and authentication. You don't want to pay that on every request.

**`/health`** ([health.rs](../../services/recon-engine/src/routes/health.rs))
- Runs `SELECT 1` and returns 200 if it works, 503 if not.
- **Why it checks the database:** a process that is up but can't reach its database can't do any work.
- **Why 503 arrived in 2.9 s:** the pool's `acquire_timeout` is 3 s. Without that limit, a health check could hang for as long as the TCP connect timeout allows.

**Config** ([config.rs](../../services/recon-engine/src/config.rs))
- Settings come from environment variables, following the 12-factor app approach: the same image runs anywhere with different config.
- If `DATABASE_URL` is missing, the service stops at startup with a clear error, instead of failing confusingly later.
- `Config` deliberately has no `Debug` implementation. The URL contains the database password, and if `Config` could be printed, a single `{:?}` in a log line would leak it.

**Startup order in `main`:** load env, start logging, connect to the database, run migrations, bind the port, serve.
- Migrations run *before* the port opens, so the service never accepts requests against an old schema.

**Migrations**
- `sqlx::migrate!()` embeds the SQL files into the binary at compile time, so the binary and its schema always match.
- [build.rs](../../services/recon-engine/build.rs) exists because Cargo doesn't know about those files. Without it, adding a new migration wouldn't trigger a rebuild, and the binary would silently ship the old set.
- Running migrations at startup is safe with several instances because sqlx holds a Postgres advisory lock while migrating.

**Graceful shutdown**
- On Ctrl-C or SIGTERM (what `docker stop` sends), the server stops accepting connections and lets in-flight requests finish.
- This will matter in Week 3, when a killed worker could otherwise leave a job half-done.

**Tests** ([tests/health.rs](../../services/recon-engine/tests/health.rs))
- `#[sqlx::test]` creates a throwaway database for each test, so tests can't pollute each other.
- The 503 test uses `connect_lazy` against port 1, where nothing listens. That gives a fast, reliable "database down" without stopping anything.

## Docker

- **The compose file's `depends_on: condition: service_healthy`:** without the condition, compose starts the API as soon as the db *container* starts, which is before Postgres accepts connections. The API would then crash on startup some of the time.
- **Multi-stage Dockerfile:** the build stage has the whole Rust toolchain, about 1.5 GB. The runtime stage is a slim Debian image with only the binary and the CA certificates it needs for TLS. The result is a smaller image with less attack surface.
- **Non-root user:** if the process is compromised, the attacker isn't root inside the container.
- **BuildKit cache mounts:** keep downloaded crates and compiled dependencies between builds, so a code-only change doesn't recompile everything.

## Python, CI and repo hygiene

- **uv workspace:** one lockfile for all Python packages, so CI installs exactly the versions you tested with (`--locked`). `datagen` is a placeholder because pytest exits with an error when it finds no tests.
- **CI runs a real Postgres** as a service container. The integration tests run against the same database as production, not a mock.
- **`--locked` and `-D warnings`:** CI fails if the lockfile is out of date or if clippy warns about anything.
- **`.gitattributes eol=lf`:** on Windows, git can convert line endings to CRLF. The Linux CI would then see every file as "unformatted". This one line prevents a confusing failure.

---

# What an interviewer might ask

**Design choices**
1. *"Why run migrations at startup? Would you do that in production?"*
   - Good for a small service: one deploy step, and the schema always matches the binary.
   - The risk is long or locking migrations with many replicas: every replica waits on the lock, and a slow `ALTER TABLE` blocks the rollout.
   - At scale, I'd run migrations as a separate pre-deploy job and keep them backward-compatible (expand, then contract).
2. *"Your health check depends on the database. What could go wrong?"* **This is the best question to prepare.**
   - In Kubernetes, if this is the *liveness* probe, a database outage makes every pod fail it. Kubernetes restarts them all, which causes a restart storm and fixes nothing.
   - The right design is two endpoints: `/livez` (is the process alive, no dependencies) and `/readyz` (can it serve, checks the database). Readiness failure only takes a pod out of load balancing.
   - Saying this unprompted shows production awareness.
3. *"Why Rust for this?"*
   - Predictable memory and throughput for the 1M-order benchmark.
   - The type system: `i64` paise instead of floats, and exhaustive `match` on states.
   - Be honest about the cost: compile times and a slower iteration loop.
4. *"Why sqlx and not an ORM?"*
   - Matching logic is SQL-heavy (window queries, `COPY`, `SKIP LOCKED`). I want to see and tune the SQL, not have it generated.
   - sqlx can still check queries at compile time.

**Testing**
5. *"Why test against a real Postgres instead of mocking the database?"*
   - Mocks can't catch wrong SQL, constraint violations or transaction behaviour, and correctness depends on exactly those.
   - The cost is slower tests that need Docker. sqlx's per-test databases keep them isolated.
6. *"How does `#[sqlx::test]` keep tests independent?"*
   - It creates a fresh database per test and applies the migrations to it, so tests can run in parallel without sharing state.

**Operations**
7. *"What happens when you `docker stop` the API during a request?"*
   - SIGTERM, then graceful shutdown: no new connections, in-flight requests finish.
   - Docker sends SIGKILL after 10 s if the process is still running.
8. *"Why a 3-second acquire timeout? What's the trade-off?"*
   - Too short: false 503s when the pool is merely busy under load.
   - Too long: health checks and requests hang during an outage.
   - 3 s is a starting value; it should be tuned against measured p99 latency.
9. *"How do you keep the database password out of logs?"*
   - `Config` can't be printed, credentials come from environment variables, and `.env` is git-ignored.
   - Be ready for: "the compose file has a password in it." Answer: local development credentials only. Real deployments use a secrets manager.

**Process**
10. *"Tell me about a problem you hit."* This is [J-001](../ENGINEERING_JOURNAL.md#j-001-sqlx-cli-refused-to-install-on-rustc-191), a small but real STAR story:
    - **Situation:** the install broke on a version mismatch.
    - **Task:** pick a toolchain strategy.
    - **Action:** found the hidden local-vs-CI clippy drift as well, and weighed pinning against upgrading.
    - **Result:** upgraded to Rust 1.100.1 and sqlx 0.9; CI green on the first run.
    - The best part to tell is the insight: a compiler version is a dependency too.

**A weak spot to own if asked:** the Rust toolchain isn't pinned, so CI could someday fail on a new clippy lint that doesn't fire locally. You chose that knowingly to stay on current versions, and it's recorded in the design decisions. Interviewers respect a trade-off that is written down more than one that went unnoticed.
