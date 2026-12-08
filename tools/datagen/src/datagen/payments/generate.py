"""Payables (approved purchase invoices) and the bank debits that pay them.

The test set for recon-engine's payable matching (DOCUMENTATION §7.10). Each payable gets
one planned outcome, and the injected problems come in exact counts:

| Outcome   | Bank statement                                          | Expected result      |
|-----------|---------------------------------------------------------|----------------------|
| reference | one debit, narration has name + invoice no, exact total | matched, `reference` |
| amount    | one debit, name only, exact total                       | matched, `amount`    |
| tds       | one debit, name only, total minus TDS on taxable value  | matched, `tds`       |
| combined  | one debit, name only, paying 2-4 invoices of a supplier | matched, `combined`  |
| not_due   | nothing yet: the payment falls after the statement ends | unmatched, no flag   |
| short     | (anomaly) reference debit for less than the total       | `payment_mismatch`   |
| duplicate | (anomaly) two reference debits for the same invoice     | `duplicate_payment`  |
| overdue   | (anomaly) nothing, and more than 45 days have passed    | `overdue_payable`    |

Plus `unexplained_debit` anomalies (a debit to a known supplier that pays none of its
invoices) and noise debits (rent, salary, GST, bank charges) that must raise nothing.

TDS rule (the one the matcher must agree with): TDS = taxable value x rate, rounded to the
nearest rupee, half up. The matcher accepts any debit within Rs 1 of total - taxable x rate.

So that the answer key is unambiguous, a supplier never has two payables whose payable
amounts (the total, or the total net of TDS at any rate) are within Rs 1 of each other.
"""

import random
from dataclasses import dataclass, field
from datetime import date, timedelta

from datagen.invoices.generate import InvoiceConfig, _buyer, _draw, _suppliers
from datagen.invoices.model import Invoice, Party, financial_year
from datagen.money import div_round_half_up

# Mirrored in services/recon-engine/src/recon/rules.rs.
DUE_DAYS = 45  # credit terms: unpaid this long after the invoice date is overdue
WINDOW_DAYS = 120  # a payment may come this many days after the invoice date
TDS_RATES_BP = (10, 100, 200, 1_000)  # 194Q 0.1%, 194C 1% / 2%, 194J 10%
TDS_TOLERANCE_PAISE = 100

ANOMALIES: tuple[str, ...] = ("short", "duplicate", "overdue", "unexplained")
METHOD_WEIGHTS = (("reference", 40), ("amount", 25), ("tds", 20), ("combined", 15))
OPENING_HEADROOM_PAISE = 10_000_000_00  # Rs 1 crore above everything paid out
ACCOUNT_REF = "ACC-PAY-01"


@dataclass(frozen=True)
class PaymentsConfig:
    count: int = 1_000  # payables
    per_anomaly: int = 20  # of each of ANOMALIES
    seed: int = 7
    start: date = date(2026, 10, 1)
    days: int = 90  # invoice dates and the statement both cover [start, start + days)


@dataclass(slots=True)
class Debit:
    value_date: date
    narration: str
    ref_no: str
    amount_paise: int  # positive: money out


@dataclass(slots=True)
class Payable:
    invoice: Invoice
    outcome: str  # reference | amount | tds | combined | not_due | short | duplicate | overdue
    debits: list[Debit] = field(default_factory=list)  # the debit(s) that pay it, in order
    tds_rate_bp: int = 0
    delta_paise: int = 0  # for short: total - paid

    @property
    def bill_key(self) -> tuple[str, str, str]:
        inv = self.invoice
        no = "".join(inv.invoice_no.split()).upper()
        return (inv.supplier.gstin, financial_year(inv.invoice_date), no)


@dataclass(slots=True)
class Unexplained:
    debit: Debit
    supplier: Party


@dataclass
class PaymentsDataset:
    seed: int
    as_of: date
    payables: list[Payable]
    unexplained: list[Unexplained]
    noise: list[Debit]
    opening_balance_paise: int


def tds_paise(taxable_paise: int, rate_bp: int) -> int:
    """TDS on the taxable value, rounded to the nearest rupee (half up)."""
    return div_round_half_up(taxable_paise * rate_bp, 10_000 * 100) * 100


