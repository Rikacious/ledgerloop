"""HTTP API of the invoice extractor (DOCUMENTATION §8).

POST  /invoices                upload a PDF/JPEG/PNG; extracts inline (201; 200 if the same file
                               was uploaded before)
GET   /invoices/{id}           one invoice: fields, reasons, rule results, LLM usage
GET   /invoices                list / review queue: ?status=&after_id=&limit= (keyset)
PATCH /invoices/{id}           a reviewer corrects or confirms fields; re-validated
POST  /invoices/{id}/approve   only when nothing is in doubt; writes the outbox row
POST  /invoices/{id}/reject
GET   /health
"""

import asyncio
import contextlib
import logging
from dataclasses import asdict
from typing import Literal

import httpx
import psycopg
from fastapi import FastAPI, HTTPException, Query, Request, Response, UploadFile
from psycopg.rows import dict_row
from psycopg.types.json import Jsonb
from psycopg_pool import AsyncConnectionPool
from pydantic import BaseModel, ConfigDict

from invoice_extractor.config import Settings
from invoice_extractor.db import store
from invoice_extractor.db.migrate import migrate
from invoice_extractor.extract.convert import to_gst_invoice
from invoice_extractor.extract.cost import micro_usd_to_paise
from invoice_extractor.extract.fake import provider_from_dir
from invoice_extractor.extract.pipeline import Extractor, assess, sha256_hex
from invoice_extractor.extract.provider import Provider, ProviderError
from invoice_extractor.extract.providers import make_provider
from invoice_extractor.extract.ratelimit import RateLimiter
from invoice_extractor.extract.review import EXTRACTED, NEEDS_REVIEW, Reason, status_for
from invoice_extractor.extract.schema import HEADER_FIELDS, InvoiceExtraction, LineRead, Read
from invoice_extractor.outbox import OutboxSender

log = logging.getLogger(__name__)

Status = Literal["needs_review", "extracted", "approved", "rejected"]
OPEN = (NEEDS_REVIEW, EXTRACTED)


def sniff_media_type(data: bytes) -> str | None:
    """From the bytes, not the client's Content-Type, which is easy to get wrong."""
    if data.startswith(b"%PDF-"):
        return "application/pdf"
    if data.startswith(b"\xff\xd8\xff"):
        return "image/jpeg"
    if data.startswith(b"\x89PNG\r\n\x1a\n"):
        return "image/png"
    return None


# The header the dashboard's nginx sets to the signed-in user, overwriting any value the
# browser sent (decision 42). A caller without the proxy names itself in the body.
REVIEWER_HEADER = "x-reviewer"
MAX_REVIEWER = 100


def reviewer_of(request: Request, named: str | None) -> str:
    """Who is acting: the X-Reviewer header when present, else the body's `reviewer`."""
    header = request.headers.get(REVIEWER_HEADER)
    who = (header if header is not None else named or "").strip()
    if not who:
        raise HTTPException(422, "reviewer is required")
    if len(who) > MAX_REVIEWER:
        raise HTTPException(422, f"reviewer is longer than {MAX_REVIEWER} characters")
    return who


class Correction(BaseModel):
    model_config = ConfigDict(extra="forbid")

    reviewer: str | None = None  # see reviewer_of
    # Header field -> value as printed (or null). Sending the current value confirms it.
    fields: dict[str, str | None] = {}
    lines: list[LineRead] | None = None  # replaces all line items


class Decision(BaseModel):
    model_config = ConfigDict(extra="forbid")

    reviewer: str | None = None  # see reviewer_of
    reason: str = ""


def empty_extraction() -> InvoiceExtraction:
    """Starting point for a reviewer when the model returned nothing (a refusal)."""
    blank = Read(value=None, confidence="low", evidence=None)
    return InvoiceExtraction(**{f: blank for f in HEADER_FIELDS}, lines=[])


