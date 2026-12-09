"""Extraction pipeline with FakeProvider (and a stub SDK client): schema, provider error
handling, cost, cache, rate limit, evidence check and the review decision. No real API call."""

import asyncio
import json
from pathlib import Path
from types import SimpleNamespace

import anthropic
import httpx2  # the HTTP client anthropic 2.x is built on (not httpx)
import pytest

from invoice_extractor.extract.anthropic_provider import (
    FALLBACK_BETA,
    AnthropicProvider,
    request_params,
)
from invoice_extractor.extract.cache import MemoryCache, NoCache
from invoice_extractor.extract.cost import (
    cost_micro_usd,
    hop_cost_micro_usd,
    micro_usd_to_paise,
    parse_usd_inr,
)
from invoice_extractor.extract.fake import FakeProvider, extraction_from_truth, with_read
from invoice_extractor.extract.pipeline import Extractor, sha256_hex
from invoice_extractor.extract.provider import Hop, ProviderError
from invoice_extractor.extract.ratelimit import RateLimiter
from invoice_extractor.extract.schema import InvoiceExtraction, response_schema

PROBLEM_RULE = {
    "bad_gstin_check": "supplier_gstin",
    "wrong_tax_split": "tax_heads",
    "line_sum_mismatch": "line_sum",
    "tax_rate_mismatch": "line_tax",
    "invoice_no_too_long": "invoice_no",
}


def run(coro):
    return asyncio.run(coro)


def extractor(provider, cache=None) -> Extractor:
    return Extractor(provider, cache or MemoryCache(), RateLimiter(4, 1_000), paise_per_usd=8_800)


def load(invoice_dir: Path, r: dict) -> bytes:
    return (invoice_dir / r["file"]).read_bytes()


# --- schema ------------------------------------------------------------------------------


def _objects(node):
    if isinstance(node, dict):
        if node.get("type") == "object":
            yield node
        for v in node.values():
            yield from _objects(v)
    elif isinstance(node, list):
        for v in node:
            yield from _objects(v)


def test_schema_meets_structured_output_limits() -> None:
    schema = response_schema()
    objects = list(_objects(schema))
    assert len(objects) == 3  # Read, LineRead, InvoiceExtraction
    for obj in objects:
        assert obj["additionalProperties"] is False
        assert set(obj["required"]) == set(obj["properties"])  # every field is required
    text = json.dumps(schema)
    for unsupported in ("minLength", "maxLength", "minimum", "maximum", "multipleOf"):
        assert unsupported not in text


def test_extraction_round_trips(truth) -> None:
    x = extraction_from_truth(truth[0])
    assert InvoiceExtraction.model_validate_json(x.model_dump_json()) == x


# --- request and provider ----------------------------------------------------------------


def test_request_params() -> None:
    pdf = request_params("claude-opus-5-5", b"%PDF", "application/pdf", "medium", 100, True)
    block = pdf["messages"][0]["content"][0]
    assert block["type"] == "document" and block["source"]["media_type"] == "application/pdf"
    assert pdf["output_config"]["effort"] == "medium"
    assert pdf["output_config"]["format"]["type"] == "json_schema"
    assert pdf["betas"] == [FALLBACK_BETA] and pdf["fallbacks"] == "default"
    jpg = request_params("claude-haiku-5-5", b"\xff\xd8", "image/jpeg", "low", 100, False)
    assert jpg["messages"][0]["content"][0]["type"] == "image"
    assert "fallbacks" not in jpg and "betas" not in jpg
    with pytest.raises(ValueError):
        request_params("m", b"", "text/plain", "low", 100, False)


class StubMessages:
    def __init__(self, outcome) -> None:
        self.outcome = outcome
        self.params: dict = {}

    async def create(self, **params):
        self.params = params
        if isinstance(self.outcome, Exception):
            raise self.outcome
        return self.outcome


def stub_provider(outcome) -> tuple[AnthropicProvider, StubMessages]:
    messages = StubMessages(outcome)
    client = SimpleNamespace(beta=SimpleNamespace(messages=messages))
    return AnthropicProvider("claude-opus-5-5", client=client), messages  # type: ignore[arg-type]


def message(stop_reason: str, text: str | None, iterations=None, model="claude-opus-5-5"):
    usage = SimpleNamespace(
        input_tokens=3_000,
        output_tokens=900,
        cache_read_input_tokens=0,
        cache_creation_input_tokens=0,
        iterations=iterations,
    )
    content = [SimpleNamespace(type="text", text=text)] if text is not None else []
    return SimpleNamespace(
        model=model,
        stop_reason=stop_reason,
        stop_details=SimpleNamespace(category="cyber"),
        content=content,
        usage=usage,
    )


