"""The provider interface: one invoice file in, one extraction (plus usage) out.

The pipeline depends on this protocol, not on the Anthropic SDK, so tests and CI run on
`FakeProvider` and a second LLM vendor would be one more class.
"""

from dataclasses import dataclass, field
from typing import Protocol

from invoice_extractor.extract.schema import InvoiceExtraction


@dataclass(frozen=True)
class Hop:
    """Tokens one model used. A server-side fallback makes a call cost more than one hop."""

    model: str
    input_tokens: int
    output_tokens: int
    cache_read_tokens: int = 0
    cache_write_tokens: int = 0


@dataclass(frozen=True)
class ProviderResult:
    extraction: InvoiceExtraction
    model: str  # requested
    served_model: str  # answered (differs after a fallback)
    hops: tuple[Hop, ...]
    latency_ms: int
    stop_reason: str


@dataclass
class ProviderError(Exception):
    """A call that returned no usable extraction.

    kind:
    - refused: the model (and any fallback) declined; the invoice goes to review;
    - truncated: hit max_tokens; review;
    - invalid_output: the JSON didn't match the schema; review;
    - unavailable: rate limited, overloaded or unreachable after the SDK's retries; try later;
    - config: bad key, permission or request; an operator has to fix it.
    """

    kind: str
    detail: str
    model: str = ""
    hops: tuple[Hop, ...] = field(default=())  # a refusal or truncation still costs tokens
    latency_ms: int = 0

    def __str__(self) -> str:
        return f"{self.kind}: {self.detail}"


REVIEWABLE = frozenset({"refused", "truncated", "invalid_output"})


class Provider(Protocol):
    model: str

    async def extract(self, data: bytes, media_type: str) -> ProviderResult:
        """Raise ProviderError when there is no extraction."""
        ...
