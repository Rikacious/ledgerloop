"""Draws GST purchase invoices with known field values and injected rule violations.

Tax rule (the one the validator must agree with, DOCUMENTATION §7.8):
- each line: taxable = qty x unit price;
- intra-state (supplier state = place of supply): CGST = SGST = round_half_up(taxable x rate / 200)
  per line, so each half is rounded separately;
- inter-state: IGST = round_half_up(taxable x rate / 100) per line;
- totals are sums of the lines; the grand total is rounded to the nearest rupee (half up) and
  the difference is printed as "round off" (between -0.49 and +0.50).

Each invoice has at most one injected problem, so the validator's answer key is unambiguous.
"""

import random
from dataclasses import dataclass, replace
from datetime import date, timedelta

from datagen.invoices.gstin import make_gstin, with_wrong_check
from datagen.invoices.model import Invoice, LineItem, Party, financial_year
from datagen.money import div_round_half_up

LINES_PER_PAGE = 14  # the "long" layout breaks the line table after this many rows

# The problems the GST rules must catch (DOCUMENTATION §7.8). Order matters for
# determinism: they are assigned in this order.
PROBLEMS: tuple[str, ...] = (
    "bad_gstin_check",  # supplier GSTIN with a wrong check character
    "wrong_tax_split",  # inter-state supply charged CGST + SGST instead of IGST
    "line_sum_mismatch",  # printed taxable total != sum of the lines
    "tax_rate_mismatch",  # one line's tax != taxable x rate
    "invoice_no_too_long",  # more than 16 characters
    "duplicate_invoice",  # same supplier, FY and invoice number as an earlier invoice
)

LAYOUTS: tuple[str, ...] = ("classic", "minimal", "two_column", "landscape", "long")

BUYER_STATE = "27"  # Maharashtra
RATES = (5, 12, 18, 28)

_SUPPLIER_NAMES = (
    "Shree Ganesh Packaging Pvt Ltd",
    "Kaveri Office Supplies",
    "Deccan Courier Services LLP",
    "Narmada Textiles Pvt Ltd",
    "Sahyadri Print Works",
    "Ganga Electricals",
    "Vindhya Logistics Pvt Ltd",
    "Konkan Cartons",
    "Aravali IT Solutions Pvt Ltd",
    "Malabar Spices Trading Co",
    "Thar Industrial Tools",
    "Sundarban Paper Mills Ltd",
)
_SUPPLIER_STATES = ("27", "27", "27", "29", "24", "07", "33", "19", "36", "08", "32", "09")
_CITIES = {
    "27": "Pune",
    "29": "Bengaluru",
    "24": "Ahmedabad",
    "07": "New Delhi",
    "33": "Chennai",
    "19": "Kolkata",
    "36": "Hyderabad",
    "08": "Jaipur",
    "32": "Kochi",
    "09": "Lucknow",
}
_ITEMS = (
    ("Corrugated boxes 5-ply", "48191010", 18),
    ("Bubble wrap roll 1m x 100m", "39232990", 18),
    ("Packing tape 48mm", "39191000", 18),
    ("A4 copier paper 75gsm (ream)", "48025690", 12),
    ("Courier charges - domestic", "996812", 18),
    ("Cotton tote bags", "42022220", 5),
    ("Printed labels (roll of 1000)", "48211020", 18),
    ("LED tube light 20W", "94054090", 12),
    ("Annual software subscription", "997331", 18),
    ("Whole black pepper 1kg", "09041110", 5),
    ("Cordless drill 18V", "84672100", 18),
    ("Air conditioner 1.5 ton", "84151010", 28),
    ("Office chair, mesh", "94013000", 18),
    ("Toner cartridge", "84439959", 18),
)


@dataclass(frozen=True)
class InvoiceConfig:
    count: int = 50
    seed: int = 7
    per_problem: int = 3  # invoices per injected problem type
    scan_rate: float = 0.2  # share of single-page invoices delivered as a scanned JPEG
    start: date = date(2026, 10, 1)
    days: int = 90