def test_provider_parses_structured_output(truth) -> None:
    x = extraction_from_truth(truth[0])
    provider, messages = stub_provider(message("end_turn", x.model_dump_json()))
    result = run(provider.extract(b"%PDF-1.4", "application/pdf"))
    assert result.extraction == x
    assert result.hops == (Hop("claude-opus-5-5", 3_000, 900),)
    assert messages.params["fallbacks"] == "default"


@pytest.mark.parametrize(
    ("stop", "text", "kind"),
    [
        ("refusal", None, "refused"),
        ("max_tokens", '{"supplier', "truncated"),
        ("end_turn", '{"not": "an invoice"}', "invalid_output"),
        ("end_turn", None, "invalid_output"),
    ],
)
def test_provider_stop_reasons(stop: str, text: str | None, kind: str) -> None:
    provider, _ = stub_provider(message(stop, text))
    with pytest.raises(ProviderError) as e:
        run(provider.extract(b"%PDF", "application/pdf"))
    assert e.value.kind == kind
    assert e.value.hops  # the tokens are still counted, and billed


def _http_error(cls, status: int):
    request = httpx2.Request("POST", "https://api.anthropic.com/v1/messages")
    return cls("boom", response=httpx2.Response(status, request=request), body=None)


@pytest.mark.parametrize(
    ("error", "kind"),
    [
        (_http_error(anthropic.BadRequestError, 400), "config"),
        (_http_error(anthropic.AuthenticationError, 401), "config"),
        (_http_error(anthropic.NotFoundError, 404), "config"),
        (_http_error(anthropic.RateLimitError, 429), "unavailable"),
        (_http_error(anthropic.InternalServerError, 500), "unavailable"),
        (
            anthropic.APIConnectionError(
                request=httpx2.Request("POST", "https://api.anthropic.com/v1/messages")
            ),
            "unavailable",
        ),
    ],
)
def test_provider_maps_api_errors(error: Exception, kind: str) -> None:
    provider, _ = stub_provider(error)
    with pytest.raises(ProviderError) as e:
        run(provider.extract(b"%PDF", "application/pdf"))
    assert e.value.kind == kind


def test_fallback_hops_are_priced_per_model(truth) -> None:
    iterations = [
        SimpleNamespace(
            type="message",
            model="claude-opus-5-5",
            input_tokens=3_000,
            output_tokens=100,
            cache_read_input_tokens=0,
            cache_creation_input_tokens=0,
        ),
        SimpleNamespace(
            type="fallback_message",
            model="claude-opus-4-8",
            input_tokens=3_000,
            output_tokens=800,
            cache_read_input_tokens=0,
            cache_creation_input_tokens=0,
        ),
    ]
    x = extraction_from_truth(truth[0])
    provider, _ = stub_provider(
        message("end_turn", x.model_dump_json(), iterations, model="claude-opus-4-8")
    )
    result = run(provider.extract(b"%PDF", "application/pdf"))
    assert result.served_model == "claude-opus-4-8"
    assert [h.model for h in result.hops] == ["claude-opus-5-5", "claude-opus-4-8"]
    # 3,000 x 4 + 100 x 20 = 14,000; 3,000 x 5 + 800 x 25 = 35,000 (micro-USD)
    assert cost_micro_usd(result.hops) == 49_000


# --- cost --------------------------------------------------------------------------------


def test_cost_arithmetic() -> None:
    # Opus 5.5: 3,000 in x $4/MTok + 900 out x $20/MTok = 12,000 + 18,000 micro-USD = $0.03
    assert hop_cost_micro_usd(Hop("claude-opus-5-5", 3_000, 900)) == 30_000
    # Haiku 5.5: 3,000 x 0.10 + 900 x 0.50 = 300 + 450
    assert hop_cost_micro_usd(Hop("claude-haiku-5-5", 3_000, 900)) == 750
    # ... and above 100K prompt tokens, the long-prompt rate: 100,001 x 0.50 + 10 x 2.50
    assert hop_cost_micro_usd(Hop("claude-haiku-5-5", 100_001, 10)) == 50_026
    # Cache reads and writes: 1,000 x 0.20 + 1,000 x 5 on Opus 5.5
    assert hop_cost_micro_usd(Hop("claude-opus-5-5", 0, 0, 1_000, 1_000)) == 5_200
    assert hop_cost_micro_usd(Hop("some-new-model", 1, 1)) is None
    assert cost_micro_usd((Hop("claude-opus-5-5", 1, 0), Hop("x", 1, 0))) is None
    # $0.03 at Rs 88.00 / USD = Rs 2.64
    assert parse_usd_inr("88.00") == 8_800 and parse_usd_inr("88.5") == 8_850
    assert micro_usd_to_paise(30_000, 8_800) == 264
    assert micro_usd_to_paise(750, 8_800) == 7  # 6.6 paise, half up
    for bad in ("", "88.001", "-1", "eighty"):
        with pytest.raises(ValueError):
            parse_usd_inr(bad)


