"""`uv run invoice-eval`: measure the invoice extractor against the generator's answer key.

Three steps, so a paid call is never repeated (DOCUMENTATION §12.5):

    invoice-eval dry-run --set data/invoice-eval --model claude-opus-5-5 [--model ...]
        input tokens per file via count_tokens (free), and the cost bounds they imply;
    invoice-eval run --set data/invoice-eval --model claude-opus-5-5 \\
            --raw raw-opus.jsonl --max-usd 2 [--limit 2] [--resume]
        every file through the extractor's own pipeline (cache off), one JSON line per
        file appended to --raw as soon as it is back; stops before a call that could take the
        spend past --max-usd;
    invoice-eval score --set data/invoice-eval --raw raw-opus.jsonl [--raw ...] [--json out]
        scores saved results; never calls the API.
    invoice-eval reassess --set data/invoice-eval --raw raw-opus.jsonl --out raw-opus-v2.jsonl
        re-runs everything after the model call (normalise, rules, evidence, review) on the
        saved extractions, with today's code; never calls the API.

A record keeps the model's own output (`extraction`) and what the pipeline made of it
(`fields`, after normalisation, with `changes`). Scoring reads `fields`, so it measures what
the system stores; older records without it are scored on `extraction`.

`run --fake` uses the extractor's FakeProvider (a perfect reader of the answer key): no key,
no cost. It is how the scorer itself is tested.
"""

import argparse
import asyncio
import json
import math
import re
import sys
from collections import Counter
from collections.abc import Awaitable, Callable
from dataclasses import asdict, dataclass, field
from datetime import date
from decimal import Decimal, InvalidOperation
from pathlib import Path

from invoice_extractor.config import DEFAULT_MODELS
from invoice_extractor.extract.anthropic_provider import AnthropicProvider, request_params
from invoice_extractor.extract.cache import NoCache
from invoice_extractor.extract.convert import Unreadable, to_gst_invoice
from invoice_extractor.extract.cost import (
    PRICES,
    hop_cost_micro_usd,
    micro_usd_to_paise,
    parse_usd_inr,
)
from invoice_extractor.extract.fake import provider_from_dir
from invoice_extractor.extract.pipeline import Extractor, assess
from invoice_extractor.extract.provider import Hop, Provider, ProviderError
from invoice_extractor.extract.ratelimit import RateLimiter
from invoice_extractor.extract.review import NEEDS_REVIEW, status_for
from invoice_extractor.extract.schema import KEY_FIELDS, InvoiceExtraction
from invoice_extractor.gst.gstin import normalize
from invoice_extractor.gst.money import parse_amount, parse_rate_bp
from invoice_extractor.gst.rules import duplicate_key, normalize_invoice_no

TRUTH_FILE = "invoices_truth.jsonl"
DEFAULT_MAX_TOKENS = 16_000
DEFAULT_USD_INR = "88.00"  # an assumption (DOCUMENTATION §9), as in the service

# ---------------------------------------------------------------------------------------
# The answer key and the raw results
# ---------------------------------------------------------------------------------------


def load_truth(set_dir: Path) -> list[dict]:
    return [
        json.loads(line)
        for line in (set_dir / TRUTH_FILE).read_text("utf-8").splitlines()
        if line.strip()
    ]


def load_raw(path: Path) -> dict[str, dict]:
    """file name -> its last record. A retried file (after `unavailable`) keeps the latest."""
    records: dict[str, dict] = {}
    if path.exists():
        for line in path.read_text("utf-8").splitlines():
            if line.strip():
                r = json.loads(line)
                records[r["file"]] = r
    return records


def _record(file: str, media_type: str, model: str, outcome=None, error=None) -> dict:
    if error is not None:
        return {
            "file": file,
            "media_type": media_type,
            "model": model,
            "ok": False,
            "error": {"kind": error.kind, "detail": error.detail},
            "hops": [asdict(h) for h in error.hops],
            "latency_ms": error.latency_ms,
        }
    return {
        "file": file,
        "media_type": media_type,
        "model": model,
        "ok": True,
        "sha256": outcome.sha256,
        "status": outcome.status,
        "reasons": [asdict(r) for r in outcome.reasons],
        "extraction": outcome.extraction.model_dump() if outcome.extraction else None,
        "fields": outcome.fields.model_dump() if outcome.fields else None,
        "changes": [asdict(c) for c in outcome.changes],
        "served_model": outcome.served_model,
        "hops": [asdict(h) for h in outcome.hops],
        "latency_ms": outcome.latency_ms,
        "stop_reason": outcome.stop_reason,
        "cost_micro_usd": outcome.cost_micro_usd,
        "text_layer": outcome.text_layer,
    }