@dataclass
class InvoiceCase:
    """One generated file: the invoice it shows, its layout and its media type."""

    file_name: str
    media_type: str  # application/pdf or image/jpeg
    invoice: Invoice


def _suppliers(rng: random.Random) -> list[Party]:
    parties = []
    for name, state in zip(_SUPPLIER_NAMES, _SUPPLIER_STATES, strict=True):
        entity = "F" if ("LLP" in name or "Co" in name.split()) else "C"
        city = _CITIES[state]
        parties.append(
            Party(
                name=name,
                gstin=make_gstin(rng, state, entity),
                address=f"Plot {rng.randint(1, 250)}, Industrial Area, {city}",
                state_code=state,
            )
        )
    return parties


def _buyer(rng: random.Random) -> Party:
    return Party(
        name="LedgerLoop Demo Traders Pvt Ltd",
        gstin=make_gstin(rng, BUYER_STATE, "C"),
        address="Unit 12, Example Business Park, Pune",
        state_code=BUYER_STATE,
    )


def _invoice_no(rng: random.Random, fy: str, seq: int) -> str:
    style = rng.randrange(4)
    short_fy = fy[2:4] + fy[5:7]  # '2026-27' -> '2627'
    if style == 0:
        return f"INV/{fy[2:]}/{seq:04d}"  # INV/26-27/0042 (14)
    if style == 1:
        return f"SG-{short_fy}-{seq:05d}"  # SG-2627-00042 (13)
    if style == 2:
        return f"{seq:06d}"
    return f"T{short_fy}{seq:04d}"


def _line(rng: random.Random, inter_state: bool) -> LineItem:
    desc, hsn, rate = rng.choice(_ITEMS)
    qty = rng.choice((1, 1, 2, 3, 5, 10, 12, 20, 25, 50, 100))
    unit = rng.randrange(1_500, 2_500_000)  # Rs 15 to Rs 25,000
    if qty >= 20:
        unit = rng.randrange(1_500, 60_000)
    taxable = qty * unit
    if inter_state:
        cgst = sgst = 0
        igst = div_round_half_up(taxable * rate, 100)
    else:
        cgst = sgst = div_round_half_up(taxable * rate, 200)
        igst = 0
    return LineItem(desc, hsn, qty, unit, rate, taxable, cgst, sgst, igst)


def _totals(inv: Invoice) -> None:
    """Set every printed total from the lines (the clean case)."""
    inv.taxable_total_paise = sum(li.taxable_paise for li in inv.lines)
    inv.cgst_total_paise = sum(li.cgst_paise for li in inv.lines)
    inv.sgst_total_paise = sum(li.sgst_paise for li in inv.lines)
    inv.igst_total_paise = sum(li.igst_paise for li in inv.lines)
    exact = inv.taxable_total_paise + inv.tax_total_paise
    rounded = div_round_half_up(exact, 100) * 100
    inv.round_off_paise = rounded - exact
    inv.grand_total_paise = rounded


def _draw(rng: random.Random, cfg: InvoiceConfig, supplier: Party, buyer: Party, seq: int):
    when = cfg.start + timedelta(days=rng.randrange(cfg.days))
    layout = rng.choice(LAYOUTS)
    n_lines = rng.randint(LINES_PER_PAGE + 1, 26) if layout == "long" else rng.randint(1, 8)
    inter = supplier.state_code != buyer.state_code
    inv = Invoice(
        invoice_no=_invoice_no(rng, financial_year(when), seq),
        invoice_date=when,
        supplier=supplier,
        buyer=buyer,
        place_of_supply=buyer.state_code,
        lines=[_line(rng, inter) for _ in range(n_lines)],
        taxable_total_paise=0,
        cgst_total_paise=0,
        sgst_total_paise=0,
        igst_total_paise=0,
        round_off_paise=0,
        grand_total_paise=0,
        layout=layout,
    )
    _totals(inv)
    return inv


