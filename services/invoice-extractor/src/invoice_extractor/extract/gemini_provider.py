"""Gemini as the extraction provider, for the free tier and synthetic invoices only (decision 38).

The Gemini API's free tier may use prompts to improve Google's products, so it must never see
a real invoice: this provider exists so the eval can compare a hosted model at no cost.

One `generate_content` call per invoice through the official `google-genai` SDK (its async
client): the file as an inline part (Gemini reads PDFs and images natively), then the same
instruction Claude gets. `response_json_schema` carries our JSON schema; `temperature` 0.
The API key comes only from `GEMINI_API_KEY`.

The model is recorded as `gemini-free/<name>` (priced at zero by `cost.py`) when the tier is
free, and `gemini/<name>` otherwise (no price in the table: the cost shows as unknown).
"""

import time

import httpx
from google import genai
from google.genai import errors, types

from invoice_extractor.extract.prompt import SYSTEM_PROMPT, USER_TEXT
from invoice_extractor.extract.provider import Hop, ProviderError, ProviderResult
from invoice_extractor.extract.schema import InvoiceExtraction, response_schema

FREE_PREFIX = "gemini-free/"
PAID_PREFIX = "gemini/"
MEDIA_TYPES = {"application/pdf", "image/jpeg", "image/png"}

# finish_reason values that mean the model declined, rather than ran out of room.
REFUSALS = frozenset(
    {"SAFETY", "RECITATION", "BLOCKLIST", "PROHIBITED_CONTENT", "SPII", "IMAGE_SAFETY"}
)


def generate_config(max_output_tokens: int) -> types.GenerateContentConfig:
    return types.GenerateContentConfig(
        system_instruction=SYSTEM_PROMPT,
        temperature=0,
        max_output_tokens=max_output_tokens,
        response_mime_type="application/json",
        response_json_schema=response_schema(),
    )


def contents(data: bytes, media_type: str) -> list:
    if media_type not in MEDIA_TYPES:
        raise ValueError(f"unsupported media type {media_type}")
    return [types.Part.from_bytes(data=data, mime_type=media_type), USER_TEXT]


def _name(value) -> str:
    """An SDK enum, or a plain string, as its name ("MAX_TOKENS")."""
    return getattr(value, "name", None) or str(value or "")


class GeminiProvider:
    def __init__(
        self,
        name: str,
        *,
        client=None,
        free_tier: bool = True,
        max_output_tokens: int = 16_000,
    ) -> None:
        self.name = name
        self.model = (FREE_PREFIX if free_tier else PAID_PREFIX) + name
        self.max_output_tokens = max_output_tokens
        # The client reads GEMINI_API_KEY from the environment.
        self.client = client or genai.Client()

    async def extract(self, data: bytes, media_type: str) -> ProviderResult:
        started = time.perf_counter()
        try:
            response = await self.client.aio.models.generate_content(
                model=self.name,
                contents=contents(data, media_type),
                config=generate_config(self.max_output_tokens),
            )
        except errors.ClientError as e:
            if e.code == 429:
                raise ProviderError(
                    "unavailable", "rate limited (free-tier quota?)", self.model
                ) from e
            raise ProviderError("config", f"HTTP {e.code}: {e.message}", self.model) from e
        except errors.ServerError as e:
            raise ProviderError("unavailable", f"HTTP {e.code}", self.model) from e
        except httpx.TransportError as e:
            raise ProviderError("unavailable", "could not reach the Gemini API", self.model) from e
        latency_ms = round((time.perf_counter() - started) * 1000)

        usage = response.usage_metadata
        hops = (
            Hop(
                model=self.model,
                input_tokens=(usage.prompt_token_count or 0) if usage else 0,
                # Thinking tokens are billed as output.
                output_tokens=(
                    (usage.candidates_token_count or 0) + (usage.thoughts_token_count or 0)
                )
                if usage
                else 0,
            ),
        )
        feedback = response.prompt_feedback
        if feedback is not None and feedback.block_reason is not None:
            raise ProviderError(
                "refused",
                f"prompt blocked ({_name(feedback.block_reason)})",
                self.model,
                hops,
                latency_ms,
            )
        candidate = (response.candidates or [None])[0]
        reason = _name(candidate.finish_reason) if candidate is not None else ""
        if reason == "MAX_TOKENS":
            raise ProviderError(
                "truncated",
                f"stopped at max_output_tokens={self.max_output_tokens}",
                self.model,
                hops,
                latency_ms,
            )
        if reason in REFUSALS:
            raise ProviderError("refused", f"declined ({reason})", self.model, hops, latency_ms)
        text = response.text
        if not text:
            raise ProviderError(
                "invalid_output",
                f"no text (finish {reason or 'unknown'})",
                self.model,
                hops,
                latency_ms,
            )
        try:
            extraction = InvoiceExtraction.model_validate_json(text)
        except ValueError as e:
            raise ProviderError("invalid_output", str(e)[:500], self.model, hops, latency_ms) from e
        return ProviderResult(
            extraction=extraction,
            model=self.model,
            served_model=self.model,
            hops=hops,
            latency_ms=latency_ms,
            stop_reason=reason,
        )
