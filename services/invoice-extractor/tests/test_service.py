"""The service against a real Postgres: a throwaway database for this module, migrations
applied by the app's own startup, FakeProvider for the model and an httpx MockTransport
standing in for recon-engine. No API key, no network.

Needs Postgres: TEST_DATABASE_URL or DATABASE_URL, default the docker compose one. When it
can't connect the module is skipped locally and fails in CI (CI=true).
"""

import asyncio
import contextlib
import os
import sys
import uuid
from pathlib import Path

import httpx
import psycopg
import pytest

from invoice_extractor.api.app import create_app
from invoice_extractor.config import Settings
from invoice_extractor.db.migrate import MIGRATIONS_DIR, MigrationError, migrate
from invoice_extractor.extract.fake import FakeProvider, extraction_from_truth, with_read
from invoice_extractor.extract.pipeline import sha256_hex
from invoice_extractor.extract.provider import Hop, ProviderError

BASE_URL = (
    os.environ.get("TEST_DATABASE_URL")
    or os.environ.get("DATABASE_URL")
    or "postgresql://ledgerloop:ledgerloop@localhost:5432/ledgerloop"
)


def _loop():
    return asyncio.SelectorEventLoop() if sys.platform == "win32" else asyncio.new_event_loop()


@pytest.fixture(scope="module")
def db_url():
    name = f"extractor_test_{uuid.uuid4().hex[:12]}"
    try:
        admin = psycopg.connect(BASE_URL, autocommit=True, connect_timeout=3)
    except psycopg.OperationalError as e:
        if os.environ.get("CI"):
            raise
        pytest.skip(f"Postgres not reachable at {BASE_URL}: {e}")
    admin.execute(f'CREATE DATABASE "{name}"')
    url = psycopg.conninfo.make_conninfo(BASE_URL, dbname=name)
    try:
        yield url
    finally:
        admin.execute(f'DROP DATABASE "{name}" WITH (FORCE)')
        admin.close()


class Recon:
    """A stand-in for recon-engine's POST /payables: idempotent on the bill key."""

    def __init__(self) -> None:
        self.up = True
        self.force: int | None = None  # answer every POST with this status
        self.posts: list[dict] = []
        self.payables: dict[tuple, dict] = {}

    def handler(self, request: httpx.Request) -> httpx.Response:
        import json

        body = json.loads(request.content)
        self.posts.append(body)
        if not self.up:
            return httpx.Response(503, text="down")
        if self.force is not None:
            return httpx.Response(self.force, text=f"forced {self.force}")
        key = (body["supplier_gstin"], body["financial_year"], body["invoice_no"])
        if key in self.payables:
            if self.payables[key] == body:
                return httpx.Response(200, json={"id": 1})
            return httpx.Response(409, text="conflict")
        self.payables[key] = body
        return httpx.Response(201, json={"id": len(self.payables)})


class Harness:
    def __init__(self, db_url: str, invoice_dir: Path, truth: list[dict]) -> None:
        self.dir = invoice_dir
        self.truth = {r["file"]: r for r in truth}
        self.answers: dict = {}
        self.provider = FakeProvider(self.answers, model="claude-opus-5-5")
        self.recon = Recon()
        self.settings = Settings(
            database_url=db_url,
            max_invoice_bytes=2_000_000,
            recon_url="http://recon.test",
            outbox_backoff_base_secs=60,
        )
        self.app = create_app(
            self.settings,
            provider=self.provider,
            http=httpx.AsyncClient(transport=httpx.MockTransport(self.recon.handler)),
            run_sender=False,
        )
        self.runner = asyncio.Runner(loop_factory=_loop)
        self.stack = contextlib.AsyncExitStack()
        self.client = httpx.AsyncClient(
            transport=httpx.ASGITransport(app=self.app), base_url="http://extractor.test"
        )

    def start(self) -> None:
        self.runner.run(self.stack.enter_async_context(self.app.router.lifespan_context(self.app)))

    def stop(self) -> None:
        self.runner.run(self.stack.aclose())
        self.runner.run(self.client.aclose())
        self.runner.close()

    def run(self, coro):
        return self.runner.run(coro)

    def answer(self, file: str, extraction=None) -> bytes:
        data = (self.dir / file).read_bytes()
        self.answers[sha256_hex(data)] = extraction or extraction_from_truth(self.truth[file])
        return data

    def upload(self, file: str, data: bytes | None = None) -> httpx.Response:
        data = data if data is not None else (self.dir / file).read_bytes()
        return self.run(self.client.post("/invoices", files={"file": (file, data)}))

    def get(self, path: str, **params) -> httpx.Response:
        return self.run(self.client.get(path, params=params))

    def post(self, path: str, body: dict, headers: dict | None = None) -> httpx.Response:
        return self.run(self.client.post(path, json=body, headers=headers))

    def patch(self, path: str, body: dict, headers: dict | None = None) -> httpx.Response:
        return self.run(self.client.patch(path, json=body, headers=headers))

    def sql(self, query: str, params=()):
        with psycopg.connect(self.settings.database_url, autocommit=True) as conn:
            cur = conn.execute(query, params)
            return cur.fetchall() if cur.description else None


