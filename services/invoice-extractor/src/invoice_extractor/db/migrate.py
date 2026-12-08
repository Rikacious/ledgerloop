"""A small migration runner: plain SQL files, applied in name order, once each.

- `extractor.schema_migrations` records each applied file and its SHA-256; a changed file
  that was already applied is an error (edit by adding a new migration, never in place);
- each file runs in its own transaction, so a failing migration leaves nothing half-applied;
- a session-level advisory lock is held for the whole run, so two replicas starting at once
  apply each file once: the second waits, then finds nothing to do.

Why not Alembic: no ORM here (decision 30), and the migrations are hand-written SQL anyway.
"""

import hashlib
import logging
from pathlib import Path

import psycopg

log = logging.getLogger(__name__)

MIGRATIONS_DIR = Path(__file__).resolve().parents[3] / "migrations"
# Any constant works if it is unique among the database's advisory-lock users; recon-engine
# uses namespace 0x1ed6e7 for imports (decision 25).
LOCK_KEY = 0x0E_C7_0A_01


class MigrationError(RuntimeError):
    pass


async def migrate(conn: psycopg.AsyncConnection, directory: Path = MIGRATIONS_DIR) -> list[str]:
    """Apply pending migrations; return the names applied. `conn` must be in autocommit."""
    files = sorted(directory.glob("*.sql"))
    applied_now: list[str] = []
    await conn.execute("SELECT pg_advisory_lock(%s)", (LOCK_KEY,))
    try:
        await conn.execute("CREATE SCHEMA IF NOT EXISTS extractor")
        await conn.execute(
            """CREATE TABLE IF NOT EXISTS extractor.schema_migrations (
                   name       TEXT PRIMARY KEY,
                   sha256     TEXT NOT NULL,
                   applied_at TIMESTAMPTZ NOT NULL DEFAULT now())"""
        )
        cur = await conn.execute("SELECT name, sha256 FROM extractor.schema_migrations")
        done = dict(await cur.fetchall())
        for path in files:
            sql = path.read_text("utf-8")
            digest = hashlib.sha256(sql.encode("utf-8")).hexdigest()
            if path.name in done:
                if done[path.name] != digest:
                    raise MigrationError(f"{path.name} changed after it was applied")
                continue
            async with conn.transaction():
                await conn.execute(sql)
                await conn.execute(
                    "INSERT INTO extractor.schema_migrations (name, sha256) VALUES (%s, %s)",
                    (path.name, digest),
                )
            log.info("applied migration %s", path.name)
            applied_now.append(path.name)
    finally:
        await conn.execute("SELECT pg_advisory_unlock(%s)", (LOCK_KEY,))
    return applied_now
