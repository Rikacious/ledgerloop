"""GST rules for a purchase invoice, as plain functions over integer paise.

The LLM reads the invoice; this module decides whether what it read is a valid GST invoice.
Each rule is independent and reports one `RuleResult`, so a reviewer sees every problem at
once, and an invoice with exactly one defect fails exactly one rule (tested in both
directions: hypothesis mutations here, and the generator's answer key).

Tolerances (DOCUMENTATION §7.8):
- tax per line: each of CGST, SGST, IGST may differ from taxable x rate (rounded half up) by
  at most 1 paisa, which covers suppliers that truncate or round half to even;
- tax per invoice, when lines print no tax: at most 1 paisa per line per head;
- lines vs totals: exact. Both are printed by the same supplier from the same numbers;
- grand total: taxable + tax + round off must equal the grand total exactly, and the round
  off is at most Rs 1 either way. With no round off printed, the gap itself must be <= Rs 1.
"""

import re
from dataclasses import dataclass
from datetime import date

from invoice_extractor.gst.gstin import STATE_CODES, gstin_problem, normalize, state_of

MAX_INVOICE_NO_LEN = 16
# CGST Rules, rule 46(b): letters, digits, hyphen and slash only.
INVOICE_NO_RE = re.compile(r"^[A-Za-z0-9/-]+$")
LINE_TAX_TOLERANCE_PAISE = 1
ROUND_OFF_LIMIT_PAISE = 100

RULES: tuple[str, ...] = (
    "supplier_gstin",
    "buyer_gstin",
    "state_code",
    "tax_heads",
    "line_sum",
    "line_tax",
    "grand_total",
    "invoice_no",
)


@dataclass(frozen=True)
class Line:
    taxable_paise: int
    rate_bp: int  # GST rate in basis points: 18% = 1800
    cgst_paise: int | None = None  # None: the line prints no tax of its own
    sgst_paise: int | None = None
    igst_paise: int | None = None
    description: str = ""
    hsn: str = ""


@dataclass(frozen=True)
class GstInvoice:
    supplier_gstin: str
    buyer_gstin: str
    invoice_no: str
    invoice_date: date
    place_of_supply: str | None  # state code; None if the invoice doesn't print one
    lines: tuple[Line, ...]
    taxable_total_paise: int
    cgst_total_paise: int
    sgst_total_paise: int
    igst_total_paise: int
    grand_total_paise: int
    round_off_paise: int | None = None

    @property
    def tax_total_paise(self) -> int:
        return self.cgst_total_paise + self.sgst_total_paise + self.igst_total_paise


@dataclass(frozen=True)
class RuleResult:
    rule: str
    passed: bool
    detail: str = ""
    delta_paise: int | None = None  # the money a failure puts at stake, where there is one


def financial_year(d: date) -> str:
    """Indian financial year, April to March: 2026-04-01 -> '2026-27'."""
    start = d.year if d.month >= 4 else d.year - 1
    return f"{start}-{(start + 1) % 100:02d}"


def normalize_invoice_no(invoice_no: str) -> str:
    """The form used for duplicate detection: case and spaces ignored, everything else kept.
    `INV/26-27/0042` and `inv/26-27/0042` are one bill; `INV-26-27-0042` is another."""
    return "".join(invoice_no.split()).upper()


def duplicate_key(inv: GstInvoice) -> tuple[str, str, str]:
    """A supplier may not reuse an invoice number within a financial year. The database holds
    the real check (a unique index on this key); this is the same key in Python."""
    return (
        normalize(inv.supplier_gstin),
        financial_year(inv.invoice_date),
        normalize_invoice_no(inv.invoice_no),
    )


def place_of_supply(inv: GstInvoice) -> str:
    """The printed place of supply, or else the buyer's GSTIN state: for a B2B supply of goods
    delivered to the buyer, that is where the supply ends."""
    return inv.place_of_supply or state_of(inv.buyer_gstin)


def _half_up(n: int, d: int) -> int:
    """n / d rounded half away from zero, in integers (n may be negative, d > 0)."""
    q, r = divmod(abs(n), d)
    q += 2 * r >= d
    return q if n >= 0 else -q


def _gstin(rule: str, gstin: str) -> RuleResult:
    problem = gstin_problem(gstin)
    return RuleResult(rule, problem is None, problem or "")


def _state_code(inv: GstInvoice) -> RuleResult:
    bad = [
        f"{what} {code!r}"
        for what, code in (
            ("supplier GSTIN state", state_of(inv.supplier_gstin)),
            ("buyer GSTIN state", state_of(inv.buyer_gstin)),
            ("place of supply", inv.place_of_supply),
        )
        if code is not None and code not in STATE_CODES
    ]
    return RuleResult("state_code", not bad, "unknown " + ", ".join(bad) if bad else "")


def _tax_heads(inv: GstInvoice) -> RuleResult:
    """Intra-state (supplier state = place of supply): CGST + SGST, no IGST. Inter-state: IGST
    only. Charging the wrong heads sends the tax to the wrong government, and the buyer can't
    claim the input tax credit until the supplier issues a corrected invoice."""
    pos = place_of_supply(inv)
    intra = state_of(inv.supplier_gstin) == pos
    cgst_sgst = inv.cgst_total_paise + inv.sgst_total_paise
    if intra and inv.igst_total_paise:
        return RuleResult(
            "tax_heads",
            False,
            f"intra-state supply (state {pos}) charged IGST; expected CGST + SGST",
            inv.igst_total_paise,
        )
    if not intra and cgst_sgst:
        return RuleResult(
            "tax_heads",
            False,
            f"inter-state supply ({state_of(inv.supplier_gstin)} to {pos}) charged CGST + SGST;"
            " expected IGST",
            cgst_sgst,
        )
    return RuleResult("tax_heads", True)