@pytest.fixture(scope="module")
def h(db_url, invoice_dir, truth):
    harness = Harness(db_url, invoice_dir, truth)
    harness.start()
    yield harness
    harness.stop()


def clean_pdfs(h: Harness) -> list[str]:
    return [
        f for f, r in h.truth.items() if not r["problems"] and r["media_type"] == "application/pdf"
    ]


# --- tests -------------------------------------------------------------------------------


def test_health(h) -> None:
    assert h.get("/health").json() == {"status": "ok", "database": "ok"}


def test_upload_clean_invoice_then_same_file_again(h) -> None:
    f = clean_pdfs(h)[0]
    h.answer(f)
    first = h.upload(f)
    assert first.status_code == 201, first.text
    body = first.json()
    assert body["status"] == "extracted" and body["reasons"] == []
    assert body["bill"]["grand_total_paise"] == h.truth[f]["totals"]["grand_total"]["paise"]
    assert body["extraction"]["cost_micro_usd"] == 1_000 * 4 + 500 * 20
    assert body["extraction"]["cost_inr_paise"] == 123  # 14,000 micro-USD x 88.00
    assert all(r["passed"] for r in body["rules"])
    calls = h.provider.calls

    again = h.upload(f)
    assert again.status_code == 200 and again.json()["id"] == body["id"]
    assert h.provider.calls == calls  # no second model call
    assert h.sql(
        "SELECT count(*) FROM extractor.extractions WHERE sha256 = %s", (body["sha256"],)
    ) == [(1,)]


def test_problem_invoice_needs_review_and_cannot_be_approved(h) -> None:
    f = next(f for f, r in h.truth.items() if r["problems"] == ["line_sum_mismatch"])
    h.answer(f)
    body = h.upload(f).json()
    assert body["status"] == "needs_review"
    assert [(r["code"], r["field"]) for r in body["reasons"]] == [("rule_failed", "line_sum")]
    refused = h.post(f"/invoices/{body['id']}/approve", {"reviewer": "asha"})
    assert refused.status_code == 409
    assert refused.json()["detail"]["reasons"][0]["field"] == "line_sum"
    assert h.sql("SELECT count(*) FROM extractor.outbox WHERE invoice_id = %s", (body["id"],)) == [
        (0,)
    ]


def test_confirm_a_doubtful_field_then_approve_writes_the_outbox(h) -> None:
    f = clean_pdfs(h)[1]
    r = h.truth[f]
    x = with_read(
        extraction_from_truth(r), "grand_total", r["totals"]["grand_total"]["text"], "medium"
    )
    h.answer(f, x)
    body = h.upload(f).json()
    assert body["status"] == "needs_review"
    assert [(x["code"], x["field"]) for x in body["reasons"]] == [("low_confidence", "grand_total")]

    fixed = h.patch(
        f"/invoices/{body['id']}",
        {"reviewer": "asha", "fields": {"grand_total": r["totals"]["grand_total"]["text"]}},
    ).json()
    assert fixed["status"] == "extracted" and fixed["corrected_fields"] == ["grand_total"]

    approved = h.post(f"/invoices/{body['id']}/approve", {"reviewer": "asha"})
    assert approved.status_code == 200 and approved.json()["status"] == "approved"
    [(payload,)] = h.sql(
        "SELECT payload FROM extractor.outbox WHERE invoice_id = %s", (body["id"],)
    )
    assert payload["total_paise"] == r["totals"]["grand_total"]["paise"]
    assert payload["taxable_paise"] == r["totals"]["taxable"]["paise"]
    assert payload["supplier_gstin"] == r["supplier"]["gstin"]
    assert payload["financial_year"] == r["financial_year"]
    events = h.sql(
        "SELECT event, actor FROM extractor.invoice_events WHERE invoice_id = %s ORDER BY id",
        (body["id"],),
    )
    assert events == [("uploaded", ""), ("corrected", "asha"), ("approved", "asha")]
    # Approved is final: no more corrections, no second approval.
    assert h.patch(f"/invoices/{body['id']}", {"reviewer": "x", "fields": {}}).status_code == 409
    assert h.post(f"/invoices/{body['id']}/approve", {"reviewer": "x"}).status_code == 409


