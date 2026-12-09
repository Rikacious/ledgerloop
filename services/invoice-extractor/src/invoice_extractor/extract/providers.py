"""Builds the configured provider (LLM_PROVIDER, decision 38). The SDK-backed providers are
imported lazily, so a machine using one provider doesn't import the others' SDKs."""

import os

from invoice_extractor.config import Settings
from invoice_extractor.extract.provider import Provider, ProviderError


def make_provider(settings: Settings) -> Provider:
    if settings.llm_provider == "ollama":
        from invoice_extractor.extract.ollama_provider import OllamaProvider

        return OllamaProvider(settings.llm_model, base_url=settings.ollama_url)
    if settings.llm_provider == "gemini":
        from invoice_extractor.extract.gemini_provider import GeminiProvider

        if not os.environ.get("GEMINI_API_KEY"):
            raise ProviderError("config", "LLM_PROVIDER=gemini needs GEMINI_API_KEY in .env")
        return GeminiProvider(settings.llm_model, free_tier=settings.gemini_free_tier)
    from invoice_extractor.extract.anthropic_provider import AnthropicProvider

    return AnthropicProvider(
        settings.llm_model,
        effort=settings.llm_effort,
        max_tokens=settings.llm_max_tokens,
        fallbacks=settings.llm_fallbacks,
        max_retries=settings.llm_max_retries,
    )