# ---------------------------------------------------------------------------------------
# Budget: never start a call that could take the spend past the cap
# ---------------------------------------------------------------------------------------


def worst_call_micro_usd(model: str, input_tokens: int, max_tokens: int, fallbacks: bool) -> int:
    """The most one call can cost: all of `max_tokens` used, and, with server-side fallbacks
    on, a second hop at the most expensive model in the price table."""
    own = hop_cost_micro_usd(Hop(model, input_tokens, max_tokens))
    if own is None:
        raise ValueError(f"no price for {model}: add it to cost.PRICES before a paid run")
    if not fallbacks:
        return own
    other = max(hop_cost_micro_usd(Hop(m, input_tokens, max_tokens)) or 0 for m in PRICES)
    return own + other


class Budget:
    """Spend so far plus the worst case of every call in flight stays within the cap."""

    def __init__(self, cap_micro_usd: int) -> None:
        self.cap = cap_micro_usd
        self.spent = 0
        self.reserved = 0
        self._lock = asyncio.Lock()

    async def reserve(self, worst: int) -> bool:
        async with self._lock:
            if self.spent + self.reserved + worst > self.cap:
                return False
            self.reserved += worst
            return True

    async def settle(self, worst: int, actual: int | None) -> None:
        async with self._lock:
            self.reserved -= worst
            # An unpriced hop is charged at its worst case, never at zero.
            self.spent += worst if actual is None else actual


# ---------------------------------------------------------------------------------------
# Running the extractor
# ---------------------------------------------------------------------------------------

TokenCounter = Callable[[bytes, str], Awaitable[int]]


def anthropic_counter(client, model: str, effort: str) -> TokenCounter:
    """Input tokens of the exact request the provider sends, minus the parameters
    count_tokens doesn't take (max_tokens, fallbacks)."""

    async def count(data: bytes, media_type: str) -> int:
        params = request_params(model, data, media_type, effort, DEFAULT_MAX_TOKENS, False)
        params.pop("max_tokens")
        result = await client.beta.messages.count_tokens(**params)
        return result.input_tokens

    return count


@dataclass
class RunResult:
    done: int = 0
    skipped_resume: int = 0
    stopped_at_budget: int = 0  # files not started because the cap would be exceeded
    errors: int = 0
    spent_micro_usd: int = 0


async def run_set(
    set_dir: Path,
    provider: Provider,
    raw: Path,
    *,
    limit: int | None = None,
    resume: bool = False,
    concurrency: int = 4,
    requests_per_minute: int = 50,
    budget: Budget | None = None,
    counter: TokenCounter | None = None,
    max_tokens: int = DEFAULT_MAX_TOKENS,
    fallbacks: bool = True,
    paise_per_usd: int = 8_800,
) -> RunResult:
    truth = load_truth(set_dir)[:limit] if limit else load_truth(set_dir)
    done_before = {f for f, r in load_raw(raw).items() if r["ok"]} if resume else set()
    if not resume and raw.exists():
        raise FileExistsError(f"{raw} exists: pass --resume, or choose another --raw")
    raw.parent.mkdir(parents=True, exist_ok=True)
    extractor = Extractor(
        provider,
        NoCache(),
        RateLimiter(concurrency, requests_per_minute),
        paise_per_usd=paise_per_usd,
    )
    result = RunResult()
    write_lock = asyncio.Lock()
    # At most `concurrency` files hold a budget reservation at once, so a reservation is made
    # only when its call can start, and earlier calls have settled what they really cost.
    slots = asyncio.Semaphore(concurrency)

    async def one(r: dict) -> None:
        async with slots:
            await _one(r)

    async def _one(r: dict) -> None:
        if r["file"] in done_before:
            result.skipped_resume += 1
            return
        data = (set_dir / r["file"]).read_bytes()
        worst = 0
        if budget is not None:
            assert counter is not None, "a budget needs a token counter"
            tokens = await counter(data, r["media_type"])
            worst = worst_call_micro_usd(provider.model, tokens, max_tokens, fallbacks)
            if not await budget.reserve(worst):
                result.stopped_at_budget += 1
                return
        actual: int | None = 0
        try:
            outcome = await extractor.run(data, r["media_type"])
            record = _record(r["file"], r["media_type"], provider.model, outcome=outcome)
            actual = outcome.cost_micro_usd
        except ProviderError as e:
            if e.kind == "config":
                raise  # a key, model or request problem: stop the whole run
            record = _record(r["file"], r["media_type"], provider.model, error=e)
            actual = sum(hop_cost_micro_usd(h) or 0 for h in e.hops)
            result.errors += 1
        finally:
            if budget is not None:
                await budget.settle(worst, actual)
        async with write_lock:
            with raw.open("a", encoding="utf-8", newline="\n") as f:
                f.write(json.dumps(record) + "\n")
        result.done += 1

    await asyncio.gather(*(one(r) for r in truth))
    if budget is not None:
        result.spent_micro_usd = budget.spent
    return result


