"""One invoice file through the whole pipeline:

    sha256 -> cache? -> (rate limit) provider -> cache -> normalise -> parse -> GST rules
           -> evidence check (PDF text layer) -> confidence -> review decision

The duplicate-bill check is not here: it needs the database (service layer).
Unavailable/config provider errors propagate: there is nothing to review, the call failed.
"""

import hashlib
import logging
from dataclasses import dataclass, field

from invoice_extractor.extract.cache import ExtractionCache
from invoice_extractor.extract.convert import Unreadable, to_gst_invoice
from invoice_extractor.extract.cost import cost_micro_usd, micro_usd_to_paise
from invoice_extractor.extract.evidence import evidence_misses, pdf_text
from invoice_extractor.extract.normalize import Change, normalize_extraction
from invoice_extractor.extract.prompt import PROMPT_VERSION
from invoice_extractor.extract.provider import (
    REVIEWABLE,
    Hop,
    Provider,
    ProviderError,
    ProviderResult,
)
from invoice_extractor.extract.ratelimit import RateLimiter
from invoice_extractor.extract.review import (
    Reason,
    confidence_reasons,
    rule_reasons,
    status_for,
)
from invoice_extractor.extract.schema import InvoiceExtraction
from invoice_extractor.gst.rules import GstInvoice, RuleResult, validate

log = logging.getLogger(__name__)


@dataclass
class Outcome:
    sha256: str
    model: str
    prompt_version: str
    status: str
    reasons: list[Reason]
    extraction: InvoiceExtraction | None = None  # the model's output, as returned (cached)
    fields: InvoiceExtraction | None = None  # after normalize_extraction: what is stored
    changes: list[Change] = field(default_factory=list)  # what normalisation altered
    invoice: GstInvoice | None = None
    rule_results: list[RuleResult] = field(default_factory=list)
    served_model: str = ""
    hops: tuple[Hop, ...] = ()
    latency_ms: int = 0  # the provider call; 0 on a cache hit
    stop_reason: str = ""
    cache_hit: bool = False
    cost_micro_usd: int | None = 0  # None: a model with no price in the table
    text_layer: bool = False


def sha256_hex(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


@dataclass
class Assessment:
    fields: InvoiceExtraction
    changes: list[Change]
    invoice: GstInvoice | None
    rule_results: list[RuleResult]
    reasons: list[Reason]
    text_layer: bool


def assess(
    x: InvoiceExtraction,
    data: bytes,
    media_type: str,
    corrected: frozenset[str] = frozenset(),
) -> Assessment:
    """Everything after the model call: normalise, parse, GST rules, confidence, evidence.
    Also run when a reviewer corrects fields, with `corrected` naming the fields they changed
    (normalisation leaves those alone). Deterministic: re-running it costs no model call."""
    text = pdf_text(data) if media_type == "application/pdf" else None
    fields, changes = normalize_extraction(x, text, corrected)
    reasons: list[Reason] = []
    invoice = None
    rule_results: list[RuleResult] = []
    try:
        invoice = to_gst_invoice(fields)
    except Unreadable as e:
        reasons += [Reason("unreadable_value", f, why) for f, why in e.problems]
    if invoice is not None:
        rule_results = validate(invoice)
        reasons += rule_reasons(rule_results)
    reasons += confidence_reasons(fields)
    if text is not None:
        reasons += [
            Reason("evidence_not_found", f, why)
            for f, why in evidence_misses(fields, text, corrected)
        ]
    return Assessment(fields, changes, invoice, rule_results, reasons, text is not None)


class Extractor:
    def __init__(
        self,
        provider: Provider,
        cache: ExtractionCache,
        limiter: RateLimiter,
        *,
        paise_per_usd: int,
    ) -> None:
        self.provider = provider
        self.cache = cache
        self.limiter = limiter
        self.paise_per_usd = paise_per_usd

    async def run(self, data: bytes, media_type: str) -> Outcome:
        digest = sha256_hex(data)
        key = (digest, self.provider.model, PROMPT_VERSION)
        base = {"sha256": digest, "model": self.provider.model, "prompt_version": PROMPT_VERSION}

        result: ProviderResult | None = await self.cache.get(key)
        cache_hit = result is not None
        if result is None:
            try:
                async with self.limiter:
                    result = await self.provider.extract(data, media_type)
            except ProviderError as e:
                if e.kind not in REVIEWABLE:
                    raise
                cost = cost_micro_usd(e.hops)
                self._log(digest, e.model or self.provider.model, e.hops, e.latency_ms, cost, False)
                return Outcome(
                    **base,
                    status=status_for([Reason(f"llm_{e.kind}")]),
                    reasons=[Reason(f"llm_{e.kind}", detail=e.detail)],
                    served_model=e.model,
                    hops=e.hops,
                    latency_ms=e.latency_ms,
                    stop_reason=e.kind,
                    cost_micro_usd=cost,
                )
            await self.cache.put(key, result)

        cost = 0 if cache_hit else cost_micro_usd(result.hops)
        latency = 0 if cache_hit else result.latency_ms
        self._log(digest, result.served_model, result.hops, latency, cost, cache_hit)
        outcome = Outcome(
            **base,
            status="",
            reasons=[],
            extraction=result.extraction,
            served_model=result.served_model,
            hops=result.hops,
            latency_ms=latency,
            stop_reason=result.stop_reason,
            cache_hit=cache_hit,
            cost_micro_usd=cost,
        )
        a = assess(result.extraction, data, media_type)
        outcome.fields, outcome.changes = a.fields, a.changes
        outcome.invoice, outcome.rule_results = a.invoice, a.rule_results
        outcome.reasons, outcome.text_layer = a.reasons, a.text_layer
        outcome.status = status_for(a.reasons)
        return outcome

    def _log(self, digest, model, hops, latency_ms, cost, cache_hit) -> None:
        tokens_in = sum(h.input_tokens + h.cache_read_tokens + h.cache_write_tokens for h in hops)
        tokens_out = sum(h.output_tokens for h in hops)
        rupees = "unknown" if cost is None else f"{micro_usd_to_paise(cost, self.paise_per_usd)}p"
        log.info(
            "llm extraction sha256=%s model=%s cache_hit=%s tokens_in=%d tokens_out=%d "
            "cost_micro_usd=%s cost_inr=%s latency_ms=%d",
            digest[:12],
            model,
            cache_hit,
            0 if cache_hit else tokens_in,
            0 if cache_hit else tokens_out,
            cost,
            rupees,
            latency_ms,
        )
