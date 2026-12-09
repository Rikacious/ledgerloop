"""LLM cost in integer micro-USD, and its rupee equivalent.

A price in USD per million tokens is numerically the price in micro-USD per token, so the
table below holds micro-USD per *million* tokens as integers (USD 4 / MTok = 4_000_000) and
cost = tokens x price / 1,000,000, rounded half up. No float touches a price.

Rupees: `USD_INR` is a configured, documented assumption (DOCUMENTATION §9), not a live rate.
It is held as paise per USD (88.00 -> 8_800).
"""

from dataclasses import dataclass

from invoice_extractor.extract.provider import Hop


@dataclass(frozen=True)
class Price:
    """micro-USD per million tokens."""

    input: int
    output: int
    cache_read: int
    cache_write: int  # 5-minute cache write: 1.25 x input
    # Haiku 5.5 charges more for prompts over 100K tokens.
    long_prompt_tokens: int | None = None
    long_input: int = 0
    long_output: int = 0


def _usd(per_mtok: str) -> int:
    """'0.125' (USD per MTok) -> 125_000 (micro-USD per MTok), without a float."""
    whole, _, frac = per_mtok.partition(".")
    return int(whole) * 1_000_000 + int(frac.ljust(6, "0") or "0")


# Claude API list prices, USD per MTok (input / output; cache read; 5-minute cache write).
PRICES: dict[str, Price] = {
    "claude-opus-5-5": Price(_usd("4"), _usd("20"), _usd("0.20"), _usd("5")),
    "claude-sonnet-5-5": Price(_usd("2"), _usd("10"), _usd("0.10"), _usd("2.50")),
    "claude-haiku-5-5": Price(
        _usd("0.10"),
        _usd("0.50"),
        _usd("0.01"),
        _usd("0.125"),
        long_prompt_tokens=100_000,
        long_input=_usd("0.50"),
        long_output=_usd("2.50"),
    ),
    # Possible server-side fallback targets.
    "claude-opus-5": Price(_usd("5"), _usd("25"), _usd("0.50"), _usd("6.25")),
    "claude-opus-4-8": Price(_usd("5"), _usd("25"), _usd("0.50"), _usd("6.25")),
}


def _div_half_up(n: int, d: int) -> int:
    return (2 * n + d) // (2 * d)


# Models with no per-token charge (decision 38): a local model served by Ollama, and Gemini's
# free tier. The prefix is set by the provider, so a paid Gemini call ("gemini/...") can never
# be priced at zero by mistake. Electricity and hardware are not counted.
FREE_PREFIXES = ("ollama/", "gemini-free/")


def hop_cost_micro_usd(hop: Hop) -> int | None:
    """None if the model has no price in the table (logged; the tokens are still stored)."""
    if hop.model.startswith(FREE_PREFIXES):
        return 0
    p = PRICES.get(hop.model)
    if p is None:
        return None
    prompt = hop.input_tokens + hop.cache_read_tokens + hop.cache_write_tokens
    long = p.long_prompt_tokens is not None and prompt > p.long_prompt_tokens
    pin, pout = (p.long_input, p.long_output) if long else (p.input, p.output)
    total = (
        hop.input_tokens * pin
        + hop.output_tokens * pout
        + hop.cache_read_tokens * p.cache_read
        + hop.cache_write_tokens * p.cache_write
    )
    return _div_half_up(total, 1_000_000)


def cost_micro_usd(hops: tuple[Hop, ...]) -> int | None:
    costs = [hop_cost_micro_usd(h) for h in hops]
    return None if any(c is None for c in costs) else sum(c for c in costs if c is not None)


def parse_usd_inr(text: str) -> int:
    """'88.00' -> 8800 paise per USD. At most 2 decimals."""
    whole, dot, frac = text.strip().partition(".")
    if not whole.isdigit() or (dot and (not frac.isdigit() or len(frac) > 2)):
        raise ValueError(f"USD_INR must look like 88.00, got {text!r}")
    return int(whole) * 100 + (int(frac.ljust(2, "0")) if dot else 0)


def micro_usd_to_paise(micro_usd: int, paise_per_usd: int) -> int:
    """Rounded half up to the paisa. For reports, sum the micro-USD first and convert once."""
    return _div_half_up(micro_usd * paise_per_usd, 1_000_000)