def test_a_correction_that_breaks_a_rule_is_caught(h) -> None:
    f = clean_pdfs(h)[2]
    h.answer(f)
    body = h.upload(f).json()
    fixed = h.patch(
        f"/invoices/{body['id']}", {"reviewer": "asha", "fields": {"grand_total": "1.00"}}
    ).json()
    assert fixed["status"] == "needs_review"
    assert ("rule_failed", "grand_total") in {(r["code"], r["field"]) for r in fixed["reasons"]}
    bad = h.patch(f"/invoices/{body['id']}", {"reviewer": "asha", "fields": {"colour": "red"}})
    assert bad.status_code == 422


def test_duplicate_bill_is_flagged_by_the_database(h) -> None:
    dup_file = next(f for f, r in h.truth.items() if r["problems"] == ["duplicate_invoice"])
    dup = h.truth[dup_file]
    original_file = next(
        f
        for f, r in h.truth.items()
        if f < dup_file
        and r["supplier"]["gstin"] == dup["supplier"]["gstin"]
        and r["invoice_no"] == dup["invoice_no"]
    )
    h.answer(original_file)
    h.answer(dup_file)
    original = h.upload(original_file).json()
    second = h.upload(dup_file).json()
    assert second["duplicate_of"] == original["id"]
    assert second["status"] == "needs_review"
    assert ("duplicate_invoice", "invoice_no") in {
        (r["code"], r["field"]) for r in second["reasons"]
    }
    assert h.post(f"/invoices/{second['id']}/approve", {"reviewer": "asha"}).status_code == 409

    # Rejecting the original releases the bill key; re-validating the second clears the flag.
    assert (
        h.post(
            f"/invoices/{original['id']}/reject", {"reviewer": "asha", "reason": "dup"}
        ).status_code
        == 200
    )
    revalidated = h.patch(f"/invoices/{second['id']}", {"reviewer": "asha", "fields": {}}).json()
    assert revalidated["duplicate_of"] is None
    assert "duplicate_invoice" not in {r["code"] for r in revalidated["reasons"]}


def test_the_unique_index_is_the_last_word(h) -> None:
    """Even a writer that skips the application's check can't create a second live bill."""
    [(gstin, fy, no)] = h.sql(
        "SELECT supplier_gstin, financial_year, invoice_no_norm FROM extractor.invoices"
        " WHERE status = 'approved' LIMIT 1"
    )
    with pytest.raises(psycopg.errors.UniqueViolation):
        h.sql(
            """INSERT INTO extractor.invoices (sha256, file_name, media_type, size_bytes, content,
                   status, supplier_gstin, financial_year, invoice_no_norm)
               VALUES ('x', 'x', 'application/pdf', 1, '\\x00', 'extracted', %s, %s, %s)""",
            (gstin, fy, no),
        )