def reassess(set_dir: Path, records: dict[str, dict]) -> list[dict]:
    """Each saved record with the pipeline's post-model steps re-run on its `extraction`
    (exactly `Extractor.run`'s `assess` call). Timing, tokens and cost are kept as measured."""
    out = []
    for r in records.values():
        if r["ok"] and r.get("extraction") is not None:
            x = InvoiceExtraction.model_validate(r["extraction"])
            a = assess(x, (set_dir / r["file"]).read_bytes(), r["media_type"])
            r = {
                **r,
                "status": status_for(a.reasons),
                "reasons": [asdict(x) for x in a.reasons],
                "fields": a.fields.model_dump(),
                "changes": [asdict(c) for c in a.changes],
                "text_layer": a.text_layer,
            }
        out.append(r)
    return out


# ---------------------------------------------------------------------------------------
# Scoring
# ---------------------------------------------------------------------------------------

_STATE = re.compile(r"\b(\d{2})\b")
LINE_FIELDS = ("description", "hsn", "qty", "unit_price", "taxable", "rate", "cgst", "sgst", "igst")
LINE_KEY_FIELDS = frozenset({"taxable", "rate", "cgst", "sgst", "igst"})


def _text(s: str | None) -> str:
    return " ".join((s or "").split()).casefold()


def _amount(got: str | None, want: int, none_is_zero: bool = False) -> bool:
    if got is None or not got.strip():
        return none_is_zero and want == 0
    try:
        return parse_amount(got) == want
    except ValueError:
        return False


def _same(kind: str, got: str | None, want) -> bool:
    """Is the extracted text the true value? `want` is the answer key's value."""
    if kind == "text":
        return got is not None and _text(got) == _text(want)
    if kind == "gstin":
        return got is not None and normalize(got) == want
    if kind == "invoice_no":
        return got is not None and normalize_invoice_no(got) == normalize_invoice_no(want)
    if kind == "date":
        try:
            return got is not None and date.fromisoformat(got.strip()) == date.fromisoformat(want)
        except ValueError:
            return False
    if kind == "state":
        m = _STATE.search(got or "")
        return m is not None and m.group(1) == want
    if kind == "amount":
        return _amount(got, want)
    if kind == "head":  # a tax head or round off: not printed means zero
        return _amount(got, want, none_is_zero=True)
    if kind == "hsn":
        return (got or "").strip() == want
    if kind == "qty":
        try:
            return got is not None and Decimal(got.replace(",", "").strip()) == Decimal(want)
        except InvalidOperation:
            return False
    if kind == "rate":
        try:
            return got is not None and parse_rate_bp(got) == want
        except ValueError:
            return False
    raise ValueError(kind)