# --- cache and rate limit ----------------------------------------------------------------


def test_cache_prevents_a_second_call(invoice_dir, truth) -> None:
    r = truth[0]
    data = load(invoice_dir, r)
    provider = FakeProvider({sha256_hex(data): extraction_from_truth(r)}, model="claude-opus-5-5")
    ex = extractor(provider)
    first = run(ex.run(data, r["media_type"]))
    second = run(ex.run(data, r["media_type"]))
    assert provider.calls == 1
    assert not first.cache_hit and first.cost_micro_usd == 1_000 * 4 + 500 * 20
    assert second.cache_hit and second.cost_micro_usd == 0 and second.latency_ms == 0
    assert second.extraction == first.extraction and second.status == first.status
    # Without a cache, every run is a call (the eval's measured runs).
    no_cache = extractor(provider, NoCache())
    run(no_cache.run(data, r["media_type"]))
    assert provider.calls == 2


def test_limiter_caps_concurrency() -> None:
    limiter = RateLimiter(3, 1_000)
    active = peak = 0

    async def call() -> None:
        nonlocal active, peak
        async with limiter:
            active += 1
            peak = max(peak, active)
            await asyncio.sleep(0.01)
            active -= 1

    async def main() -> None:
        await asyncio.gather(*(call() for _ in range(12)))

    run(main())
    assert peak == 3


def test_limiter_spaces_requests_per_minute() -> None:
    now = [0.0]
    slept: list[float] = []

    async def fake_sleep(s: float) -> None:
        slept.append(s)
        now[0] += s

    limiter = RateLimiter(10, 2, clock=lambda: now[0], sleep=fake_sleep)

    async def main() -> list[float]:
        starts = []
        for _ in range(5):
            async with limiter:
                starts.append(now[0])
            now[0] += 1.0
        return starts

    starts = run(main())
    # Two per minute: 0 and 1, then 60 and 61, then 120.
    assert starts == [0.0, 1.0, 60.0, 61.0, 120.0]
    assert limiter.waited_s == pytest.approx(sum(slept))


# --- the review decision on generated invoices ------------------------------------------


def test_perfect_reads_get_exactly_the_injected_rule_flags(invoice_dir, truth) -> None:
    """Every generated file through the pipeline with a perfect reader: a clean invoice is
    `extracted` with no reasons, including the evidence check against the real PDF text
    layer; a problem invoice fails exactly its rule (duplicates are the database's job)."""
    provider = FakeProvider(
        {sha256_hex(load(invoice_dir, r)): extraction_from_truth(r) for r in truth}
    )
    ex = extractor(provider)
    pdfs = 0
    for r in truth:
        out = run(ex.run(load(invoice_dir, r), r["media_type"]))
        expected = {PROBLEM_RULE[p] for p in r["problems"] if p in PROBLEM_RULE}
        assert {(x.code, x.field) for x in out.reasons} == {("rule_failed", e) for e in expected}, (
            r["file"]
        )
        assert out.status == ("needs_review" if expected else "extracted")
        if r["media_type"] == "application/pdf":
            pdfs += 1
            assert out.text_layer
    assert 0 < pdfs < len(truth)  # both PDFs and scans were exercised


def _clean_pdf(truth) -> dict:
    return next(r for r in truth if not r["problems"] and r["media_type"] == "application/pdf")


