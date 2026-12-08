"""The review decision: does a person need to look at this invoice?

An invoice is `extracted` (ready to approve) only when nothing is in doubt; otherwise it is
`needs_review`, with one reason per doubt so the reviewer knows where to look:

| code | when |
|---|---|
| rule_failed | a GST rule fails (field = the rule) |
| duplicate_invoice | same supplier, FY and invoice number as an earlier invoice (database) |
| low_confidence | a key field or a line item is rated medium or low |
| evidence_not_found | a PDF's text layer doesn't back a key field |
| unreadable_value | a value didn't parse (amount, date, rate) or is missing |
| llm_refused / llm_truncated / llm_invalid_output | no usable extraction |
"""

from dataclasses import dataclass

from invoice_extractor.extract.schema import KEY_FIELDS, InvoiceExtraction
from invoice_extractor.gst.rules import RuleResult

NEEDS_REVIEW = "needs_review"
EXTRACTED = "extracted"


@dataclass(frozen=True)
class Reason:
    code: str
    field: str = ""
    detail: str = ""


def confidence_reasons(x: InvoiceExtraction) -> list[Reason]:
    reasons = [
        Reason("low_confidence", name, getattr(x, name).confidence)
        for name in KEY_FIELDS
        if getattr(x, name).confidence != "high"
    ]
    reasons += [
        Reason("low_confidence", f"lines[{n}]", li.confidence)
        for n, li in enumerate(x.lines, start=1)
        if li.confidence != "high"
    ]
    return reasons


def rule_reasons(results: list[RuleResult]) -> list[Reason]:
    return [Reason("rule_failed", r.rule, r.detail) for r in results if not r.passed]


def status_for(reasons: list[Reason]) -> str:
    return NEEDS_REVIEW if reasons else EXTRACTED