HEADER = (
    ("supplier_name", "text", lambda r: r["supplier"]["name"]),
    ("supplier_gstin", "gstin", lambda r: r["supplier"]["gstin"]),
    ("buyer_name", "text", lambda r: r["buyer"]["name"]),
    ("buyer_gstin", "gstin", lambda r: r["buyer"]["gstin"]),
    ("invoice_no", "invoice_no", lambda r: r["invoice_no"]),
    ("invoice_date", "date", lambda r: r["invoice_date"]),
    ("place_of_supply", "state", lambda r: r["place_of_supply"]),
    ("taxable_total", "amount", lambda r: r["totals"]["taxable"]["paise"]),
    ("cgst_total", "head", lambda r: r["totals"]["cgst"]["paise"]),
    ("sgst_total", "head", lambda r: r["totals"]["sgst"]["paise"]),
    ("igst_total", "head", lambda r: r["totals"]["igst"]["paise"]),
    ("round_off", "head", lambda r: r["totals"]["round_off"]["paise"]),
    ("grand_total", "amount", lambda r: r["totals"]["grand_total"]["paise"]),
)
LINE = (
    ("description", "text", lambda li: li["description"]),
    ("hsn", "hsn", lambda li: li["hsn"]),
    ("qty", "qty", lambda li: str(li["qty"])),
    ("unit_price", "amount", lambda li: li["unit_price"]["paise"]),
    ("taxable", "amount", lambda li: li["taxable"]["paise"]),
    ("rate", "rate", lambda li: li["rate_pct"] * 100),
    ("cgst", "head", lambda li: li["cgst"]["paise"]),
    ("sgst", "head", lambda li: li["sgst"]["paise"]),
    ("igst", "head", lambda li: li["igst"]["paise"]),
)


@dataclass(frozen=True)
class FieldResult:
    field: str  # a header field, or "lines.<name>"
    correct: bool
    confidence: str | None  # None for a line the model didn't return
    key: bool


def score_fields(truth: dict, x: InvoiceExtraction) -> list[FieldResult]:
    out = [
        FieldResult(
            name,
            _same(kind, getattr(x, name).value, want(truth)),
            getattr(x, name).confidence,
            name in KEY_FIELDS,
        )
        for name, kind, want in HEADER
    ]
    # Lines are paired by position. A line missing from the extraction is wrong in every
    # field; so is an extra one (it would be booked as an extra purchase).
    for i in range(max(len(truth["lines"]), len(x.lines))):
        t = truth["lines"][i] if i < len(truth["lines"]) else None
        got = x.lines[i] if i < len(x.lines) else None
        for name, kind, want in LINE:
            ok = t is not None and got is not None and _same(kind, getattr(got, name), want(t))
            conf = got.confidence if got is not None else None
            out.append(FieldResult(f"lines.{name}", ok, conf, name in LINE_KEY_FIELDS))
    return out


@dataclass
class Tally:
    total: int = 0
    correct: int = 0

    def add(self, ok: bool) -> None:
        self.total += 1
        self.correct += ok

    @property
    def rate(self) -> float | None:
        return self.correct / self.total if self.total else None


@dataclass
class InvoiceScore:
    file: str
    scan: bool
    ok: bool  # the call returned (refusals included); False: unavailable after retries
    problems: list[str]
    reviewed: bool
    reasons: list[str]
    wrong: list[str]  # fields read wrong
    wrong_key: list[str]
    cost_micro_usd: int | None
    latency_ms: int
    tokens_in: int
    tokens_out: int
    fallback: bool
    stop: str


def scored_extraction(r: dict) -> InvoiceExtraction | None:
    """What is scored: the stored fields (after normalisation), or for a record saved
    before normalisation existed, the model's output."""
    scored = r.get("fields") or r.get("extraction")
    return InvoiceExtraction.model_validate(scored) if scored is not None else None


def score_invoices(truth: list[dict], records: dict[str, dict]) -> list[InvoiceScore]:
    """Per invoice, in answer-key order. The duplicate-bill check, which the service makes in
    the database, is applied here in the same order the files were uploaded."""
    seen: set[tuple[str, str, str]] = set()
    scores = []
    for t in truth:
        r = records.get(t["file"])
        if r is None:
            continue
        hops = [Hop(**h) for h in r.get("hops", [])]
        base = dict(
            file=t["file"],
            scan=t["media_type"] != "application/pdf",
            problems=list(t["problems"]),
            cost_micro_usd=r.get("cost_micro_usd"),
            latency_ms=r.get("latency_ms", 0),
            tokens_in=sum(
                h.input_tokens + h.cache_read_tokens + h.cache_write_tokens for h in hops
            ),
            tokens_out=sum(h.output_tokens for h in hops),
            fallback=len(hops) > 1 or (r.get("served_model") or r["model"]) != r["model"],
        )
        if not r["ok"]:
            scores.append(
                InvoiceScore(
                    **base,
                    ok=False,
                    reviewed=False,
                    reasons=[],
                    wrong=[],
                    wrong_key=[],
                    stop=r["error"]["kind"],
                )
            )
            continue
        reasons = [x["code"] for x in r["reasons"]]
        reviewed = r["status"] == NEEDS_REVIEW
        wrong: list[str] = []
        wrong_key: list[str] = []
        x = scored_extraction(r)
        if x is not None:
            for f in score_fields(t, x):
                if not f.correct:
                    wrong.append(f.field)
                    if f.key:
                        wrong_key.append(f.field)
            try:
                key = duplicate_key(to_gst_invoice(x))
            except Unreadable:
                key = None
            if key is not None:
                if key in seen:
                    reasons.append("duplicate_invoice")
                    reviewed = True
                seen.add(key)
        else:
            wrong = ["(no extraction)"]
            wrong_key = ["(no extraction)"]
        scores.append(
            InvoiceScore(
                **base,
                ok=True,
                reviewed=reviewed,
                reasons=reasons,
                wrong=wrong,
                wrong_key=wrong_key,
                stop=r.get("stop_reason", ""),
            )
        )
    return scores


