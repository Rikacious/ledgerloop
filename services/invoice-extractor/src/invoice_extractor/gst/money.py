"""Rupee text to integer paise, with no float anywhere.

`parse_rupees` mirrors recon-engine's `money::parse_rupees` (services/recon-engine/src/money.rs)
rule for rule, and the tests use the same cases: an amount means the same thing in both
services. `parse_amount` adds what an invoice (rather than a CSV) may print around a number:
a currency mark, and the GST rate as a percentage.
"""

import re


class MoneyError(ValueError):
    """An amount that can't be read. `kind` matches the Rust `MoneyError` variants."""

    def __init__(self, kind: str, text: str) -> None:
        super().__init__(f"{kind}: {text!r}")
        self.kind = kind  # empty | invalid | too_many_decimals | bad_grouping | overflow
        self.text = text


I64_MAX = 2**63 - 1


def parse_rupees(text: str) -> int:
    """Accepts an optional sign, Western (1,462,362.40) or Indian (14,62,362.40) digit grouping
    and 0-2 decimal places. Rejects exponents, 3+ decimals, misplaced commas and anything that
    overflows a signed 64-bit integer (the BIGINT the database stores)."""
    s = text.strip()
    if not s:
        raise MoneyError("empty", text)
    negative = s[0] == "-"
    unsigned = s[1:] if s[0] in "+-" else s
    whole, dot, fraction = unsigned.partition(".")

    if not whole or not all(c.isascii() and (c.isdigit() or c == ",") for c in whole):
        raise MoneyError("invalid", text)
    if "," in whole:
        # Groups: first 1-3 digits, middle 2 (Indian) or 3 (Western), last exactly 3.
        first, *middle, last = whole.split(",")
        if not (1 <= len(first) <= 3 and len(last) == 3 and all(len(g) in (2, 3) for g in middle)):
            raise MoneyError("bad_grouping", text)
    digits = whole.replace(",", "")

    if dot:
        if not fraction or not all(c.isascii() and c.isdigit() for c in fraction):
            raise MoneyError("invalid", text)
        if len(fraction) > 2:
            raise MoneyError("too_many_decimals", text)
        fraction_paise = int(fraction) * 10 ** (2 - len(fraction))  # "5" is 50 paise
    else:
        fraction_paise = 0

    paise = int(digits) * 100 + fraction_paise
    if paise > I64_MAX:
        raise MoneyError("overflow", text)
    return -paise if negative else paise


# Currency marks an invoice may print before (or, rarely, after) an amount.
_CURRENCY = re.compile(r"^(?:₹|rs\.?|inr)\s*|\s*(?:₹|rs\.?|inr|/-)$", re.IGNORECASE)


def parse_amount(text: str) -> int:
    """An amount as printed on an invoice: `₹ 1,23,721.00`, `Rs. 500`, `INR 12.50`, `500/-`.
    A minus sign may come before or after the currency mark (`-₹0.28`, `₹-0.28`)."""
    s = text.strip()
    sign = ""
    if s[:1] in "+-":
        sign, s = s[0], s[1:]
    prev = None
    while prev != s:  # strip a mark at either end, then any leftover spaces
        prev, s = s, _CURRENCY.sub("", s).strip()
    return parse_rupees(sign + s)


def parse_rate_bp(text: str) -> int:
    """A GST rate as basis points: `18%` -> 1800, `0.25` -> 25, `12.5 %` -> 1250. Basis points
    keep fractional rates (0.25%, 1.5%) in integers. At most 2 decimal places."""
    s = text.strip().removesuffix("%").strip()
    whole, dot, fraction = s.partition(".")
    if not whole.isascii() or not whole.isdigit():
        raise ValueError(f"invalid GST rate: {text!r}")
    if dot and (not fraction.isascii() or not fraction.isdigit() or len(fraction) > 2):
        raise ValueError(f"invalid GST rate: {text!r}")
    bp = int(whole) * 100 + (int(fraction) * 10 ** (2 - len(fraction)) if dot else 0)
    if bp > 100_00:
        raise ValueError(f"GST rate above 100%: {text!r}")
    return bp
