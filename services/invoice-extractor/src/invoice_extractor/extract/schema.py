"""What the model returns for one invoice: every value as text, exactly as printed.

Amounts and dates stay strings here; `convert.py` parses them with the same rules as the rest
of the system. The model never does arithmetic and never fixes a value: if the invoice prints
a wrong total, the extraction must carry the wrong total so the GST rules can flag it.

Header fields carry a confidence and the evidence (the printed text the value was read from).
Line items carry one confidence per line, to keep the output, which is billed per token, small.

The JSON schema sent to the API is generated from these models (`response_schema()`):
structured outputs need `additionalProperties: false` on every object, hence `extra="forbid"`,
and support no length or range constraints, so there are none.
"""

from typing import Literal

from pydantic import BaseModel, ConfigDict

Confidence = Literal["high", "medium", "low"]


class Read(BaseModel):
    """One header value as read from the invoice."""

    model_config = ConfigDict(extra="forbid")

    value: str | None  # None: not printed on the invoice
    confidence: Confidence
    evidence: str | None  # the exact printed text the value comes from


class LineRead(BaseModel):
    model_config = ConfigDict(extra="forbid")

    description: str
    hsn: str | None
    qty: str | None
    unit_price: str | None
    taxable: str
    rate: str  # as printed, e.g. "18%"
    cgst: str | None  # None: the line has no CGST column or amount
    sgst: str | None
    igst: str | None
    confidence: Confidence


class InvoiceExtraction(BaseModel):
    model_config = ConfigDict(extra="forbid")

    supplier_name: Read
    supplier_gstin: Read
    buyer_name: Read
    buyer_gstin: Read
    invoice_no: Read
    invoice_date: Read  # value as YYYY-MM-DD; evidence as printed
    place_of_supply: Read  # value as the 2-digit state code
    lines: list[LineRead]
    taxable_total: Read
    cgst_total: Read
    sgst_total: Read
    igst_total: Read
    round_off: Read
    grand_total: Read


HEADER_FIELDS: tuple[str, ...] = tuple(
    name for name, f in InvoiceExtraction.model_fields.items() if f.annotation is Read
)

# Fields whose doubt sends an invoice to review: they decide who is paid, how much, and
# whether the tax credit is claimable. Names are not here: the GSTIN identifies the party.
KEY_FIELDS: tuple[str, ...] = (
    "supplier_gstin",
    "buyer_gstin",
    "invoice_no",
    "invoice_date",
    "place_of_supply",
    "taxable_total",
    "cgst_total",
    "sgst_total",
    "igst_total",
    "round_off",
    "grand_total",
)

# Fields whose value is copied from the page character for character, so it must appear
# inside its own evidence. Dates and the place of supply are normalised by the model
# (YYYY-MM-DD, a state code), so for them only the evidence itself is checked.
VERBATIM_FIELDS: frozenset[str] = frozenset(KEY_FIELDS) - {"invoice_date", "place_of_supply"}


def response_schema() -> dict:
    return InvoiceExtraction.model_json_schema()