def _inject(rng: random.Random, inv: Invoice, problem: str, earlier: list[Invoice]) -> Invoice:
    inv.problems.append(problem)
    if problem == "bad_gstin_check":
        inv.supplier = replace(inv.supplier, gstin=with_wrong_check(inv.supplier.gstin))
    elif problem == "wrong_tax_split":
        # Needs an inter-state supply; the caller only picks those for this problem.
        for li in inv.lines:
            li.cgst_paise = li.sgst_paise = div_round_half_up(li.taxable_paise * li.rate_pct, 200)
            li.igst_paise = 0
        _totals(inv)
    elif problem == "line_sum_mismatch":
        # Whole rupees (Rs 10 to Rs 5,000), so the grand total stays rounded to the rupee.
        delta = rng.choice((-1, 1)) * rng.randrange(10, 5_000) * 100
        inv.taxable_total_paise += delta
        inv.grand_total_paise += delta
    elif problem == "tax_rate_mismatch":
        li = rng.choice(inv.lines)
        bump = rng.randrange(500, 50_000)  # Rs 5 to Rs 500 more tax than the rate gives
        if li.igst_paise:
            li.igst_paise += bump
        else:
            li.cgst_paise += bump // 2
            li.sgst_paise += bump - bump // 2
        _totals(inv)
    elif problem == "invoice_no_too_long":
        inv.invoice_no = f"INV/{financial_year(inv.invoice_date)}/LKO/{rng.randrange(10**6):06d}"
        assert len(inv.invoice_no) > 16
    elif problem == "duplicate_invoice":
        source = rng.choice(earlier)
        was_inter = inv.inter_state  # before the supplier changes, or the check below is moot
        inv.supplier = source.supplier
        inv.invoice_no = source.invoice_no
        # Same FY as the original: re-date it close to it.
        inv.invoice_date = source.invoice_date + timedelta(days=rng.randrange(0, 5))
        if financial_year(inv.invoice_date) != financial_year(source.invoice_date):
            inv.invoice_date = source.invoice_date
        if was_inter != inv.inter_state:
            inv.lines = [_line(rng, source.inter_state) for _ in inv.lines]
            _totals(inv)
    else:
        raise ValueError(problem)
    return inv


def generate_invoices(cfg: InvoiceConfig) -> list[InvoiceCase]:
    """`cfg.count` invoices; `cfg.per_problem` of each problem type, the rest clean."""
    needed = cfg.per_problem * len(PROBLEMS)
    if needed > cfg.count - 1:  # invoice 0 stays clean, as the first duplicate's source
        raise ValueError(
            f"{needed} problem invoices need at least {needed + 1} invoices, got {cfg.count}"
        )
    rng = random.Random(cfg.seed)
    suppliers = _suppliers(rng)
    buyer = _buyer(rng)
    inter_suppliers = [s for s in suppliers if s.state_code != buyer.state_code]

    invoices = [
        _draw(rng, cfg, rng.choice(suppliers), buyer, seq) for seq in range(1, cfg.count + 1)
    ]
    # Problems go to distinct invoices, all chosen before any is injected: a duplicate copies
    # an earlier invoice that must stay clean, so no later injection may land on it. Invoice 0
    # is never chosen, so every duplicate has a clean invoice to copy. A wrong tax split needs
    # an inter-state supply.
    order = list(range(1, cfg.count))
    rng.shuffle(order)
    chosen = order[:needed]
    problem_of = {idx: PROBLEMS[k // cfg.per_problem] for k, idx in enumerate(chosen)}
    for idx in chosen:
        problem = problem_of[idx]
        inv = invoices[idx]
        if problem == "wrong_tax_split" and not inv.inter_state:
            inv.supplier = rng.choice(inter_suppliers)
            inv.lines = [_line(rng, True) for _ in inv.lines]
            _totals(inv)
        earlier = [invoices[i] for i in range(idx) if i not in problem_of]
        _inject(rng, inv, problem, earlier)

    cases = []
    for i, inv in enumerate(invoices, start=1):
        scan = inv.layout != "long" and rng.random() < cfg.scan_rate
        ext, media = ("jpg", "image/jpeg") if scan else ("pdf", "application/pdf")
        cases.append(InvoiceCase(f"invoice_{i:03d}.{ext}", media, inv))
    return cases