def test_outbox_retries_while_recon_is_down_and_delivers_once(h) -> None:
    f = clean_pdfs(h)[3]
    h.answer(f)
    inv = h.upload(f).json()
    assert h.post(f"/invoices/{inv['id']}/approve", {"reviewer": "asha"}).status_code == 200
    sender = h.app.state.sender
    # Earlier tests approved other invoices: deliver those first.
    while h.run(sender.send_one()):
        pass
    h.recon.posts.clear()

    h.sql(
        "UPDATE extractor.outbox SET status = 'pending', next_attempt_at = now(), attempts = 0"
        " WHERE invoice_id = %s",
        (inv["id"],),
    )
    h.recon.up = False
    assert h.run(sender.send_one()) is True
    [(status, attempts, err, wait)] = h.sql(
        "SELECT status, attempts, last_error, next_attempt_at > now() + interval '20 seconds'"
        " FROM extractor.outbox WHERE invoice_id = %s",
        (inv["id"],),
    )
    assert (status, attempts, err, wait) == ("pending", 1, "down", True)  # backoff >= 30 s
    assert h.run(sender.send_one()) is False  # not due yet

    h.recon.up = True
    h.sql("UPDATE extractor.outbox SET next_attempt_at = now() WHERE invoice_id = %s", (inv["id"],))
    assert h.run(sender.send_one()) is True
    [(status, attempts, code)] = h.sql(
        "SELECT status, attempts, response_status FROM extractor.outbox WHERE invoice_id = %s",
        (inv["id"],),
    )
    assert (status, attempts) == ("sent", 2) and code in (200, 201)
    assert h.run(sender.send_one()) is False
    assert len(h.recon.posts) == 2  # one refused while down, one delivered
    key = (inv["bill"]["supplier_gstin"], inv["bill"]["financial_year"], inv["bill"]["invoice_no"])
    assert key in h.recon.payables
    assert ("sent",) in h.sql(
        "SELECT event FROM extractor.invoice_events WHERE invoice_id = %s", (inv["id"],)
    )


def test_outbox_redelivery_after_a_crash_is_harmless(h) -> None:
    """Recon accepted the payable but the sender died before marking the row sent: the row is
    claimed again after its lease, recon answers 200 for the same payload, nothing doubles."""
    [(invoice_id,)] = h.sql("SELECT invoice_id FROM extractor.outbox WHERE status = 'sent' LIMIT 1")
    before = len(h.recon.payables)
    h.sql(
        "UPDATE extractor.outbox SET status = 'pending', next_attempt_at = now()"
        " WHERE invoice_id = %s",
        (invoice_id,),
    )
    assert h.run(h.app.state.sender.send_one()) is True
    [(status, code)] = h.sql(
        "SELECT status, response_status FROM extractor.outbox WHERE invoice_id = %s", (invoice_id,)
    )
    assert (status, code) == ("sent", 200)
    assert len(h.recon.payables) == before


def test_refusal_is_stored_and_goes_to_review(h) -> None:
    f = clean_pdfs(h)[4]
    data = (h.dir / f).read_bytes()
    h.answers[sha256_hex(data)] = ProviderError(
        "refused", "declined", "claude-opus-5-5", (Hop("claude-opus-5-5", 2_000, 0),), 800
    )
    body = h.upload(f).json()
    assert body["status"] == "needs_review" and body["fields"] is None
    assert [r["code"] for r in body["reasons"]] == ["llm_refused"]
    assert body["extraction"]["cost_micro_usd"] == 8_000  # refused calls still cost


def test_outage_returns_503_and_stores_nothing(h) -> None:
    f = clean_pdfs(h)[5]
    data = (h.dir / f).read_bytes()
    h.answers[sha256_hex(data)] = ProviderError("unavailable", "HTTP 529")
    resp = h.upload(f)
    assert resp.status_code == 503 and resp.headers["retry-after"] == "30"
    assert h.sql(
        "SELECT count(*) FROM extractor.invoices WHERE sha256 = %s", (sha256_hex(data),)
    ) == [(0,)]


def test_bad_uploads(h) -> None:
    assert h.upload("notes.txt", b"hello").status_code == 415
    assert h.upload("big.pdf", b"%PDF-" + b"0" * 2_000_000).status_code == 413


def test_review_queue_is_keyset_paged(h) -> None:
    page1 = h.get("/invoices", status="needs_review", limit=1).json()
    assert len(page1["items"]) == 1 and page1["next_after_id"] == page1["items"][0]["id"]
    page2 = h.get(
        "/invoices", status="needs_review", limit=1, after_id=page1["next_after_id"]
    ).json()
    assert page2["items"][0]["id"] > page1["items"][0]["id"]
    assert all(i["status"] == "needs_review" for i in page1["items"] + page2["items"])
    assert h.get("/invoices", status="bogus").status_code == 422
    assert h.get("/invoices/999999").status_code == 404