def invoice_out(row: dict, paise_per_usd: int) -> dict:
    cost = row["cost_micro_usd"]
    return store.as_json(
        {
            "id": row["id"],
            "status": row["status"],
            "file_name": row["file_name"],
            "media_type": row["media_type"],
            "size_bytes": row["size_bytes"],
            "sha256": row["sha256"],
            "fields": row["fields"],
            "corrected_fields": row["corrected_fields"],
            "reasons": row["reasons"],
            "rules": row["rule_results"],
            "bill": {
                "supplier_gstin": row["supplier_gstin"],
                "financial_year": row["financial_year"],
                "invoice_no": row["invoice_no_norm"],
                "invoice_date": row["invoice_date"],
                "grand_total_paise": row["grand_total_paise"],
            },
            "duplicate_of": row["duplicate_of"],
            "events": row["events"],
            "extraction": {
                "model": row["model"],
                "served_model": row["served_model"],
                "stop_reason": row["stop_reason"],
                "input_tokens": row["input_tokens"],
                "output_tokens": row["output_tokens"],
                "cost_micro_usd": cost,
                "cost_inr_paise": None if cost is None else micro_usd_to_paise(cost, paise_per_usd),
                "latency_ms": row["latency_ms"],
                "cache_hit": row["cache_hit"],
            },
            "created_at": row["created_at"],
            "updated_at": row["updated_at"],
        }
    )