def payable_amounts(inv: Invoice) -> list[int]:
    """Every amount a correct payment of this invoice could be: the total, or the total net
    of TDS at one of the rates (exact, before rounding to the rupee)."""
    total = inv.grand_total_paise
    return [total] + [
        total - div_round_half_up(inv.taxable_total_paise * bp, 10_000) for bp in TDS_RATES_BP
    ]


def _close(amount: int, others: list[int]) -> bool:
    return any(abs(amount - o) <= TDS_TOLERANCE_PAISE for o in others)


def _narration(supplier: Party, reference: str | None = None) -> str:
    name = supplier.name.upper()[:20].strip()
    return f"NEFT DR-{name}-{reference}" if reference else f"NEFT DR-{name}"


class _Refs:
    """Unique bank references (NEFT-style), so the answer key can name a debit by its ref."""

    def __init__(self, rng: random.Random) -> None:
        self.rng = rng
        self.seen: set[str] = set()

    def __call__(self) -> str:
        while True:
            ref = f"N{self.rng.randrange(10**15):015d}"
            if ref not in self.seen:
                self.seen.add(ref)
                return ref


def generate_payments(cfg: PaymentsConfig) -> PaymentsDataset:
    if cfg.days < DUE_DAYS + 20:
        raise ValueError(f"days must be at least {DUE_DAYS + 20} so invoices can become overdue")
    rng = random.Random(cfg.seed)
    suppliers = _suppliers(rng)
    buyer = _buyer(rng)
    end = cfg.start + timedelta(days=cfg.days - 1)  # last statement day = the run's as_of
    refs = _Refs(rng)
    inv_cfg = InvoiceConfig(start=cfg.start, days=cfg.days)

    # Draw invoices, dropping any whose payable amounts come within Rs 1 of another invoice
    # of the same supplier (module docstring).
    invoices: list[Invoice] = []
    amounts_of: dict[str, list[int]] = {}
    seq = 0
    while len(invoices) < cfg.count:
        seq += 1
        inv = _draw(rng, inv_cfg, rng.choice(suppliers), buyer, seq)
        mine = payable_amounts(inv)
        taken = amounts_of.setdefault(inv.supplier.gstin, [])
        if any(_close(a, taken) for a in mine):
            continue
        taken.extend(mine)
        invoices.append(inv)
    invoices.sort(key=lambda i: (i.invoice_date, i.invoice_no))

    # Anomalies go to distinct invoices that leave room for them before `end`.
    payables = [Payable(inv, "") for inv in invoices]
    order = list(range(len(payables)))
    rng.shuffle(order)

    def take(n: int, fits) -> list[Payable]:
        chosen = []
        for i in list(order):
            if len(chosen) == n:
                break
            if fits(payables[i].invoice.invoice_date):
                chosen.append(payables[i])
                order.remove(i)
        if len(chosen) < n:
            raise ValueError(f"not enough invoices for {n} anomalies; raise --count")
        return chosen

    for p in take(cfg.per_anomaly, lambda d: d + timedelta(days=DUE_DAYS) <= end):
        p.outcome = "overdue"
    for p in take(cfg.per_anomaly, lambda d: d + timedelta(days=10) <= end):
        p.outcome = "short"
        inv = p.invoice
        while True:
            short = rng.randint(1, max(1, inv.grand_total_paise // 1_000)) * 100
            paid = inv.grand_total_paise - short
            if paid > 0 and not _close(paid, payable_amounts(inv)):
                break
        p.delta_paise = short
        day = inv.invoice_date + timedelta(
            days=rng.randint(3, min(40, (end - inv.invoice_date).days))
        )
        p.debits.append(Debit(day, _narration(inv.supplier, inv.invoice_no), refs(), paid))
    for p in take(cfg.per_anomaly, lambda d: d + timedelta(days=15) <= end):
        p.outcome = "duplicate"
        inv = p.invoice
        first = inv.invoice_date + timedelta(days=rng.randint(3, (end - inv.invoice_date).days - 7))
        second = first + timedelta(days=rng.randint(1, 7))
        for day in (first, second):
            p.debits.append(
                Debit(day, _narration(inv.supplier, inv.invoice_no), refs(), inv.grand_total_paise)
            )

    # The rest are paid normally, or not yet.
    methods, weights = zip(*METHOD_WEIGHTS, strict=True)
    combined: dict[str, list[Payable]] = {}
    for p in payables:
        if p.outcome:
            continue
        inv = p.invoice
        method = rng.choices(methods, weights)[0]
        if method == "combined":
            if inv.invoice_date + timedelta(days=15) <= end:
                combined.setdefault(inv.supplier.gstin, []).append(p)
                continue
            method = "amount"
        day = inv.invoice_date + timedelta(days=rng.randint(3, 40))
        if day > end:  # paid after the statement ends; never overdue (40 < DUE_DAYS)
            p.outcome = "not_due"
            continue
        if method == "tds":
            rate = rng.choice(TDS_RATES_BP)
            tds = tds_paise(inv.taxable_total_paise, rate)
            if tds < 200:  # too small to tell apart from an exact payment
                method = "amount"
            else:
                p.tds_rate_bp = rate
                p.debits.append(
                    Debit(day, _narration(inv.supplier), refs(), inv.grand_total_paise - tds)
                )
        if method in ("reference", "amount"):
            reference = inv.invoice_no if method == "reference" else None
            p.debits.append(
                Debit(day, _narration(inv.supplier, reference), refs(), inv.grand_total_paise)
            )
        p.outcome = method

    # Combined payments: a supplier's invoices, consecutive by date, 2-4 at a time, paid by
    # one debit a few days after the latest. A group whose sum could be read as a single
    # payment of one of the supplier's invoices is paid one by one instead.
    for gstin in sorted(combined):
        group_pool = combined[gstin]
        i = 0
        while i < len(group_pool):
            size = rng.randint(2, 4)
            group = group_pool[i : i + size]
            i += size
            first, last = group[0].invoice.invoice_date, group[-1].invoice.invoice_date
            total = sum(p.invoice.grand_total_paise for p in group)
            day = last + timedelta(days=rng.randint(1, 10))
            if (
                len(group) < 2
                or (last - first).days > 30
                or day > end
                or _close(total, amounts_of[gstin])
            ):
                for p in group:
                    p.outcome = "amount"
                    pay = p.invoice.invoice_date + timedelta(days=rng.randint(3, 10))
                    p.debits.append(
                        Debit(
                            pay, _narration(p.invoice.supplier), refs(), p.invoice.grand_total_paise
                        )
                    )
                continue
            debit = Debit(day, _narration(group[0].invoice.supplier), refs(), total)
            for p in group:
                p.outcome = "combined"
                p.debits.append(debit)

    # Unexplained debits: a known supplier, an amount that pays none of its invoices.
    unexplained = []
    for _ in range(cfg.per_anomaly):
        supplier = rng.choice(suppliers)
        while True:
            amount = rng.randint(500, 200_000) * 100
            if not _close(amount, amounts_of.get(supplier.gstin, [])):
                break
        day = cfg.start + timedelta(days=rng.randrange(5, cfg.days))
        unexplained.append(Unexplained(Debit(day, _narration(supplier), refs(), amount), supplier))

    noise = list(_noise(rng, cfg.start, end, refs))
    paid = {id(d): d for p in payables for d in p.debits}
    out = sum(d.amount_paise for d in paid.values())
    out += sum(u.debit.amount_paise for u in unexplained) + sum(d.amount_paise for d in noise)
    return PaymentsDataset(
        seed=cfg.seed,
        as_of=end,
        payables=payables,
        unexplained=unexplained,
        noise=noise,
        opening_balance_paise=out + OPENING_HEADROOM_PAISE,
    )


def _noise(rng: random.Random, start: date, end: date, refs: _Refs):
    """Debits that are not supplier payments: no payable can match them, and none may be
    flagged. The last day always has a bank charge, so the statement ends on `end`."""
    day = start
    while day <= end:
        month = f"{day:%b}".upper()
        if day.day == 5:
            yield Debit(day, f"NEFT DR-SHREE TRADERS RENT {month}", refs(), 85_000_00)
        if day.day == 20:
            amount = rng.randint(50_000, 400_000) * 100
            yield Debit(
                day, f"GST CHALLAN {month} CPIN{rng.randrange(10**14):014d}", refs(), amount
            )
        if (day + timedelta(days=1)).month != day.month:
            yield Debit(day, f"NEFT DR-SALARY PAYOUT {month}", refs(), 6_40_000_00)
        if day == end or (day + timedelta(days=1)).month != day.month:
            yield Debit(day, "SMS ALERT CHARGES INCL GST", "", 1_770)
        day += timedelta(days=1)
