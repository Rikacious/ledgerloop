"""The no-cost providers (decision 38): Ollama over a mock HTTP transport, Gemini with a stub
client returning real SDK response types. No model, no network, no key."""

import asyncio
import json

import httpx
import pytest
from google.genai import errors, types

from invoice_extractor.config import Settings
from invoice_extractor.extract.cost import cost_micro_usd, hop_cost_micro_usd
from invoice_extractor.extract.fake import extraction_from_truth
from invoice_extractor.extract.gemini_provider import GeminiProvider
from invoice_extractor.extract.ollama_provider import OllamaProvider, render_pages
from invoice_extractor.extract.provider import Hop, ProviderError
from invoice_extractor.extract.providers import make_provider
from invoice_extractor.extract.schema import response_schema


def run(coro):
    return asyncio.run(coro)


def first(truth: list[dict], media_type: str) -> dict:
    return next(r for r in truth if r["media_type"] == media_type)


# --- cost ----------------------------------------------------------------------------------


def test_local_and_free_tier_models_cost_zero_but_paid_gemini_is_unpriced() -> None:
    assert hop_cost_micro_usd(Hop("ollama/qwen2.5vl:7b", 5_000, 2_000)) == 0
    assert hop_cost_micro_usd(Hop("gemini-free/gemini-3.5-flash-lite", 5_000, 2_000)) == 0
    assert hop_cost_micro_usd(Hop("gemini/gemini-3.5-flash-lite", 5_000, 2_000)) is None
    assert cost_micro_usd((Hop("ollama/x", 1, 1),)) == 0


# --- Ollama --------------------------------------------------------------------------------


def ollama(handler, **kw) -> OllamaProvider:
    client = httpx.AsyncClient(transport=httpx.MockTransport(handler))
    return OllamaProvider("qwen2.5vl:7b", client=client, **kw)


def ok_reply(extraction_json: str, prompt=3_000, out=900, reason="stop") -> dict:
    return {
        "model": "qwen2.5vl:7b",
        "message": {"role": "assistant", "content": extraction_json},
        "done": True,
        "done_reason": reason,
        "prompt_eval_count": prompt,
        "eval_count": out,
    }


def test_ollama_sends_schema_temperature_0_text_layer_and_page_images(invoice_dir, truth) -> None:
    r = first(truth, "application/pdf")
    data = (invoice_dir / r["file"]).read_bytes()
    want = extraction_from_truth(r)
    seen = []

    def handler(request: httpx.Request) -> httpx.Response:
        seen.append(json.loads(request.content))
        return httpx.Response(200, json=ok_reply(want.model_dump_json()))

    result = run(ollama(handler).extract(data, "application/pdf"))

    body = seen[0]
    assert body["model"] == "qwen2.5vl:7b" and body["stream"] is False
    assert body["format"] == response_schema()
    assert body["options"]["temperature"] == 0
    user = body["messages"][1]
    # The text layer carries the printed invoice number; one PNG per page.
    assert r["invoice_no"] in user["content"]
    assert len(user["images"]) == len(render_pages(data, 110)) >= 1
    assert result.extraction == want
    assert result.model == "ollama/qwen2.5vl:7b"
    assert result.hops == (Hop("ollama/qwen2.5vl:7b", 3_000, 900),)
    assert cost_micro_usd(result.hops) == 0


def test_ollama_sends_a_scan_as_the_image_itself(invoice_dir, truth) -> None:
    r = first(truth, "image/jpeg")
    data = (invoice_dir / r["file"]).read_bytes()
    seen = []

    def handler(request):
        seen.append(json.loads(request.content))
        return httpx.Response(200, json=ok_reply(extraction_from_truth(r).model_dump_json()))

    run(ollama(handler).extract(data, "image/jpeg"))
    user = seen[0]["messages"][1]
    assert len(user["images"]) == 1 and "text layer" not in user["content"]


def test_pdf_pages_render_as_png(invoice_dir, truth) -> None:
    data = (invoice_dir / first(truth, "application/pdf")["file"]).read_bytes()
    pages = render_pages(data, 72)
    assert pages and all(p.startswith(b"\x89PNG") for p in pages)


@pytest.mark.parametrize(
    ("reply", "kind"),
    [
        (ok_reply("{}", reason="length"), "truncated"),
        (ok_reply("{}", out=8_192), "truncated"),
        (ok_reply('{"not": "an extraction"}'), "invalid_output"),
        (ok_reply("not json"), "invalid_output"),
    ],
)
def test_ollama_bad_replies_go_to_review_with_their_tokens(invoice_dir, truth, reply, kind) -> None:
    data = (invoice_dir / first(truth, "image/jpeg")["file"]).read_bytes()
    with pytest.raises(ProviderError) as e:
        run(ollama(lambda req: httpx.Response(200, json=reply)).extract(data, "image/jpeg"))
    assert e.value.kind == kind and e.value.hops  # tokens are still recorded


