"""Outbox sender: delivers approved invoices to recon-engine's POST /payables.

The approval and its outbox row are written in one transaction, so an approved invoice can't
be lost between the two databases' worth of state. This task then delivers each row:

1. claim one due row with `FOR UPDATE SKIP LOCKED` (two senders never take the same row),
   push its `next_attempt_at` forward by a lease and count the attempt, then commit;
2. POST outside any transaction;
3. 200/201: mark it sent. 400/409/422: mark it failed, because resending the same payload can
   never succeed and a person must look (a 409 means recon-engine already has this bill with
   different amounts). Anything else (5xx, 404 from a recon-engine without the endpoint yet,
   401, 429, no answer): retry after a backoff.

A sender that crashes after recon-engine accepted the payable but before marking the row
sent retries after the lease; recon-engine answers 200 for the same payload, so the payable
is recorded once. At-least-once delivery plus an idempotent receiver.
"""

import asyncio
import logging
import random
from dataclasses import dataclass

import httpx
from psycopg_pool import AsyncConnectionPool

from invoice_extractor.db.store import add_event

log = logging.getLogger(__name__)

# Answers that mean this payload will never be accepted as it is.
PERMANENT = frozenset({400, 409, 422})


@dataclass
class Claimed:
    id: int
    invoice_id: int
    payload: dict
    attempts: int


def backoff_secs(attempts: int, base: int, cap: int, rng: random.Random) -> float:
    """Exponential with "equal jitter": half the step fixed, half random, so retries from many
    rows spread out but never collapse to zero."""
    step = min(cap, base * 2 ** (attempts - 1))
    return step / 2 + rng.uniform(0, step / 2)


class OutboxSender:
    def __init__(
        self,
        pool: AsyncConnectionPool,
        http: httpx.AsyncClient,
        recon_url: str,
        *,
        lease_secs: int = 30,
        backoff_base_secs: int = 2,
        backoff_cap_secs: int = 300,
        poll_ms: int = 1_000,
        rng: random.Random | None = None,
    ) -> None:
        self.pool = pool
        self.http = http
        self.url = f"{recon_url}/payables"
        self.lease_secs = lease_secs
        self.base = backoff_base_secs
        self.cap = backoff_cap_secs
        self.poll_ms = poll_ms
        self.rng = rng or random.Random()

    async def claim(self) -> Claimed | None:
        async with self.pool.connection() as conn:
            cur = await conn.execute(
                """UPDATE extractor.outbox
                   SET attempts = attempts + 1,
                       next_attempt_at = clock_timestamp() + make_interval(secs => %s)
                   WHERE id = (
                       SELECT id FROM extractor.outbox
                       WHERE status = 'pending' AND next_attempt_at <= clock_timestamp()
                       ORDER BY next_attempt_at, id
                       FOR UPDATE SKIP LOCKED
                       LIMIT 1)
                   RETURNING id, invoice_id, payload, attempts""",
                (self.lease_secs,),
            )
            row = await cur.fetchone()
        return Claimed(*row) if row else None

    async def send_one(self) -> bool:
        """Deliver one due row. False when nothing was due."""
        job = await self.claim()
        if job is None:
            return False
        try:
            resp = await self.http.post(self.url, json=job.payload, timeout=10.0)
            status, body = resp.status_code, resp.text[:500]
        except httpx.HTTPError as e:
            status, body = None, f"{type(e).__name__}: {e}"

        async with self.pool.connection() as conn, conn.transaction():
            # `attempts = %s` guards against a slow send whose lease ran out and whose row
            # another sender has since claimed: only the latest claim may record an outcome.
            if status in (200, 201):
                cur = await conn.execute(
                    """UPDATE extractor.outbox
                       SET status = 'sent', sent_at = now(), response_status = %s, last_error = ''
                       WHERE id = %s AND attempts = %s AND status = 'pending'""",
                    (status, job.id, job.attempts),
                )
                if cur.rowcount:
                    await add_event(conn, job.invoice_id, "sent", "outbox", {"http": status})
                log.info("outbox %s sent (HTTP %s, attempt %s)", job.id, status, job.attempts)
            elif status in PERMANENT:
                cur = await conn.execute(
                    """UPDATE extractor.outbox
                       SET status = 'failed', response_status = %s, last_error = %s
                       WHERE id = %s AND attempts = %s AND status = 'pending'""",
                    (status, body, job.id, job.attempts),
                )
                if cur.rowcount:
                    await add_event(
                        conn,
                        job.invoice_id,
                        "send_failed",
                        "outbox",
                        {"http": status, "body": body},
                    )
                log.error("outbox %s refused by recon-engine: HTTP %s %s", job.id, status, body)
            else:
                delay = backoff_secs(job.attempts, self.base, self.cap, self.rng)
                await conn.execute(
                    """UPDATE extractor.outbox
                       SET next_attempt_at = clock_timestamp() + make_interval(secs => %s),
                           response_status = %s, last_error = %s
                       WHERE id = %s AND attempts = %s AND status = 'pending'""",
                    (delay, status, body, job.id, job.attempts),
                )
                log.warning(
                    "outbox %s attempt %s failed (%s); retry in %.1f s",
                    job.id,
                    job.attempts,
                    status or body,
                    delay,
                )
        return True

    async def run(self, stop: asyncio.Event) -> None:
        while not stop.is_set():
            try:
                busy = await self.send_one()
            except Exception:  # a database hiccup must not kill the sender for good
                log.exception("outbox sender error")
                busy = False
            if not busy:
                try:
                    await asyncio.wait_for(stop.wait(), self.poll_ms / 1000)
                except TimeoutError:
                    pass
