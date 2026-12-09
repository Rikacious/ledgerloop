"""Settings from environment variables (DOCUMENTATION §9). API keys are never read here:
the Anthropic and Gemini clients read ANTHROPIC_API_KEY / GEMINI_API_KEY themselves, so a key
never sits in our objects or logs."""

import os
from dataclasses import dataclass
from pathlib import Path

from invoice_extractor.db.migrate import MIGRATIONS_DIR
from invoice_extractor.extract.cost import parse_usd_inr

EFFORTS = ("low", "medium", "high", "xhigh", "max")
PROVIDERS = ("anthropic", "ollama", "gemini")
# LLM_MODEL's default depends on the provider (decision 38).
DEFAULT_MODELS = {
    "anthropic": "claude-opus-5-5",
    "ollama": "qwen2.5vl:7b",
    "gemini": "gemini-3.5-flash-lite",
}


def _int(name: str, default: int, minimum: int = 1) -> int:
    raw = os.environ.get(name)
    value = default if raw in (None, "") else int(raw)
    if value < minimum:
        raise ValueError(f"{name} must be at least {minimum}, got {value}")
    return value


@dataclass(frozen=True)
class Settings:
    database_url: str
    llm_provider: str = "anthropic"
    llm_model: str = "claude-opus-5-5"
    llm_effort: str = "medium"
    llm_max_tokens: int = 16_000
    llm_fallbacks: bool = True
    llm_max_retries: int = 2
    llm_max_concurrency: int = 4
    llm_requests_per_min: int = 50
    paise_per_usd: int = 8_800  # USD_INR=88.00, an assumption (§9)
    max_invoice_bytes: int = 10 * 1024 * 1024
    recon_url: str = "http://localhost:8080"
    outbox_poll_ms: int = 1_000
    outbox_lease_secs: int = 30
    outbox_backoff_base_secs: int = 2
    outbox_backoff_cap_secs: int = 300
    migrations_dir: Path = MIGRATIONS_DIR
    ollama_url: str = "http://localhost:11434"
    # Gemini's free tier may use prompts to improve Google's products: synthetic data only.
    gemini_free_tier: bool = True
    # Development only: answer from a datagen-invoices answer key instead of calling the LLM.
    fake_dir: Path | None = None

    @classmethod
    def from_env(cls) -> "Settings":
        url = os.environ.get("EXTRACTOR_DATABASE_URL") or os.environ.get("DATABASE_URL")
        if not url:
            raise ValueError("set EXTRACTOR_DATABASE_URL or DATABASE_URL")
        effort = os.environ.get("LLM_EFFORT", "medium")
        if effort not in EFFORTS:
            raise ValueError(f"LLM_EFFORT must be one of {EFFORTS}, got {effort!r}")
        fallbacks = os.environ.get("LLM_FALLBACKS", "default")
        if fallbacks not in ("default", "off"):
            raise ValueError(f"LLM_FALLBACKS must be 'default' or 'off', got {fallbacks!r}")
        provider = os.environ.get("LLM_PROVIDER", "anthropic")
        if provider not in PROVIDERS:
            raise ValueError(f"LLM_PROVIDER must be one of {PROVIDERS}, got {provider!r}")
        tier = os.environ.get("GEMINI_TIER", "free")
        if tier not in ("free", "paid"):
            raise ValueError(f"GEMINI_TIER must be 'free' or 'paid', got {tier!r}")
        return cls(
            database_url=url,
            llm_provider=provider,
            llm_model=os.environ.get("LLM_MODEL") or DEFAULT_MODELS[provider],
            llm_effort=effort,
            llm_max_tokens=_int("LLM_MAX_TOKENS", 16_000),
            llm_fallbacks=fallbacks == "default",
            llm_max_retries=_int("LLM_MAX_RETRIES", 2, minimum=0),
            llm_max_concurrency=_int("LLM_MAX_CONCURRENCY", 4),
            llm_requests_per_min=_int("LLM_REQUESTS_PER_MIN", 50),
            paise_per_usd=parse_usd_inr(os.environ.get("USD_INR", "88.00")),
            max_invoice_bytes=_int("MAX_INVOICE_MB", 10) * 1024 * 1024,
            recon_url=os.environ.get("RECON_URL", "http://localhost:8080").rstrip("/"),
            outbox_poll_ms=_int("OUTBOX_POLL_MS", 1_000),
            outbox_lease_secs=_int("OUTBOX_LEASE_SECS", 30),
            outbox_backoff_base_secs=_int("OUTBOX_BACKOFF_BASE_SECS", 2),
            outbox_backoff_cap_secs=_int("OUTBOX_BACKOFF_CAP_SECS", 300),
            migrations_dir=Path(os.environ.get("MIGRATIONS_DIR", MIGRATIONS_DIR)),
            ollama_url=os.environ.get("OLLAMA_URL", "http://localhost:11434").rstrip("/"),
            gemini_free_tier=tier == "free",
            fake_dir=Path(d) if (d := os.environ.get("EXTRACTOR_FAKE_DIR")) else None,
        )
