"""A GST purchase invoice as the generator draws it. Every amount is integer paise."""

from dataclasses import dataclass, field
from datetime import date


@dataclass(frozen=True)
class Party:
    name: str
    gstin: str
    address: str
    state_code: str


@dataclass
class LineItem:
    description: str
    hsn: str
    qty: int
    unit_price_paise: int
    rate_pct: int  # GST rate: 5, 12, 18 or 28
    taxable_paise: int
    cgst_paise: int
    sgst_paise: int
    igst_paise: int

    @property
    def tax_paise(self) -> int:
        return self.cgst_paise + self.sgst_paise + self.igst_paise


@dataclass
class Invoice:
    invoice_no: str
    invoice_date: date
    supplier: Party
    buyer: Party
    place_of_supply: str  # state code
    lines: list[LineItem]
    # Printed totals. On a clean invoice they equal the sums of the lines; an injected
    # problem may make one of them disagree, as a real invoice with an error would.
    taxable_total_paise: int
    cgst_total_paise: int
    sgst_total_paise: int
    igst_total_paise: int
    round_off_paise: int
    grand_total_paise: int
    layout: str = "classic"
    problems: list[str] = field(default_factory=list)

    @property
    def tax_total_paise(self) -> int:
        return self.cgst_total_paise + self.sgst_total_paise + self.igst_total_paise

    @property
    def inter_state(self) -> bool:
        return self.supplier.state_code != self.place_of_supply


def financial_year(d: date) -> str:
    """Indian financial year (April to March) as '2026-27'."""
    start = d.year if d.month >= 4 else d.year - 1
    return f"{start}-{(start + 1) % 100:02d}"
