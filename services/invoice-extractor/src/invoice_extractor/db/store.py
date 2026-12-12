"""SQL for the invoice service: plain psycopg 3 queries, no ORM (decision 30).

Transactions are explicit and short. The LLM call never runs inside one: it takes seconds and
would hold a pooled connection, and its result is committed on its own first (`record_extraction`)
so a later failure doesn't lose a paid answer.
"""

import json
from dataclasses import asdict
from datetime import date

import psycopg
from psycopg.rows import dict_row
from psycopg.types.json import Jsonb
from psycopg_pool import AsyncConnectionPool

from invoice_extractor.extract.cache import CacheKey
from invoice_extractor.extract.pipeline import Outcome
from invoice_extractor.extract.provider import Hop, ProviderResult
from invoice_extractor.extract.review import Reason
from invoice_extractor.extract.schema import InvoiceExtraction
from invoice_extractor.gst.rules import GstInvoice, RuleResult, duplicate_key

INVOICE_COLUMNS = """
    i.id, i.sha256, i.file_name, i.media_type, i.size_bytes, i.status, i.fields,
    i.corrected_fields, i.rule_results, i.supplier_gstin, i.financial_year, i.invoice_no_norm,
    i.invoice_date, i.grand_total_paise, i.duplicate_of, i.created_at, i.updated_at,
    e.model, e.served_model, e.stop_reason, e.input_tokens, e.output_tokens,
    e.cost_micro_usd, e.latency_ms, e.cache_hit
"""


class PgCache:
    """The extraction cache over `extractor.extractions`. `put` does nothing: the service
    records every outcome itself (`record_extraction`), cache hits included."""

    def __init__(self, pool: AsyncConnectionPool) -> None:
        self.pool = pool

    async def get(self, key: CacheKey) -> ProviderResult | None:
        async with self.pool.connection() as conn:
            cur = await conn.execute(
                """SELECT output, model, served_model, stop_reason, hops, latency_ms
                   FROM extractor.extractions
                   WHERE sha256 = %s AND model = %s AND prompt_version = %s
                     AND output IS NOT NULL AND NOT cache_hit
                   ORDER BY id DESC LIMIT 1""",
                key,
            )
            row = await cur.fetchone()
        if row is None:
            return None
        output, model, served, stop, hops, latency = row
        return ProviderResult(
            extraction=InvoiceExtraction.model_validate(output),
            model=model,
            served_model=served,
            hops=tuple(Hop(**h) for h in hops),
            latency_ms=latency,
            stop_reason=stop,
        )

    async def put(self, key: CacheKey, result: ProviderResult) -> None:
        return None


async def record_extraction(conn: psycopg.AsyncConnection, o: Outcome) -> int:
    hops = [asdict(h) for h in o.hops]
    cur = await conn.execute(
        """INSERT INTO extractor.extractions
               (sha256, model, prompt_version, served_model, stop_reason, output, hops,
                input_tokens, output_tokens, cost_micro_usd, latency_ms, cache_hit)
           VALUES (%s, %s, %s, %s, %s, %s, %s, %s, %s, %s, %s, %s) RETURNING id""",
        (
            o.sha256,
            o.model,
            o.prompt_version,
            o.served_model,
            o.stop_reason,
            Jsonb(o.extraction.model_dump()) if o.extraction else None,
            Jsonb(hops),
            0
            if o.cache_hit
            else sum(h.input_tokens + h.cache_read_tokens + h.cache_write_tokens for h in o.hops),
            0 if o.cache_hit else sum(h.output_tokens for h in o.hops),
            o.cost_micro_usd,
            o.latency_ms,
            o.cache_hit,
        ),
    )
    row = await cur.fetchone()
    assert row is not None
    return row[0]


def key_columns(invoice: GstInvoice | None) -> dict:
    if invoice is None:
        return dict(
            supplier_gstin=None,
            financial_year=None,
            invoice_no_norm=None,
            invoice_date=None,
            grand_total_paise=None,
        )
    gstin, fy, no = duplicate_key(invoice)
    return dict(
        supplier_gstin=gstin,
        financial_year=fy,
        invoice_no_norm=no,
        invoice_date=invoice.invoice_date,
        grand_total_paise=invoice.grand_total_paise,
    )


def rules_json(results: list[RuleResult]) -> Jsonb:
    return Jsonb([asdict(r) for r in results])


async def live_invoice_for_key(conn, key: dict, exclude_id: int | None = None) -> int | None:
    """The invoice that owns this bill key, if any (see the partial unique index)."""
    if key["supplier_gstin"] is None:
        return None
    cur = await conn.execute(
        """SELECT id FROM extractor.invoices
           WHERE supplier_gstin = %s AND financial_year = %s AND invoice_no_norm = %s
             AND duplicate_of IS NULL AND status <> 'rejected' AND id IS DISTINCT FROM %s""",
        (key["supplier_gstin"], key["financial_year"], key["invoice_no_norm"], exclude_id),
    )
    row = await cur.fetchone()
    return row[0] if row else None