def percentile(values: list[int], p: float) -> int | None:
    """Nearest rank: the smallest value with at least p of the values at or below it."""
    if not values:
        return None
    ordered = sorted(values)
    return ordered[max(1, math.ceil(p * len(ordered))) - 1]


@dataclass
class ModelReport:
    model: str
    invoices: int
    errors: int
    fields: dict[str, dict[str, Tally]]  # field -> {"all", "pdf", "scan"}
    overall: dict[str, Tally]  # "all", "pdf", "scan", "key"
    calibration: dict[str, Tally]  # confidence -> accuracy of the fields rated so
    reviewed: int
    should_review: int
    review_tp: int  # reviewed and should have been
    slip_through: int  # not reviewed, with a wrong field
    slip_through_key: int  # not reviewed, with a wrong key field
    reasons: dict[str, int]
    cost_micro_usd: int | None  # total; None if any call had no price
    priced: int
    latency_p50_ms: int | None
    latency_p95_ms: int | None
    tokens_in_avg: float | None
    tokens_out_avg: float | None
    refused: int
    truncated: int
    invalid_output: int
    fallbacks: int
    per_invoice: list[InvoiceScore] = field(default_factory=list)

    @property
    def review_rate(self) -> float | None:
        n = self.invoices - self.errors
        return self.reviewed / n if n else None

    @property
    def review_precision(self) -> float | None:
        return self.review_tp / self.reviewed if self.reviewed else None

    @property
    def review_recall(self) -> float | None:
        return self.review_tp / self.should_review if self.should_review else None


def build_report(model: str, truth: list[dict], records: dict[str, dict]) -> ModelReport:
    scores = score_invoices(truth, records)
    by_file = {t["file"]: t for t in truth}
    fields: dict[str, dict[str, Tally]] = {}
    overall = {k: Tally() for k in ("all", "pdf", "scan", "key")}
    calibration = {c: Tally() for c in ("high", "medium", "low")}
    for s in scores:
        r = records[s.file]
        x = scored_extraction(r) if s.ok else None
        if x is None:
            continue
        for f in score_fields(by_file[s.file], x):
            media = "scan" if s.scan else "pdf"
            per = fields.setdefault(f.field, {"all": Tally(), "pdf": Tally(), "scan": Tally()})
            for bucket in ("all", media):
                per[bucket].add(f.correct)
                overall[bucket].add(f.correct)
            if f.key:
                overall["key"].add(f.correct)
            if f.confidence is not None:
                calibration[f.confidence].add(f.correct)

    answered = [s for s in scores if s.ok]
    should = [s for s in answered if s.problems or s.wrong]
    costs = [s.cost_micro_usd for s in scores]
    latencies = [s.latency_ms for s in answered if s.latency_ms > 0]
    reasons: Counter[str] = Counter(code for s in answered for code in s.reasons)
    return ModelReport(
        model=model,
        invoices=len(scores),
        errors=len(scores) - len(answered),
        fields=fields,
        overall=overall,
        calibration=calibration,
        reviewed=sum(s.reviewed for s in answered),
        should_review=len(should),
        review_tp=sum(s.reviewed for s in should),
        slip_through=sum(1 for s in answered if not s.reviewed and s.wrong),
        slip_through_key=sum(1 for s in answered if not s.reviewed and s.wrong_key),
        reasons=dict(sorted(reasons.items())),
        cost_micro_usd=None if any(c is None for c in costs) else sum(costs),
        priced=sum(c is not None for c in costs),
        latency_p50_ms=percentile(latencies, 0.50),
        latency_p95_ms=percentile(latencies, 0.95),
        tokens_in_avg=sum(s.tokens_in for s in scores) / len(scores) if scores else None,
        tokens_out_avg=sum(s.tokens_out for s in scores) / len(scores) if scores else None,
        refused=sum(s.stop == "refused" or "llm_refused" in s.reasons for s in scores),
        truncated=sum("llm_truncated" in s.reasons for s in scores),
        invalid_output=sum("llm_invalid_output" in s.reasons for s in scores),
        fallbacks=sum(s.fallback for s in scores),
        per_invoice=scores,
    )