def create_app(
    settings: Settings,
    *,
    provider: Provider | None = None,
    http: httpx.AsyncClient | None = None,
    run_sender: bool = True,
) -> FastAPI:
    @contextlib.asynccontextmanager
    async def lifespan(app: FastAPI):
        async with await psycopg.AsyncConnection.connect(
            settings.database_url, autocommit=True
        ) as conn:
            await migrate(conn, settings.migrations_dir)
        pool = AsyncConnectionPool(settings.database_url, min_size=1, max_size=10, open=False)
        await pool.open(wait=True)
        if provider is None and settings.fake_dir is not None:
            log.warning(
                "EXTRACTOR_FAKE_DIR set: answering from %s, no LLM calls", settings.fake_dir
            )
        prov = (
            provider
            or (provider_from_dir(settings.fake_dir) if settings.fake_dir else None)
            or make_provider(settings)
        )
        limiter = RateLimiter(settings.llm_max_concurrency, settings.llm_requests_per_min)
        client = http or httpx.AsyncClient()
        app.state.pool = pool
        app.state.extractor = Extractor(
            prov, store.PgCache(pool), limiter, paise_per_usd=settings.paise_per_usd
        )
        app.state.sender = OutboxSender(
            pool,
            client,
            settings.recon_url,
            lease_secs=settings.outbox_lease_secs,
            backoff_base_secs=settings.outbox_backoff_base_secs,
            backoff_cap_secs=settings.outbox_backoff_cap_secs,
            poll_ms=settings.outbox_poll_ms,
        )
        stop = asyncio.Event()
        task = asyncio.create_task(app.state.sender.run(stop)) if run_sender else None
        log.info("invoice-extractor ready: model=%s effort=%s", prov.model, settings.llm_effort)
        try:
            yield
        finally:
            stop.set()
            if task is not None:
                await task
            if http is None:
                await client.aclose()
            await pool.close()

    app = FastAPI(title="LedgerLoop invoice extractor", lifespan=lifespan)

    async def load(conn, invoice_id: int) -> dict:
        row = await store.fetch_invoice(conn, invoice_id)
        if row is None:
            raise HTTPException(404, f"invoice {invoice_id} not found")
        return invoice_out(row, settings.paise_per_usd)

    @app.get("/health")
    async def health(request: Request, response: Response) -> dict:
        try:
            async with request.app.state.pool.connection(timeout=2) as conn:
                await conn.execute("SELECT 1")
        except Exception as e:  # any failure means "not healthy"
            response.status_code = 503
            return {"status": "error", "database": f"unreachable: {type(e).__name__}"}
        return {"status": "ok", "database": "ok"}

    @app.post("/invoices", status_code=201)
    async def upload(request: Request, response: Response, file: UploadFile) -> dict:
        data = await file.read(settings.max_invoice_bytes + 1)
        if len(data) > settings.max_invoice_bytes:
            raise HTTPException(413, f"file over {settings.max_invoice_bytes} bytes")
        media_type = sniff_media_type(data)
        if media_type is None:
            raise HTTPException(415, "expected a PDF, JPEG or PNG file")
        digest = sha256_hex(data)
        pool: AsyncConnectionPool = request.app.state.pool

        async with pool.connection() as conn:
            existing = await (
                await conn.execute("SELECT id FROM extractor.invoices WHERE sha256 = %s", (digest,))
            ).fetchone()
            if existing:
                response.status_code = 200  # the same file again: idempotent
                return await load(conn, existing[0])

        try:
            outcome = await request.app.state.extractor.run(data, media_type)
        except ProviderError as e:
            log.error("extraction failed for %s: %s", digest[:12], e)
            if e.kind == "unavailable":
                raise HTTPException(
                    503, f"LLM unavailable: {e.detail}", {"Retry-After": "30"}
                ) from e
            raise HTTPException(502, f"LLM call failed: {e.detail}") from e

        async with pool.connection() as conn:
            async with conn.transaction():  # committed alone: a paid answer is never lost
                extraction_id = await store.record_extraction(conn, outcome)
            key = store.key_columns(outcome.invoice)
            for _ in range(3):  # retries only if the bill key changes hands meanwhile
                owner = await store.live_invoice_for_key(conn, key)
                reasons = list(outcome.reasons)
                if owner is not None:
                    reasons.append(
                        Reason("duplicate_invoice", "invoice_no", f"same bill as invoice {owner}")
                    )
                try:
                    async with conn.transaction():
                        cur = await conn.execute(
                            """INSERT INTO extractor.invoices
                                   (sha256, file_name, media_type, size_bytes, content, status,
                                    extraction_id, fields, rule_results, supplier_gstin,
                                    financial_year, invoice_no_norm, invoice_date,
                                    grand_total_paise, duplicate_of)
                               VALUES (%s, %s, %s, %s, %s, %s, %s, %s, %s, %s, %s, %s, %s, %s, %s)
                               RETURNING id""",
                            (
                                digest,
                                file.filename or "upload",
                                media_type,
                                len(data),
                                data,
                                status_for(reasons),
                                extraction_id,
                                Jsonb(outcome.fields.model_dump()) if outcome.fields else None,
                                store.rules_json(outcome.rule_results),
                                key["supplier_gstin"],
                                key["financial_year"],
                                key["invoice_no_norm"],
                                key["invoice_date"],
                                key["grand_total_paise"],
                                owner,
                            ),
                        )
                        invoice_id = (await cur.fetchone())[0]
                        await store.replace_reasons(conn, invoice_id, reasons)
                        await store.add_event(
                            conn,
                            invoice_id,
                            "uploaded",
                            detail={
                                "status": status_for(reasons),
                                "reasons": len(reasons),
                                "normalized": [asdict(c) for c in outcome.changes],
                            },
                        )
                    return await load(conn, invoice_id)
                except psycopg.errors.UniqueViolation as e:
                    if store.is_bill_key_violation(e):
                        continue  # another upload took the key first: now we are the duplicate
                    # The same file uploaded concurrently: return the one that won.
                    row = await (
                        await conn.execute(
                            "SELECT id FROM extractor.invoices WHERE sha256 = %s", (digest,)
                        )
                    ).fetchone()
                    response.status_code = 200
                    return await load(conn, row[0])
            raise HTTPException(409, "the bill key kept changing hands; retry the upload")

    @app.get("/invoices/{invoice_id}")
    async def get_invoice(request: Request, invoice_id: int) -> dict:
        async with request.app.state.pool.connection() as conn:
            return await load(conn, invoice_id)

    @app.get("/invoices")
    async def list_invoices(
        request: Request,
        status: Status | None = None,
        after_id: int = Query(0, ge=0),
        limit: int = Query(50, ge=1, le=200),
    ) -> dict:
        async with request.app.state.pool.connection() as conn:
            items = await store.list_invoices(conn, status, after_id, limit)
        return {
            "items": store.as_json(items),
            "next_after_id": items[-1]["id"] if len(items) == limit else None,
        }

    @app.patch("/invoices/{invoice_id}")
    async def correct(request: Request, invoice_id: int, body: Correction) -> dict:
        reviewer = reviewer_of(request, body.reviewer)
        unknown = set(body.fields) - set(HEADER_FIELDS)
        if unknown:
            raise HTTPException(422, f"unknown fields: {sorted(unknown)}")
        async with request.app.state.pool.connection() as conn:
            async with conn.transaction():
                async with conn.cursor(row_factory=dict_row) as cur:
                    await cur.execute(
                        """SELECT status, fields, corrected_fields, content, media_type
                           FROM extractor.invoices WHERE id = %s FOR UPDATE""",
                        (invoice_id,),
                    )
                    row = await cur.fetchone()
                if row is None:
                    raise HTTPException(404, f"invoice {invoice_id} not found")
                if row["status"] not in OPEN:
                    raise HTTPException(409, f"invoice is {row['status']}")
                x = (
                    InvoiceExtraction.model_validate(row["fields"])
                    if row["fields"]
                    else empty_extraction()
                )
                corrected = set(row["corrected_fields"])
                updates: dict = {}
                for name, value in body.fields.items():
                    updates[name] = Read(value=value, confidence="high", evidence=None)
                    corrected.add(name)
                if body.lines is not None:
                    updates["lines"] = [
                        li.model_copy(update={"confidence": "high"}) for li in body.lines
                    ]
                    corrected.add("lines")
                x = x.model_copy(update=updates)
                a = assess(x, bytes(row["content"]), row["media_type"], frozenset(corrected))
                key = store.key_columns(a.invoice)
                owner = await store.live_invoice_for_key(conn, key, exclude_id=invoice_id)
                reasons = list(a.reasons)
                if owner is not None:
                    reasons.append(
                        Reason("duplicate_invoice", "invoice_no", f"same bill as invoice {owner}")
                    )
                await conn.execute(
                    """UPDATE extractor.invoices
                       SET fields = %s, corrected_fields = %s, rule_results = %s, status = %s,
                           supplier_gstin = %s, financial_year = %s, invoice_no_norm = %s,
                           invoice_date = %s, grand_total_paise = %s, duplicate_of = %s,
                           updated_at = now()
                       WHERE id = %s""",
                    (
                        Jsonb(a.fields.model_dump()),
                        sorted(corrected),
                        store.rules_json(a.rule_results),
                        status_for(reasons),
                        key["supplier_gstin"],
                        key["financial_year"],
                        key["invoice_no_norm"],
                        key["invoice_date"],
                        key["grand_total_paise"],
                        owner,
                        invoice_id,
                    ),
                )
                await store.replace_reasons(conn, invoice_id, reasons)
                await store.add_event(
                    conn,
                    invoice_id,
                    "corrected",
                    reviewer,
                    {
                        "fields": sorted(body.fields),
                        "lines": body.lines is not None,
                        "normalized": [asdict(c) for c in a.changes],
                    },
                )
            return await load(conn, invoice_id)

    @app.post("/invoices/{invoice_id}/approve")
    async def approve(request: Request, invoice_id: int, body: Decision) -> dict:
        reviewer = reviewer_of(request, body.reviewer)
        async with request.app.state.pool.connection() as conn:
            async with conn.transaction():
                cur = await conn.execute(
                    "SELECT status, fields, duplicate_of FROM extractor.invoices"
                    " WHERE id = %s FOR UPDATE",
                    (invoice_id,),
                )
                row = await cur.fetchone()
                if row is None:
                    raise HTTPException(404, f"invoice {invoice_id} not found")
                status, fields, duplicate_of = row
                if status != EXTRACTED:
                    reasons = await (
                        await conn.execute(
                            "SELECT code, field, detail FROM extractor.review_reasons"
                            " WHERE invoice_id = %s ORDER BY code, field",
                            (invoice_id,),
                        )
                    ).fetchall()
                    raise HTTPException(
                        409,
                        {
                            "message": f"invoice is {status}; only an invoice with nothing in"
                            " doubt can be approved. Correct or confirm the fields first.",
                            "reasons": [
                                dict(zip(("code", "field", "detail"), r, strict=True))
                                for r in reasons
                            ],
                        },
                    )
                x = InvoiceExtraction.model_validate(fields)
                payload = store.payable_payload(invoice_id, x, to_gst_invoice(x))
                await conn.execute(
                    "UPDATE extractor.invoices SET status = 'approved', updated_at = now()"
                    " WHERE id = %s",
                    (invoice_id,),
                )
                # Same transaction as the status change: approved <=> queued for recon-engine.
                await conn.execute(
                    "INSERT INTO extractor.outbox (invoice_id, payload) VALUES (%s, %s)",
                    (invoice_id, Jsonb(payload)),
                )
                await store.add_event(conn, invoice_id, "approved", reviewer)
            return await load(conn, invoice_id)

    @app.post("/invoices/{invoice_id}/reject")
    async def reject(request: Request, invoice_id: int, body: Decision) -> dict:
        reviewer = reviewer_of(request, body.reviewer)
        async with request.app.state.pool.connection() as conn:
            async with conn.transaction():
                cur = await conn.execute(
                    "UPDATE extractor.invoices SET status = 'rejected', updated_at = now()"
                    " WHERE id = %s AND status IN ('needs_review', 'extracted') RETURNING id",
                    (invoice_id,),
                )
                if await cur.fetchone() is None:
                    await load(conn, invoice_id)  # 404 if missing
                    raise HTTPException(409, "only an open invoice can be rejected")
                await store.add_event(
                    conn, invoice_id, "rejected", reviewer, {"reason": body.reason}
                )
            return await load(conn, invoice_id)

    return app
