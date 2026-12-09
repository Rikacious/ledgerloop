"""Deterministic clean-up of the model's output, between the model call and the GST rules.

Two systematic slips of the local model (DOCUMENTATION §13, decision 39) are fixed here, so
every provider gets the same treatment and the review rules see what the invoice says:

- **Dates as printed.** The model is asked for YYYY-MM-DD but often copies the printed form.
  `02/11/2026`, `02-11-2026`, `02.11.2026`, `02 Nov 2026` and `2 November, 2026` are read
  **day first**, the Indian convention for a GST invoice. Anything else (a 2-digit year, an
  unknown month, an impossible date) is left alone, so `convert.py` reports it unreadable.
- **Tax heads the invoice doesn't print.** With a PDF text layer, a head whose label
  (`CGST`, `SGST`/`UTGST`, `IGST`) appears nowhere in the text can't have been charged, so
  the model's value for it is cleared (None: not charged). A head that *is* printed is never
  touched, so a supplier charging the wrong heads still fails the `tax_heads` rule. With no
  text layer (a scan), or a text layer naming no tax head at all, nothing is cleared.

The model's own output is kept unchanged (it is also the cache); this returns a copy and one
`Change` per value it altered, for the audit trail. Fields a reviewer corrected are skipped.
"""

import re
from dataclasses import dataclass
from datetime import date

from invoice_extractor.extract.schema import InvoiceExtraction

HEADS: tuple[str, ...] = ("cgst", "sgst", "igst")
_HEAD_LABEL = {
    "cgst": re.compile(r"\bCGST\b"),
    "sgst": re.compile(r"\b(?:SGST|UTGST)\b"),
    "igst": re.compile(r"\bIGST\b"),
}

_ISO = re.compile(r"^\d{4}-\d{2}-\d{2}$")
# The same separator twice: 02/11/2026, 02-11-2026, 02.11.2026.
_NUMERIC = re.compile(r"^(\d{1,2})([/.-])(\d{1,2})\2(\d{4})$")
_NAMED = re.compile(r"^(\d{1,2})[\s-]+([A-Za-z]{3,9})\.?[\s,-]+(\d{4})$")
_MONTHS = {
    name: n
    for n, names in enumerate(
        (
            ("jan", "january"),
            ("feb", "february"),
            ("mar", "march"),
            ("apr", "april"),
            ("may",),
            ("jun", "june"),
            ("jul", "july"),
            ("aug", "august"),
            ("sep", "sept", "september"),
            ("oct", "october"),
            ("nov", "november"),
            ("dec", "december"),
        ),
        start=1,
    )
    for name in names
}


@dataclass(frozen=True)
class Change:
    field: str
    before: str | None
    after: str | None
    why: str


def day_first_date(text: str) -> date | None:
    """A printed invoice date read day first, or None if it isn't one of the known forms.
    ISO dates are returned as they are."""
    s = text.strip()
    try:
        if _ISO.match(s):
            return date.fromisoformat(s)
        if m := _NUMERIC.match(s):
            return date(int(m.group(4)), int(m.group(3)), int(m.group(1)))
        if (m := _NAMED.match(s)) and (month := _MONTHS.get(m.group(2).lower())):
            return date(int(m.group(3)), month, int(m.group(1)))
    except ValueError:  # 31/02/2026, 13/13/2026: not a date
        return None
    return None


def printed_heads(text: str) -> set[str]:
    """The tax heads whose label appears in the PDF text."""
    upper = text.upper()
    return {head for head, label in _HEAD_LABEL.items() if label.search(upper)}


def normalize_extraction(
    x: InvoiceExtraction, text: str | None, skip: frozenset[str] = frozenset()
) -> tuple[InvoiceExtraction, list[Change]]:
    """A cleaned copy of `x` and what changed. `text`: the PDF text layer, None for a scan.
    `skip`: fields a reviewer corrected ("lines" for the line items)."""
    changes: list[Change] = []
    updates: dict = {}

    raw = x.invoice_date.value
    if "invoice_date" not in skip and raw is not None:
        d = day_first_date(raw)
        if d is not None and d.isoformat() != raw:
            updates["invoice_date"] = x.invoice_date.model_copy(update={"value": d.isoformat()})
            changes.append(Change("invoice_date", raw, d.isoformat(), "read day first"))

    if text is not None:
        printed = printed_heads(text)
        # A text layer naming no tax head says nothing about which ones were charged.
        absent = [h for h in HEADS if h not in printed] if printed else []
        why = "label not printed on the invoice"
        for head in absent:
            total = f"{head}_total"
            read = getattr(x, total)
            if total not in skip and read.value is not None:
                updates[total] = read.model_copy(update={"value": None, "evidence": None})
                changes.append(Change(total, read.value, None, why))
        if absent and "lines" not in skip:
            lines = []
            for n, li in enumerate(x.lines, start=1):
                cleared = {h: None for h in absent if getattr(li, h) is not None}
                changes += [Change(f"lines[{n}].{h}", getattr(li, h), None, why) for h in cleared]
                lines.append(li.model_copy(update=cleared) if cleared else li)
            if any(c.field.startswith("lines[") for c in changes):
                updates["lines"] = lines

    return (x.model_copy(update=updates) if updates else x), changes