# ---------------------------------------------------------------------------------------
# Reporting
# ---------------------------------------------------------------------------------------


def _pct(t: Tally | float | None) -> str:
    value = t.rate if isinstance(t, Tally) else t
    return "n/a" if value is None else f"{value:.1%}"


def _cell(t: Tally) -> str:
    return f"{_pct(t)} ({t.correct}/{t.total})" if t.total else "n/a"


def _money(micro_usd: int | None, n: int, paise_per_usd: int) -> tuple[str, str]:
    if micro_usd is None or n == 0:
        return "n/a", "n/a"
    avg = micro_usd // n
    rupees = micro_usd_to_paise(micro_usd, paise_per_usd) / 100 / n
    return f"${avg / 1_000_000:.4f}", f"₹{rupees:.2f}"


def to_markdown(reports: list[ModelReport], paise_per_usd: int) -> str:
    out: list[str] = []
    for r in reports:
        out += [
            f"### {r.model}",
            "",
            f"{r.invoices} invoices ({r.errors} unavailable after retries).",
            "",
            "| Field | All | PDF | Scan |",
            "|---|---:|---:|---:|",
        ]
        for name, per in r.fields.items():
            out.append(
                f"| {name} | {_cell(per['all'])} | {_cell(per['pdf'])} | {_cell(per['scan'])} |"
            )
        o = r.overall
        out += [
            f"| **all fields** | {_cell(o['all'])} | {_cell(o['pdf'])} | {_cell(o['scan'])} |",
            f"| **key fields** | {_cell(o['key'])} | | |",
            "",
            "| Confidence | Fields | Accuracy |",
            "|---|---:|---:|",
        ]
        for c, t in r.calibration.items():
            out.append(f"| {c} | {t.total} | {_pct(t)} |")
        usd, inr = _money(r.cost_micro_usd, r.invoices, paise_per_usd)
        out += [
            "",
            f"- Review rate: {_pct(r.review_rate)} ({r.reviewed} of {r.invoices - r.errors}); "
            f"flags: precision {_pct(r.review_precision)}, recall {_pct(r.review_recall)} "
            f"({r.review_tp} of {r.should_review} that needed review).",
            f"- **Slip-through** (ready to approve, with a wrong field): {r.slip_through}; "
            f"with a wrong key field: {r.slip_through_key}.",
            f"- Reasons: {', '.join(f'{k} {v}' for k, v in r.reasons.items()) or 'none'}.",
            f"- Cost per invoice: {usd} ({inr} at {paise_per_usd / 100:.2f} INR/USD); "
            f"latency p50 {r.latency_p50_ms} ms, p95 {r.latency_p95_ms} ms; tokens per invoice "
            f"in {r.tokens_in_avg or 0:.0f}, out {r.tokens_out_avg or 0:.0f}.",
            f"- Refused {r.refused}, truncated {r.truncated}, invalid output "
            f"{r.invalid_output}, served by a fallback {r.fallbacks}.",
            "",
        ]
    if len(reports) > 1:
        out += [
            "### Comparison",
            "",
            "| Model | Fields | Key fields | Review rate | Recall | Slip-through (key) "
            "| ₹ / invoice | p50 / p95 |",
            "|---|---:|---:|---:|---:|---:|---:|---:|",
        ]
        for r in reports:
            _, inr = _money(r.cost_micro_usd, r.invoices, paise_per_usd)
            out.append(
                f"| {r.model} | {_pct(r.overall['all'])} | {_pct(r.overall['key'])} "
                f"| {_pct(r.review_rate)} | {_pct(r.review_recall)} "
                f"| {r.slip_through} ({r.slip_through_key}) | {inr} "
                f"| {r.latency_p50_ms} / {r.latency_p95_ms} ms |"
            )
    return "\n".join(out)


