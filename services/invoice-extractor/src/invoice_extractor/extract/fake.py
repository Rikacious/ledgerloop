"""A provider for tests and CI: no network, no key, no cost.

`FakeProvider` answers by file hash from a table. `extraction_from_truth` turns a record of the
generator's `invoices_truth.jsonl` into the extraction a perfect reader would return, with the
printed text as evidence; `with_read` then plants a specific misreading in it.
"""

import json
from collections.abc import Callable
from pathlib import Path

from invoice_extractor.extract.pipeline import sha256_hex
from invoice_extractor.extract.provider import Hop, ProviderError, ProviderResult
from invoice_extractor.extract.schema import Confidence, InvoiceExtraction, LineRead, Read

Answer = InvoiceExtraction | ProviderError


class FakeProvider:
    def __init__(
        self,
        answers: dict[str, Answer] | Callable[[bytes, str], Answer],
        *,
        model: str = "fake-model",
        input_tokens: int = 1_000,
        output_tokens: int = 500,
        latency_ms: int = 5,
    ) -> None:
        self.answers = answers
        self.model = model
        self.input_tokens = input_tokens
        self.output_tokens = output_tokens
        self.latency_ms = latency_ms
        self.calls = 0

    async def extract(self, data: bytes, media_type: str) -> ProviderResult:
        self.calls += 1
        if callable(self.answers):
            answer = self.answers(data, media_type)
        else:
            answer = self.answers[sha256_hex(data)]
        if isinstance(answer, ProviderError):
            raise answer
        return ProviderResult(
            extraction=answer,
            model=self.model,
            served_model=self.model,
            hops=(Hop(self.model, self.input_tokens, self.output_tokens),),
            latency_ms=self.latency_ms,
            stop_reason="end_turn",
        )


def _read(value: str | None, evidence: str | None = None, c: Confidence = "high") -> Read:
    return Read(value=value, confidence=c, evidence=evidence if evidence is not None else value)


def extraction_from_truth(r: dict, confidence: Confidence = "high") -> InvoiceExtraction:
    """What a perfect reader returns for this truth record. Tax heads follow what the layout
    prints: IGST alone, or CGST and SGST, exactly like the generator's renderer."""
    totals = r["totals"]
    igst_only = totals["igst"]["paise"] and not totals["cgst"]["paise"]
    heads = ("igst",) if igst_only else ("cgst", "sgst")

    def amount(a: dict) -> Read:
        return _read(a["text"], c=confidence)

    def head_total(h: str) -> Read:
        return amount(totals[h]) if h in heads else _read(None, c=confidence)

    return InvoiceExtraction(
        supplier_name=_read(r["supplier"]["name"], c=confidence),
        supplier_gstin=_read(r["supplier"]["gstin"], c=confidence),
        buyer_name=_read(r["buyer"]["name"], c=confidence),
        buyer_gstin=_read(r["buyer"]["gstin"], c=confidence),
        invoice_no=_read(r["invoice_no"], c=confidence),
        invoice_date=_read(r["invoice_date"], r["invoice_date_text"], confidence),
        place_of_supply=_read(r["place_of_supply"], f"({r['place_of_supply']})", confidence),
        lines=[
            LineRead(
                description=li["description"],
                hsn=li["hsn"],
                qty=str(li["qty"]),
                unit_price=li["unit_price"]["text"],
                taxable=li["taxable"]["text"],
                rate=f"{li['rate_pct']}%",
                cgst=li["cgst"]["text"] if "cgst" in heads else None,
                sgst=li["sgst"]["text"] if "sgst" in heads else None,
                igst=li["igst"]["text"] if "igst" in heads else None,
                confidence=confidence,
            )
            for li in r["lines"]
        ],
        taxable_total=amount(totals["taxable"]),
        cgst_total=head_total("cgst"),
        sgst_total=head_total("sgst"),
        igst_total=head_total("igst"),
        round_off=amount(totals["round_off"]),
        grand_total=amount(totals["grand_total"]),
    )


def with_read(
    x: InvoiceExtraction,
    field: str,
    value: str | None,
    confidence: Confidence = "high",
    evidence: str | None = None,
) -> InvoiceExtraction:
    """A copy with one header field replaced: a planted misreading."""
    return x.model_copy(update={field: _read(value, evidence, confidence)})


def provider_from_dir(directory: Path) -> FakeProvider:
    """Development mode (EXTRACTOR_FAKE_DIR): a perfect reader for every file listed in a
    `datagen-invoices` answer key. Any other file is a refusal, so it goes to review."""
    answers: dict[str, Answer] = {}
    for line in (directory / "invoices_truth.jsonl").read_text("utf-8").splitlines():
        r = json.loads(line)
        answers[sha256_hex((directory / r["file"]).read_bytes())] = extraction_from_truth(r)

    def answer(data: bytes, media_type: str) -> Answer:
        return answers.get(sha256_hex(data)) or ProviderError(
            "refused", "not in the fake answer key"
        )

    return FakeProvider(answer, model="fake")