def test_ollama_errors_map_to_kinds(invoice_dir, truth) -> None:
    data = (invoice_dir / first(truth, "image/jpeg")["file"]).read_bytes()

    def missing(req):
        return httpx.Response(404, json={"error": "model 'qwen2.5vl:7b' not found"})

    with pytest.raises(ProviderError) as e:
        run(ollama(missing).extract(data, "image/jpeg"))
    assert e.value.kind == "config" and "ollama pull qwen2.5vl:7b" in e.value.detail

    with pytest.raises(ProviderError) as e:
        run(
            ollama(lambda req: httpx.Response(500, json={"error": "oom"})).extract(
                data, "image/jpeg"
            )
        )
    assert e.value.kind == "unavailable"

    def down(req):
        raise httpx.ConnectError("refused", request=req)

    with pytest.raises(ProviderError) as e:
        run(ollama(down).extract(data, "image/jpeg"))
    assert e.value.kind == "unavailable" and "not reachable" in e.value.detail


# --- Gemini --------------------------------------------------------------------------------


class StubModels:
    def __init__(self, outcome) -> None:
        self.outcome = outcome
        self.calls: list[dict] = []

    async def generate_content(self, **kw):
        self.calls.append(kw)
        if isinstance(self.outcome, Exception):
            raise self.outcome
        return self.outcome


class StubClient:
    def __init__(self, outcome) -> None:
        self.models = StubModels(outcome)
        self.aio = self  # client.aio.models.generate_content


def response(text: str | None, finish="STOP", block=None) -> types.GenerateContentResponse:
    d: dict = {
        "candidates": [
            {
                "content": {"role": "model", "parts": [{"text": text}] if text else []},
                "finish_reason": finish,
            }
        ],
        "usage_metadata": {
            "prompt_token_count": 2_000,
            "candidates_token_count": 700,
            "thoughts_token_count": 300,
        },
    }
    if block:
        d["prompt_feedback"] = {"block_reason": block}
    return types.GenerateContentResponse.model_validate(d)


def test_gemini_sends_file_schema_and_temperature_0(invoice_dir, truth) -> None:
    r = first(truth, "application/pdf")
    data = (invoice_dir / r["file"]).read_bytes()
    want = extraction_from_truth(r)
    client = StubClient(response(want.model_dump_json()))
    provider = GeminiProvider("gemini-3.5-flash-lite", client=client)

    result = run(provider.extract(data, "application/pdf"))

    call = client.models.calls[0]
    assert call["model"] == "gemini-3.5-flash-lite"
    part = call["contents"][0]
    assert part.inline_data.mime_type == "application/pdf" and part.inline_data.data == data
    config = call["config"]
    assert config.temperature == 0
    assert config.response_mime_type == "application/json"
    assert config.response_json_schema == response_schema()
    assert result.extraction == want
    # Thinking tokens count as output; the free tier is priced at zero.
    assert result.hops == (Hop("gemini-free/gemini-3.5-flash-lite", 2_000, 1_000),)
    assert cost_micro_usd(result.hops) == 0


@pytest.mark.parametrize(
    ("outcome", "kind"),
    [
        (response(None, finish="MAX_TOKENS"), "truncated"),
        (response(None, finish="SAFETY"), "refused"),
        (response(None, block="PROHIBITED_CONTENT"), "refused"),
        (response('{"bad": 1}'), "invalid_output"),
        (
            errors.ClientError(
                429, {"error": {"code": 429, "message": "quota", "status": "RESOURCE_EXHAUSTED"}}
            ),
            "unavailable",
        ),
        (
            errors.ClientError(
                403, {"error": {"code": 403, "message": "key", "status": "PERMISSION_DENIED"}}
            ),
            "config",
        ),
        (
            errors.ServerError(
                503, {"error": {"code": 503, "message": "busy", "status": "UNAVAILABLE"}}
            ),
            "unavailable",
        ),
    ],
)
def test_gemini_outcomes_map_to_kinds(invoice_dir, truth, outcome, kind) -> None:
    data = (invoice_dir / first(truth, "image/jpeg")["file"]).read_bytes()
    provider = GeminiProvider("gemini-3.5-flash-lite", client=StubClient(outcome))
    with pytest.raises(ProviderError) as e:
        run(provider.extract(data, "image/jpeg"))
    assert e.value.kind == kind


def test_paid_gemini_is_never_priced_at_zero() -> None:
    provider = GeminiProvider("gemini-3.5-flash-lite", client=StubClient(None), free_tier=False)
    assert provider.model == "gemini/gemini-3.5-flash-lite"


# --- configuration --------------------------------------------------------------------------


def test_provider_from_settings(monkeypatch) -> None:
    monkeypatch.setenv("DATABASE_URL", "postgresql://x")
    monkeypatch.setenv("LLM_PROVIDER", "ollama")
    monkeypatch.delenv("LLM_MODEL", raising=False)
    s = Settings.from_env()
    p = make_provider(s)
    assert isinstance(p, OllamaProvider) and p.model == "ollama/qwen2.5vl:7b"

    monkeypatch.setenv("LLM_PROVIDER", "gemini")
    monkeypatch.delenv("GEMINI_API_KEY", raising=False)
    with pytest.raises(ProviderError) as e:
        make_provider(Settings.from_env())
    assert e.value.kind == "config" and "GEMINI_API_KEY" in e.value.detail

    monkeypatch.setenv("LLM_PROVIDER", "openai")
    with pytest.raises(ValueError, match="LLM_PROVIDER"):
        Settings.from_env()
