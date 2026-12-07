"""Money helpers. Every amount is an integer number of paise; floats are never used for money."""


def div_round_half_up(numerator: int, denominator: int) -> int:
    """Integer division that rounds a remainder of exactly half (or more) up.

    This is the single rounding rule used for fees:
        fee = div_round_half_up(gross_paise * mdr_bps, 10_000)
        gst = div_round_half_up(fee * 18, 100)
    Only defined for non-negative numerators: fees are always computed on positive amounts.
    """
    if numerator < 0 or denominator <= 0:
        raise ValueError("div_round_half_up expects numerator >= 0 and denominator > 0")
    quotient, remainder = divmod(numerator, denominator)
    return quotient + (1 if 2 * remainder >= denominator else 0)


def format_rupees(paise: int, *, indian_grouping: bool = False) -> str:
    """Format paise as a rupee string: 146236240 -> '1462362.40' or '14,62,362.40'."""
    sign = "-" if paise < 0 else ""
    rupees, fraction = divmod(abs(paise), 100)
    whole = _group_indian(rupees) if indian_grouping else str(rupees)
    return f"{sign}{whole}.{fraction:02d}"


def _group_indian(rupees: int) -> str:
    """Indian digit grouping: the last three digits, then groups of two (12,34,567)."""
    digits = str(rupees)
    if len(digits) <= 3:
        return digits
    head, tail = digits[:-3], digits[-3:]
    groups: list[str] = []
    while len(head) > 2:
        groups.insert(0, head[-2:])
        head = head[:-2]
    if head:
        groups.insert(0, head)
    return ",".join([*groups, tail])


def parse_rupees(text: str) -> int:
    """Parse a rupee string (optional sign, optional commas, 0-2 decimals) into paise."""
    cleaned = text.strip().replace(",", "")
    sign = -1 if cleaned.startswith("-") else 1
    if cleaned[:1] in ("+", "-"):
        cleaned = cleaned[1:]  # exactly one sign; "--5" must stay invalid
    whole, _, fraction = cleaned.partition(".")
    if not whole.isdigit() or (fraction and (not fraction.isdigit() or len(fraction) > 2)):
        raise ValueError(f"invalid rupee amount: {text!r}")
    return sign * (int(whole) * 100 + int(fraction.ljust(2, "0")))