def to_dict(r: ModelReport, paise_per_usd: int) -> dict:
    def tally(t: Tally) -> dict:
        return {"correct": t.correct, "total": t.total, "accuracy": t.rate}

    return {
        "model": r.model,
        "invoices": r.invoices,
        "errors": r.errors,
        "fields": {f: {k: tally(t) for k, t in per.items()} for f, per in r.fields.items()},
        "overall": {k: tally(t) for k, t in r.overall.items()},
        "calibration": {k: tally(t) for k, t in r.calibration.items()},
        "review": {
            "reviewed": r.reviewed,
            "rate": r.review_rate,
            "should_review": r.should_review,
            "precision": r.review_precision,
            "recall": r.review_recall,
            "slip_through": r.slip_through,
            "slip_through_key": r.slip_through_key,
            "reasons": r.reasons,
        },
        "cost": {
            "total_micro_usd": r.cost_micro_usd,
            "total_paise": None
            if r.cost_micro_usd is None
            else micro_usd_to_paise(r.cost_micro_usd, paise_per_usd),
            "paise_per_usd": paise_per_usd,
        },
        "latency_ms": {"p50": r.latency_p50_ms, "p95": r.latency_p95_ms},
        "tokens_per_invoice": {"input": r.tokens_in_avg, "output": r.tokens_out_avg},
        "stops": {
            "refused": r.refused,
            "truncated": r.truncated,
            "invalid_output": r.invalid_output,
            "fallbacks": r.fallbacks,
        },
        "per_invoice": [asdict(s) for s in r.per_invoice],
    }


# ---------------------------------------------------------------------------------------
# Command line
# ---------------------------------------------------------------------------------------


def _usd_to_micro(text: str) -> int:
    whole, _, frac = text.strip().partition(".")
    if not whole.isdigit() or (frac and (not frac.isdigit() or len(frac) > 6)):
        raise argparse.ArgumentTypeError(f"a USD amount like 2 or 2.50, got {text!r}")
    return int(whole) * 1_000_000 + int(frac.ljust(6, "0") or "0")


