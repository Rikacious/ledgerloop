"""Claude as the extraction provider (Anthropic Python SDK, async client).

One request per invoice:
- the file as a `document` block (PDF) or an `image` block (JPEG/PNG), then a short instruction;
- structured output: `output_config.format` with the JSON schema from `schema.py`, so the
  reply is schema-valid JSON (or a refusal / truncation, checked first);
- `output_config.effort` from config. Opus 5.5 always thinks, and effort is the control;
- server-side refusal fallback, `fallbacks="default"` under the `server-side-fallback-2026-07-01`
  beta. On a model without fallbacks the API runs the request on that model alone, so it is safe
  on every model; it can be switched off.

Transient failures (429, 5xx, connection) are retried by the SDK itself (`max_retries`, with
backoff); what is left when they run out is raised as ProviderError("unavailable").
"""

import base64
import time

import anthropic

from invoice_extractor.extract.prompt import SYSTEM_PROMPT, USER_TEXT
from invoice_extractor.extract.provider import Hop, ProviderError, ProviderResult
from invoice_extractor.extract.schema import InvoiceExtraction, response_schema

FALLBACK_BETA = "server-side-fallback-2026-07-01"
MEDIA_TYPES = {"application/pdf", "image/jpeg", "image/png"}


def content_block(data: bytes, media_type: str) -> dict:
    source = {
        "type": "base64",
        "media_type": media_type,
        "data": base64.standard_b64encode(data).decode("ascii"),
    }
    if media_type == "application/pdf":
        return {"type": "document", "source": source}
    if media_type in MEDIA_TYPES:
        return {"type": "image", "source": source}
    raise ValueError(f"unsupported media type {media_type}")


def request_params(
    model: str, data: bytes, media_type: str, effort: str, max_tokens: int, fallbacks: bool
) -> dict:
    """The request body, separate from sending it so the eval's dry run can count its tokens."""
    params: dict = {
        "model": model,
        "max_tokens": max_tokens,
        "system": SYSTEM_PROMPT,
        "messages": [
            {
                "role": "user",
                "content": [content_block(data, media_type), {"type": "text", "text": USER_TEXT}],
            }
        ],
        "output_config": {
            "effort": effort,
            "format": {"type": "json_schema", "schema": response_schema()},
        },
    }
    if fallbacks:
        params["betas"] = [FALLBACK_BETA]
        params["fallbacks"] = "default"
    return params


def hops_of(message) -> tuple[Hop, ...]:
    """Per-model token counts. With a fallback, `usage.iterations` has one entry per hop, each
    naming its model, so each hop can be priced at its own model's rate."""
    usage = message.usage
    iterations = getattr(usage, "iterations", None) or []
    hops = [
        Hop(
            model=it.model or message.model,
            input_tokens=it.input_tokens,
            output_tokens=it.output_tokens,
            cache_read_tokens=it.cache_read_input_tokens or 0,
            cache_write_tokens=it.cache_creation_input_tokens or 0,
        )
        for it in iterations
        if it.type in ("message", "fallback_message")
    ]
    if hops:
        return tuple(hops)
    return (
        Hop(
            model=message.model,
            input_tokens=usage.input_tokens,
            output_tokens=usage.output_tokens,
            cache_read_tokens=usage.cache_read_input_tokens or 0,
            cache_write_tokens=usage.cache_creation_input_tokens or 0,
        ),
    )


class AnthropicProvider:
    def __init__(
        self,
        model: str,
        *,
        client: anthropic.AsyncAnthropic | None = None,
        effort: str = "medium",
        max_tokens: int = 16_000,
        fallbacks: bool = True,
        max_retries: int = 2,
    ) -> None:
        self.model = model
        self.effort = effort
        self.max_tokens = max_tokens
        self.fallbacks = fallbacks
        # The zero-argument client reads ANTHROPIC_API_KEY (or an `ant auth login` profile).
        self.client = client or anthropic.AsyncAnthropic(max_retries=max_retries)

    async def extract(self, data: bytes, media_type: str) -> ProviderResult:
        params = request_params(
            self.model, data, media_type, self.effort, self.max_tokens, self.fallbacks
        )
        started = time.perf_counter()
        try:
            # The beta namespace because `fallbacks` and `betas` are beta parameters.
            message = await self.client.beta.messages.create(**params)
        # Most specific first: each of these subclasses APIStatusError.
        except anthropic.BadRequestError as e:
            raise ProviderError("config", f"bad request: {e.message}", self.model) from e
        except anthropic.AuthenticationError as e:
            raise ProviderError("config", "invalid or missing API key", self.model) from e
        except anthropic.PermissionDeniedError as e:
            raise ProviderError("config", f"permission denied: {e.message}", self.model) from e
        except anthropic.NotFoundError as e:
            raise ProviderError("config", f"not found (model?): {e.message}", self.model) from e
        except anthropic.RateLimitError as e:
            raise ProviderError("unavailable", "rate limited after retries", self.model) from e
        except anthropic.APIStatusError as e:
            raise ProviderError("unavailable", f"HTTP {e.status_code}", self.model) from e
        except anthropic.APIConnectionError as e:
            raise ProviderError("unavailable", "could not reach the API", self.model) from e
        except anthropic.AnthropicError as e:
            raise ProviderError("config", f"{type(e).__name__}: {e}", self.model) from e
        except TypeError as e:
            # anthropic 2.18 resolves credentials lazily and raises a plain TypeError when
            # there are none (no ANTHROPIC_API_KEY, no `ant auth login` profile). Found in the
            # compose end-to-end check; any other TypeError is a bug and propagates.
            if "authentication method" not in str(e):
                raise
            raise ProviderError(
                "config",
                "no API credentials: set ANTHROPIC_API_KEY or run `ant auth login`",
                self.model,
            ) from e
        latency_ms = round((time.perf_counter() - started) * 1000)
        hops = hops_of(message)

        # Check why it stopped before reading the content: a refusal has no usable output.
        if message.stop_reason == "refusal":
            category = getattr(message.stop_details, "category", None)
            raise ProviderError(
                "refused", f"declined (category {category})", message.model, hops, latency_ms
            )
        if message.stop_reason == "max_tokens":
            raise ProviderError(
                "truncated",
                f"stopped at max_tokens={self.max_tokens}",
                message.model,
                hops,
                latency_ms,
            )
        text = next((b.text for b in message.content if b.type == "text"), None)
        if text is None:
            raise ProviderError(
                "invalid_output",
                f"no text block (stop {message.stop_reason})",
                message.model,
                hops,
                latency_ms,
            )
        try:
            extraction = InvoiceExtraction.model_validate_json(text)
        except ValueError as e:
            raise ProviderError(
                "invalid_output", str(e)[:500], message.model, hops, latency_ms
            ) from e
        return ProviderResult(
            extraction=extraction,
            model=self.model,
            served_model=message.model,
            hops=hops,
            latency_ms=latency_ms,
            stop_reason=message.stop_reason or "",
        )