def test_a_made_up_value_fails_the_evidence_check(invoice_dir, truth) -> None:
    r = _clean_pdf(truth)
    data = load(invoice_dir, r)
    x = extraction_from_truth(r)
    # The model claims a grand total, with "evidence", that the page doesn't contain.
    wrong = with_read(x, "grand_total", "9,99,999.00")
    out = run(extractor(FakeProvider(lambda d, m: wrong)).run(data, r["media_type"]))
    assert ("evidence_not_found", "grand_total") in {(x.code, x.field) for x in out.reasons}
    # ... and a value that doesn't match its own (real) evidence.
    mismatch = with_read(x, "invoice_no", "INV-WRONG", evidence=r["invoice_no"])
    out = run(extractor(FakeProvider(lambda d, m: mismatch)).run(data, r["media_type"]))
    assert ("evidence_not_found", "invoice_no") in {(x.code, x.field) for x in out.reasons}


def test_scans_skip_the_evidence_check(invoice_dir, truth) -> None:
    r = next(r for r in truth if r["media_type"] == "image/jpeg" and not r["problems"])
    x = with_read(extraction_from_truth(r), "supplier_name", "Not On The Page Ltd")
    out = run(extractor(FakeProvider(lambda d, m: x)).run(load(invoice_dir, r), "image/jpeg"))
    assert out.status == "extracted" and not out.text_layer


def test_doubt_goes_to_review(invoice_dir, truth) -> None:
    r = _clean_pdf(truth)
    data = load(invoice_dir, r)
    x = extraction_from_truth(r)
    medium = with_read(x, "invoice_date", r["invoice_date"], "medium", r["invoice_date_text"])
    out = run(extractor(FakeProvider(lambda d, m: medium)).run(data, r["media_type"]))
    assert [(x.code, x.field, x.detail) for x in out.reasons] == [
        ("low_confidence", "invoice_date", "medium")
    ]
    lines = x.model_copy(
        update={
            "lines": [li.model_copy(update={"confidence": "low"}) for li in x.lines[:1]]
            + x.lines[1:]
        }
    )
    out = run(extractor(FakeProvider(lambda d, m: lines)).run(data, r["media_type"]))
    assert [(x.code, x.field) for x in out.reasons] == [("low_confidence", "lines[1]")]


def test_unreadable_values_are_reported_by_field(invoice_dir, truth) -> None:
    r = _clean_pdf(truth)
    x = with_read(extraction_from_truth(r), "grand_total", "12,3,4.00")
    # A 2-digit year is ambiguous: still unreadable after normalisation (normalize.py).
    x = with_read(x, "invoice_date", "17/10/26", evidence=r["invoice_date_text"])
    out = run(extractor(FakeProvider(lambda d, m: x)).run(load(invoice_dir, r), r["media_type"]))
    unreadable = {x.field for x in out.reasons if x.code == "unreadable_value"}
    assert unreadable == {"grand_total", "invoice_date"}
    assert out.invoice is None and out.rule_results == [] and out.status == "needs_review"


def test_refusal_goes_to_review_and_outages_propagate(invoice_dir, truth) -> None:
    r = _clean_pdf(truth)
    data = load(invoice_dir, r)
    hops = (Hop("claude-opus-5-5", 2_000, 0),)
    refused = ProviderError("refused", "declined", "claude-opus-5-5", hops, 900)
    out = run(extractor(FakeProvider(lambda d, m: refused)).run(data, r["media_type"]))
    assert out.status == "needs_review"
    assert [x.code for x in out.reasons] == ["llm_refused"]
    assert out.cost_micro_usd == 8_000 and out.extraction is None
    down = ProviderError("unavailable", "HTTP 529")
    with pytest.raises(ProviderError):
        run(extractor(FakeProvider(lambda d, m: down)).run(data, r["media_type"]))


def test_missing_credentials_is_a_config_error(monkeypatch) -> None:
    """A real client with no key: the SDK raises TypeError before sending anything. The mock
    transport guarantees no request leaves the test even on a machine with credentials."""
    monkeypatch.delenv("ANTHROPIC_API_KEY", raising=False)
    monkeypatch.delenv("ANTHROPIC_AUTH_TOKEN", raising=False)
    sent = []

    def handler(request):
        sent.append(request)
        return httpx2.Response(500, request=request)

    client = anthropic.AsyncAnthropic(
        max_retries=0, http_client=httpx2.AsyncClient(transport=httpx2.MockTransport(handler))
    )
    provider = AnthropicProvider("claude-opus-5-5", client=client)
    with pytest.raises(ProviderError) as e:
        run(provider.extract(b"%PDF-1.4", "application/pdf"))
    if sent:
        pytest.skip("this machine has an `ant auth login` profile; can't test the no-key path")
    assert e.value.kind == "config" and "ANTHROPIC_API_KEY" in e.value.detail
