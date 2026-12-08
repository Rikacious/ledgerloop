"""Model output (text) -> GstInvoice (integer paise, dates, state codes).

Everything the model returns is parsed here with the system's own rules (gst/money.py): a value
that doesn't parse is reported by field, never guessed.
"""

import re
from datetime import date

from invoice_extractor.extract.schema import InvoiceExtraction
from invoice_extractor.gst.gstin import normalize
from invoice_extractor.gst.money import parse_amount, parse_rate_bp
from invoice_extractor.gst.rules import GstInvoice, Line

_STATE_CODE = re.compile(r"\b(\d{2})\b")


class Unreadable(Exception):
    def __init__(self, problems: list[tuple[str, str]]) -> None:
        super().__init__("; ".join(f"{f}: {why}" for f, why in problems))
        self.problems = problems  # (field, why)


def to_gst_invoice(x: InvoiceExtraction) -> GstInvoice:
    """Raise Unreadable listing every field that couldn't be parsed."""
    problems: list[tuple[str, str]] = []

    def amount(name: str, text: str | None, *, required: bool = False) -> int | None:
        if text is None or not text.strip():
            if required:
                problems.append((name, "missing"))
            return None
        try:
            return parse_amount(text)
        except ValueError as e:
            problems.append((name, str(e)))
            return None

    def text_value(name: str) -> str:
        value = getattr(x, name).value
        if value is None or not value.strip():
            problems.append((name, "missing"))
            return ""
        return value.strip()

    supplier = normalize(text_value("supplier_gstin"))
    buyer = normalize(text_value("buyer_gstin"))
    invoice_no = text_value("invoice_no")

    invoice_date = None
    raw_date = text_value("invoice_date")
    if raw_date:
        try:
            invoice_date = date.fromisoformat(raw_date)
        except ValueError:
            problems.append(("invoice_date", f"not a YYYY-MM-DD date: {raw_date!r}"))

    pos = None
    if x.place_of_supply.value:
        m = _STATE_CODE.search(x.place_of_supply.value)
        if m:
            pos = m.group(1)
        else:
            problems.append(("place_of_supply", f"no state code in {x.place_of_supply.value!r}"))

    lines = []
    if not x.lines:
        problems.append(("lines", "no line items"))
    for n, li in enumerate(x.lines, start=1):
        taxable = amount(f"lines[{n}].taxable", li.taxable, required=True)
        try:
            rate = parse_rate_bp(li.rate)
        except ValueError as e:
            problems.append((f"lines[{n}].rate", str(e)))
            rate = None
        heads = [amount(f"lines[{n}].{h}", getattr(li, h)) for h in ("cgst", "sgst", "igst")]
        if taxable is not None and rate is not None:
            lines.append(Line(taxable, rate, *heads, description=li.description, hsn=li.hsn or ""))

    taxable_total = amount("taxable_total", x.taxable_total.value, required=True)
    grand_total = amount("grand_total", x.grand_total.value, required=True)
    # A tax head the invoice doesn't charge is null: zero.
    cgst = amount("cgst_total", x.cgst_total.value) or 0
    sgst = amount("sgst_total", x.sgst_total.value) or 0
    igst = amount("igst_total", x.igst_total.value) or 0
    round_off = amount("round_off", x.round_off.value)

    if problems:
        raise Unreadable(problems)
    assert invoice_date is not None and taxable_total is not None and grand_total is not None
    return GstInvoice(
        supplier_gstin=supplier,
        buyer_gstin=buyer,
        invoice_no=invoice_no,
        invoice_date=invoice_date,
        place_of_supply=pos,
        lines=tuple(lines),
        taxable_total_paise=taxable_total,
        cgst_total_paise=cgst,
        sgst_total_paise=sgst,
        igst_total_paise=igst,
        round_off_paise=round_off,
        grand_total_paise=grand_total,
    )