def is_bill_key_violation(e: psycopg.errors.UniqueViolation) -> bool:
    return e.diag.constraint_name == "invoices_bill_key"


async def replace_reasons(conn, invoice_id: int, reasons: list[Reason]) -> None:
    await conn.execute("DELETE FROM extractor.review_reasons WHERE invoice_id = %s", (invoice_id,))
    if reasons:
        async with conn.cursor() as cur:
            await cur.executemany(
                "INSERT INTO extractor.review_reasons (invoice_id, code, field, detail)"
                " VALUES (%s, %s, %s, %s)",
                [(invoice_id, r.code, r.field, r.detail) for r in reasons],
            )


async def add_event(conn, invoice_id: int, event: str, actor: str = "", detail=None) -> None:
    await conn.execute(
        "INSERT INTO extractor.invoice_events (invoice_id, event, actor, detail)"
        " VALUES (%s, %s, %s, %s)",
        (invoice_id, event, actor, Jsonb(detail or {})),
    )


async def fetch_invoice(conn, invoice_id: int) -> dict | None:
    async with conn.cursor(row_factory=dict_row) as cur:
        await cur.execute(
            f"""SELECT {INVOICE_COLUMNS}
                FROM extractor.invoices i
                LEFT JOIN extractor.extractions e ON e.id = i.extraction_id
                WHERE i.id = %s""",
            (invoice_id,),
        )
        row = await cur.fetchone()
        if row is None:
            return None
        await cur.execute(
            "SELECT code, field, detail FROM extractor.review_reasons WHERE invoice_id = %s"
            " ORDER BY code, field",
            (invoice_id,),
        )
        row["reasons"] = await cur.fetchall()
        # The history, oldest first: who uploaded, corrected, approved or rejected it.
        await cur.execute(
            "SELECT event, actor, detail, at FROM extractor.invoice_events"
            " WHERE invoice_id = %s ORDER BY id",
            (invoice_id,),
        )
        row["events"] = await cur.fetchall()
    return row


async def list_invoices(conn, status: str | None, after_id: int, limit: int) -> list[dict]:
    """One page of invoices for a queue. Each carries its supplier's name as read and its
    review reasons as (code, field) pairs, so a list can say *why* without loading every
    invoice; the details stay on GET /invoices/{id}. Problems with the bill (a failed rule,
    a duplicate) come before doubts about the reading."""
    async with conn.cursor(row_factory=dict_row) as cur:
        await cur.execute(
            """SELECT i.id, i.status, i.file_name, i.supplier_gstin,
                      i.fields -> 'supplier_name' ->> 'value' AS supplier_name,
                      i.invoice_no_norm, i.invoice_date, i.grand_total_paise, i.duplicate_of,
                      coalesce(r.reasons, '[]'::jsonb) AS reasons,
                      coalesce(jsonb_array_length(r.reasons), 0) AS reason_count
               FROM extractor.invoices i
               LEFT JOIN LATERAL (
                   SELECT jsonb_agg(
                              jsonb_build_object('code', code, 'field', nullif(field, ''))
                              ORDER BY code NOT IN ('rule_failed', 'duplicate_invoice'),
                                       code, field
                          ) AS reasons
                   FROM extractor.review_reasons WHERE invoice_id = i.id
               ) r ON true
               WHERE (%(status)s::text IS NULL OR i.status = %(status)s) AND i.id > %(after)s
               ORDER BY i.id
               LIMIT %(limit)s""",
            {"status": status, "after": after_id, "limit": limit},
        )
        return await cur.fetchall()


def payable_payload(invoice_id: int, x: InvoiceExtraction, inv: GstInvoice) -> dict:
    """What recon-engine's POST /payables receives (§7.9). The invoice number is sent in its
    normalised form, the same one the duplicate key uses on both sides."""
    gstin, fy, no = duplicate_key(inv)
    return {
        "supplier_gstin": gstin,
        "supplier_name": (x.supplier_name.value or "").strip(),
        "invoice_no": no,
        "invoice_date": inv.invoice_date.isoformat(),
        "financial_year": fy,
        "total_paise": inv.grand_total_paise,
        "taxable_paise": inv.taxable_total_paise,
        "source_invoice_id": invoice_id,
    }


def as_json(value):
    """For API responses: dates as ISO strings."""
    return json.loads(
        json.dumps(value, default=lambda v: v.isoformat() if isinstance(v, date) else str(v))
    )