def test_queue_items_say_why_without_loading_each_invoice(h) -> None:
    items = h.get("/invoices", status="needs_review", limit=200).json()["items"]
    assert items
    for item in items:
        detail = h.get(f"/invoices/{item['id']}").json()
        pairs = sorted((r["code"], r["field"] or None) for r in detail["reasons"])
        assert sorted((r["code"], r["field"]) for r in item["reasons"]) == pairs
        assert item["reason_count"] == len(pairs)
        name = (detail["fields"] or {}).get("supplier_name", {}).get("value")
        assert item["supplier_name"] == name
        # Problems with the bill come first.
        tones = [r["code"] in ("rule_failed", "duplicate_invoice") for r in item["reasons"]]
        assert tones == sorted(tones, reverse=True)


def test_migrations_apply_once_under_concurrency_and_refuse_edits(h, tmp_path) -> None:
    """Two replicas starting at once on an empty database: the advisory lock makes one apply
    every file and the other find nothing left to do."""
    fresh = f"extractor_test_{uuid.uuid4().hex[:12]}"
    admin = psycopg.connect(BASE_URL, autocommit=True)
    admin.execute(f'CREATE DATABASE "{fresh}"')
    url = psycopg.conninfo.make_conninfo(BASE_URL, dbname=fresh)

    async def run_migrate(directory: Path = MIGRATIONS_DIR) -> list[str]:
        async with await psycopg.AsyncConnection.connect(url, autocommit=True) as conn:
            return await migrate(conn, directory)

    async def both() -> list[list[str]]:
        return list(await asyncio.gather(run_migrate(), run_migrate()))

    try:
        results = h.run(both())
        names = [p.name for p in sorted(MIGRATIONS_DIR.glob("*.sql"))]
        assert sorted(results, key=len) == [[], names]
        assert h.run(run_migrate()) == []  # and again: nothing to do

        edited = tmp_path / "migrations"
        edited.mkdir()
        for p in MIGRATIONS_DIR.glob("*.sql"):
            (edited / p.name).write_text(p.read_text("utf-8") + "\n-- edited\n", "utf-8")
        with pytest.raises(MigrationError):
            h.run(run_migrate(edited))
    finally:
        admin.execute(f'DROP DATABASE "{fresh}" WITH (FORCE)')
        admin.close()


def test_outbox_retries_404_but_gives_up_on_409(h) -> None:
    """404 (a recon-engine without the endpoint yet) is worth retrying; 409 (recon-engine holds
    this bill with different amounts) never will be, so a person must look."""
    [(invoice_id,)] = h.sql("SELECT invoice_id FROM extractor.outbox WHERE status = 'sent' LIMIT 1")
    sender = h.app.state.sender

    def resend(status: int) -> tuple:
        h.recon.force = status
        h.sql(
            "UPDATE extractor.outbox SET status = 'pending', next_attempt_at = now()"
            " WHERE invoice_id = %s",
            (invoice_id,),
        )
        assert h.run(sender.send_one()) is True
        [row] = h.sql(
            "SELECT status, response_status FROM extractor.outbox WHERE invoice_id = %s",
            (invoice_id,),
        )
        return row

    try:
        assert resend(404) == ("pending", 404)
        assert resend(409) == ("failed", 409)
        events = h.sql(
            "SELECT event FROM extractor.invoice_events WHERE invoice_id = %s ORDER BY id",
            (invoice_id,),
        )
        assert events[-1] == ("send_failed",)
    finally:
        h.recon.force = None


def test_the_signed_in_reviewer_is_recorded_not_the_name_in_the_body(h) -> None:
    f = clean_pdfs(h)[6]
    h.answer(f)
    inv = h.upload(f).json()
    url = f"/invoices/{inv['id']}"

    # No reviewer anywhere: refused, nothing written.
    assert h.post(f"{url}/approve", {}).status_code == 422
    assert h.post(f"{url}/approve", {}, {"X-Reviewer": "  "}).status_code == 422
    assert h.post(f"{url}/approve", {"reviewer": "r" * 101}).status_code == 422
    assert h.get(url).json()["status"] == "extracted"

    # Through the dashboard's proxy the header wins over the body.
    confirmed = h.patch(url, {"reviewer": "mallory", "fields": {}}, {"X-Reviewer": "asha"})
    assert confirmed.status_code == 200
    approved = h.post(f"{url}/approve", {}, {"X-Reviewer": "asha"})
    assert approved.status_code == 200, approved.text

    events = approved.json()["events"]
    assert [(e["event"], e["actor"]) for e in events] == [
        ("uploaded", ""),
        ("corrected", "asha"),
        ("approved", "asha"),
    ]