async def _dry_run(set_dir: Path, models: list[str], effort: str, limit: int | None) -> str:
    import anthropic

    truth = load_truth(set_dir)[:limit] if limit else load_truth(set_dir)
    client = anthropic.AsyncAnthropic()
    lines = [
        "| Model | Files | Input tokens (avg / max) | Input cost | Worst case (16,000 out, "
        "fallback hop) |",
        "|---|---:|---:|---:|---:|",
    ]
    for model in models:
        count = anthropic_counter(client, model, effort)
        tokens = [await count((set_dir / t["file"]).read_bytes(), t["media_type"]) for t in truth]
        input_cost = sum(hop_cost_micro_usd(Hop(model, n, 0)) or 0 for n in tokens)
        worst = sum(worst_call_micro_usd(model, n, DEFAULT_MAX_TOKENS, True) for n in tokens)
        lines.append(
            f"| {model} | {len(tokens)} | {sum(tokens) // len(tokens):,} / {max(tokens):,} "
            f"| ${input_cost / 1e6:.4f} | ${worst / 1e6:.2f} |"
        )
    return "\n".join(lines)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="invoice-eval", description=__doc__.split("\n")[0])
    sub = parser.add_subparsers(dest="command", required=True)

    dry = sub.add_parser("dry-run", help="count input tokens (free) and bound the cost")
    dry.add_argument("--set", type=Path, required=True)
    dry.add_argument("--model", action="append", required=True)
    dry.add_argument("--effort", default="medium")
    dry.add_argument("--limit", type=int)

    run = sub.add_parser("run", help="extract every file; append results to --raw")
    run.add_argument("--set", type=Path, required=True)
    run.add_argument(
        "--provider",
        choices=("anthropic", "ollama", "gemini"),
        default="anthropic",
        help="ollama: a local model, no cost; gemini: the free tier, synthetic data only",
    )
    run.add_argument("--model", help="default: the provider's default (config.DEFAULT_MODELS)")
    run.add_argument("--fake", action="store_true", help="FakeProvider from the answer key")
    run.add_argument("--raw", type=Path, required=True)
    run.add_argument(
        "--max-usd", type=_usd_to_micro, help="required for a paid run (anthropic, gemini paid)"
    )
    run.add_argument("--limit", type=int)
    run.add_argument("--resume", action="store_true")
    run.add_argument("--effort", default="medium")
    run.add_argument(
        "--concurrency", type=int, help="default 4; 1 for ollama (one model on one GPU)"
    )
    run.add_argument("--rpm", type=int, default=50, help="requests per minute (free tiers: lower)")
    run.add_argument("--no-fallbacks", action="store_true")
    run.add_argument("--ollama-url", default="http://localhost:11434")
    run.add_argument("--gemini-tier", choices=("free", "paid"), default="free")

    score = sub.add_parser("score", help="score saved results (no API calls)")
    score.add_argument("--set", type=Path, required=True)
    score.add_argument("--raw", type=Path, action="append", required=True)
    score.add_argument("--json", type=Path)
    score.add_argument("--usd-inr", default=DEFAULT_USD_INR)

    again = sub.add_parser(
        "reassess", help="re-run the post-model pipeline on saved extractions (no API calls)"
    )
    again.add_argument("--set", type=Path, required=True)
    again.add_argument("--raw", type=Path, required=True)
    again.add_argument("--out", type=Path, required=True)

    args = parser.parse_args(argv)
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8")  # "₹" on a Windows console

    if args.command == "dry-run":
        print(asyncio.run(_dry_run(args.set, args.model, args.effort, args.limit)))
        return 0

    if args.command == "run":
        model = args.model or DEFAULT_MODELS[args.provider]
        concurrency = args.concurrency or (1 if args.provider == "ollama" else 4)
        budget = counter = None
        if args.fake:
            provider: Provider = provider_from_dir(args.set)
        elif args.provider == "ollama":
            # Local: no per-token charge, so no budget to guard (decision 38).
            from invoice_extractor.extract.ollama_provider import OllamaProvider

            provider = OllamaProvider(model, base_url=args.ollama_url)
        elif args.provider == "gemini":
            from invoice_extractor.extract.gemini_provider import GeminiProvider

            if args.gemini_tier == "paid":
                parser.error("gemini paid tier: no prices in cost.PRICES, so no budget guard")
            provider = GeminiProvider(model, free_tier=True)
        else:
            if args.max_usd is None:
                parser.error("a paid run needs --max-usd")
            provider = AnthropicProvider(model, effort=args.effort, fallbacks=not args.no_fallbacks)
            budget = Budget(args.max_usd)
            counter = anthropic_counter(provider.client, model, args.effort)
        result = asyncio.run(
            run_set(
                args.set,
                provider,
                args.raw,
                limit=args.limit,
                resume=args.resume,
                concurrency=concurrency,
                requests_per_minute=args.rpm,
                budget=budget,
                counter=counter,
                fallbacks=not args.no_fallbacks,
            )
        )
        print(
            f"{provider.model}: {result.done} done, {result.skipped_resume} already in "
            f"{args.raw}, {result.errors} unavailable, {result.stopped_at_budget} not started "
            f"(budget); spent ${result.spent_micro_usd / 1e6:.4f}"
        )
        return 0

    if args.command == "reassess":
        if args.out.resolve() == args.raw.resolve():
            parser.error("--out must differ from --raw: the measured run is kept as it is")
        records = load_raw(args.raw)
        if not records:
            parser.error(f"{args.raw} has no results")
        rows = reassess(args.set, records)
        args.out.write_text("".join(f"{json.dumps(r)}\n" for r in rows), encoding="utf-8")
        changed = sum(bool(r.get("changes")) for r in rows)
        print(f"{len(rows)} records re-assessed into {args.out}; normalisation changed {changed}")
        return 0

    paise_per_usd = parse_usd_inr(args.usd_inr)
    truth = load_truth(args.set)
    reports = []
    for raw in args.raw:
        records = load_raw(raw)
        if not records:
            parser.error(f"{raw} has no results")
        model = next(iter(records.values()))["model"]
        reports.append(build_report(model, truth, records))
    print(to_markdown(reports, paise_per_usd))
    if args.json:
        payload = [to_dict(r, paise_per_usd) for r in reports]
        args.json.write_text(json.dumps(payload, indent=2) + "\n", encoding="utf-8")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