def _line_sum(inv: GstInvoice) -> RuleResult:
    problems, worst = [], 0
    sums = [("taxable", sum(li.taxable_paise for li in inv.lines), inv.taxable_total_paise)]
    for head, total in (
        ("cgst", inv.cgst_total_paise),
        ("sgst", inv.sgst_total_paise),
        ("igst", inv.igst_total_paise),
    ):
        printed = [getattr(li, f"{head}_paise") for li in inv.lines]
        if all(p is not None for p in printed):  # lines without tax: nothing to sum
            sums.append((head, sum(printed), total))
    for name, line_sum, total in sums:
        if line_sum != total:
            problems.append(f"{name}: lines sum to {line_sum}, total says {total}")
            worst = max(worst, abs(total - line_sum))
    if not inv.lines:
        return RuleResult("line_sum", False, "no line items")
    return RuleResult("line_sum", not problems, "; ".join(problems), worst or None)


def _expected_heads(taxable: int, rate_bp: int, intra: bool) -> tuple[int, int, int]:
    if intra:
        half = _half_up(taxable * rate_bp, 20_000)
        return half, half, 0
    return 0, 0, _half_up(taxable * rate_bp, 10_000)


def _line_tax(inv: GstInvoice) -> RuleResult:
    intra = state_of(inv.supplier_gstin) == place_of_supply(inv)
    problems, delta = [], 0
    unprinted = []
    for n, li in enumerate(inv.lines, start=1):
        printed = (li.cgst_paise, li.sgst_paise, li.igst_paise)
        if all(p is None for p in printed):
            unprinted.append(li)
            continue
        # Judge the heads the line actually charged, so a wrong split (tax_heads' job) is
        # not also reported here as a wrong amount.
        charged_intra = bool((li.cgst_paise or 0) or (li.sgst_paise or 0)) or (
            intra and not li.igst_paise
        )
        expected = _expected_heads(li.taxable_paise, li.rate_bp, charged_intra)
        got = tuple(p or 0 for p in printed)
        off = [g - e for g, e in zip(got, expected, strict=True)]
        if any(abs(o) > LINE_TAX_TOLERANCE_PAISE for o in off):
            problems.append(
                f"line {n}: tax {sum(got)} on {li.taxable_paise} at {li.rate_bp / 100:g}%,"
                f" expected {sum(expected)}"
            )
            delta += abs(sum(off))
    if unprinted:
        # Tax printed only per invoice: compare the totals with the lines' implied tax.
        if len(unprinted) != len(inv.lines):
            problems.append("some lines print tax and some don't")
        else:
            exp = [_expected_heads(li.taxable_paise, li.rate_bp, intra) for li in inv.lines]
            expected_total = sum(sum(e) for e in exp)
            allowed = LINE_TAX_TOLERANCE_PAISE * len(inv.lines) * (2 if intra else 1)
            gap = inv.tax_total_paise - expected_total
            if abs(gap) > allowed:
                problems.append(f"tax total {inv.tax_total_paise}, expected {expected_total}")
                delta += abs(gap)
    return RuleResult("line_tax", not problems, "; ".join(problems), delta or None)


def _grand_total(inv: GstInvoice) -> RuleResult:
    gap = inv.grand_total_paise - (inv.taxable_total_paise + inv.tax_total_paise)
    if inv.round_off_paise is None:
        ok = abs(gap) <= ROUND_OFF_LIMIT_PAISE
        detail = "" if ok else f"grand total is {gap} paise from taxable + tax, no round off"
    elif abs(inv.round_off_paise) > ROUND_OFF_LIMIT_PAISE:
        ok, detail = False, f"round off {inv.round_off_paise} paise is more than Rs 1"
    else:
        ok = gap == inv.round_off_paise
        detail = "" if ok else f"taxable + tax + round off is {gap - inv.round_off_paise} short"
    delta = None if ok else abs(gap - (inv.round_off_paise or 0))
    return RuleResult("grand_total", ok, detail, delta)


def _invoice_no(inv: GstInvoice) -> RuleResult:
    no = inv.invoice_no.strip()
    if not no:
        return RuleResult("invoice_no", False, "missing")
    if len(no) > MAX_INVOICE_NO_LEN:
        return RuleResult("invoice_no", False, f"{len(no)} characters, at most 16 allowed")
    if not INVOICE_NO_RE.match(no):
        return RuleResult("invoice_no", False, "only letters, digits, '-' and '/' are allowed")
    return RuleResult("invoice_no", True)


def validate(inv: GstInvoice) -> list[RuleResult]:
    """Every rule, in `RULES` order. The duplicate-bill rule needs other invoices, so it is
    checked against the database, keyed by `duplicate_key`."""
    return [
        _gstin("supplier_gstin", inv.supplier_gstin),
        _gstin("buyer_gstin", inv.buyer_gstin),
        _state_code(inv),
        _tax_heads(inv),
        _line_sum(inv),
        _line_tax(inv),
        _grand_total(inv),
        _invoice_no(inv),
    ]


def failed(results: list[RuleResult]) -> list[str]:
    return [r.rule for r in results if not r.passed]
