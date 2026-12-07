"""Generate a clean, internally consistent dataset: orders -> settlement lines -> batches -> bank.

All randomness comes from one `random.Random(seed)`, consumed in a fixed order, so the same
config always produces byte-identical files.

Simplifications (documented in DOCUMENTATION.md section 12):
- one gateway ("DemoPG"), one bank account, one settlement batch per calendar day;
- settlement lag counts calendar days (no bank holidays);
- every batch produces exactly one bank row equal to its net: a credit normally, or a debit
  ("refund recovery") when refunds exceed payments, which happens at the end of the window
  after orders stop but refunds keep settling.
"""

import random
from collections.abc import Iterable
from dataclasses import dataclass
from datetime import date, datetime, time, timedelta, timezone
from itertools import groupby

from datagen.model import BankRow, Batch, Order, Refund, SettlementLine
from datagen.money import div_round_half_up

IST = timezone(timedelta(hours=5, minutes=30))

METHODS = ("upi", "card", "netbanking", "wallet")
METHOD_WEIGHTS = (60, 25, 10, 5)
# Contracted merchant discount rate, in basis points (1 bps = 0.01%).
MDR_BPS = {"upi": 0, "card": 200, "netbanking": 190, "wallet": 180}
SETTLEMENT_LAG_DAYS = {"upi": 1, "card": 2, "netbanking": 2, "wallet": 2}
GST_ON_FEE_PERCENT = 18

GATEWAY_NARRATION = "NEFT CR-DEMOPG PAYMENTS PVT LTD"
GATEWAY_DEBIT_NARRATION = "NEFT DR-DEMOPG PAYMENTS REFUND RECOVERY"
VENDORS = (
    "NEFT DR-KAVYA PACKAGING",
    "NEFT DR-RAPIDSHIP LOGISTICS",
    "IMPS DR-OM PRINTERS",
    "NEFT DR-SUNRISE WAREHOUSING",
)


@dataclass(slots=True)
class Config:
    n_orders: int
    days: int
    seed: int = 42
    start_date: date = date(2026, 11, 1)
    refund_rate: float = 0.03
    utr_missing_rate: float = 0.10
    opening_balance_paise: int = 5_00_000_00  # Rs 5,00,000.00


@dataclass(slots=True)
class Dataset:
    orders: list[Order]
    settlement_lines: list[SettlementLine]
    batches: list[Batch]
    bank_rows: list[BankRow]


def expected_fee(gross_paise: int, method: str) -> tuple[int, int]:
    """Contracted (fee, gst_on_fee) in paise for a payment. The project's single rounding rule."""
    fee = div_round_half_up(gross_paise * MDR_BPS[method], 10_000)
    gst = div_round_half_up(fee * GST_ON_FEE_PERCENT, 100)
    return fee, gst


def generate(config: Config) -> Dataset:
    if config.n_orders <= 0 or config.days <= 0:
        raise ValueError("n_orders and days must be positive")
    rng = random.Random(config.seed)
    orders, refunds = make_orders(rng, config)
    lines = make_settlement_lines(orders, refunds)
    batches = assign_batches(rng, lines)
    bank_rows = make_bank_rows(rng, config, batches)
    return Dataset(orders, lines, batches, bank_rows)


def make_orders(rng: random.Random, config: Config) -> tuple[list[Order], list[Refund]]:
    window_start = datetime.combine(config.start_date, time(0), IST)
    # Sorted offsets, so order ids increase with creation time, as in a real store.
    offsets = sorted(rng.randrange(config.days * 86_400) for _ in range(config.n_orders))

    orders: list[Order] = []
    refunds: list[Refund] = []
    for i, offset in enumerate(offsets, start=1):
        created_at = window_start + timedelta(seconds=offset)
        amount = _draw_amount_paise(rng)
        method = rng.choices(METHODS, METHOD_WEIGHTS)[0]
        # Random prefix for realism, index suffix guarantees uniqueness.
        payment_id = f"pay_{rng.getrandbits(32):08x}{i:06x}"
        order = Order(
            order_id=f"ORD-{i:07d}",
            created_at=created_at,
            customer_ref=f"CUST-{rng.randrange(1, max(2, config.n_orders // 3)):06d}",
            amount_paise=amount,
            payment_method=method,
            payment_id=payment_id,
            status="paid",
            refunded_paise=0,
        )
        if rng.random() < config.refund_rate:
            refund_amount = amount if rng.random() < 0.4 else _partial_refund(rng, amount)
            order.status = "refunded" if refund_amount == amount else "partially_refunded"
            order.refunded_paise = refund_amount
            refunds.append(
                Refund(
                    txn_id=f"rfnd_{rng.getrandbits(32):08x}{i:06x}",
                    payment_id=payment_id,
                    order_id=order.order_id,
                    method=method,
                    amount_paise=refund_amount,
                    refunded_at=created_at + timedelta(seconds=rng.randint(3_600, 5 * 86_400)),
                )
            )
        orders.append(order)
    return orders, refunds


def _draw_amount_paise(rng: random.Random) -> int:
    """Order value in whole rupees, log-normal around Rs 800, clipped to Rs 49..50,000.

    The float here only picks a random size; it is converted to integer paise immediately.
    """
    rupees = int(rng.lognormvariate(6.7, 0.9))
    return max(49, min(50_000, rupees)) * 100


def _partial_refund(rng: random.Random, amount_paise: int) -> int:
    """10-90% of the order, floored to whole rupees, always > 0 and < the order amount."""
    refund = (amount_paise * rng.randint(10, 90) // 100) // 100 * 100
    return max(100, min(refund, amount_paise - 100))


def make_settlement_lines(orders: list[Order], refunds: list[Refund]) -> list[SettlementLine]:
    lines: list[SettlementLine] = []
    payment_settled_on: dict[str, date] = {}
    for order in orders:
        settled_on = order.created_at.date() + timedelta(
            days=SETTLEMENT_LAG_DAYS[order.payment_method]
        )
        payment_settled_on[order.payment_id] = settled_on
        fee, gst = expected_fee(order.amount_paise, order.payment_method)
        lines.append(
            SettlementLine(
                settlement_id="",  # filled in by assign_batches
                settlement_utr="",
                settled_on=settled_on,
                txn_type="payment",
                txn_id=order.payment_id,
                payment_id=order.payment_id,
                order_ref=order.order_id,
                txn_at=order.created_at,
                method=order.payment_method,
                gross_paise=order.amount_paise,
                fee_paise=fee,
                gst_paise=gst,
                net_paise=order.amount_paise - fee - gst,
            )
        )
    for refund in refunds:
        # Refunds are deducted from the next payout, never one before the payment settled.
        settled_on = max(
            refund.refunded_at.date() + timedelta(days=1),
            payment_settled_on[refund.payment_id],
        )
        lines.append(
            SettlementLine(
                settlement_id="",
                settlement_utr="",
                settled_on=settled_on,
                txn_type="refund",
                txn_id=refund.txn_id,
                payment_id=refund.payment_id,
                order_ref=refund.order_id,
                txn_at=refund.refunded_at,
                method=refund.method,
                gross_paise=-refund.amount_paise,
                fee_paise=0,  # the gateway keeps its fee on refunded payments
                gst_paise=0,
                net_paise=-refund.amount_paise,
            )
        )
    lines.sort(key=lambda line: (line.settled_on, line.txn_at, line.txn_id))
    return lines


def assign_batches(rng: random.Random, lines: list[SettlementLine]) -> list[Batch]:
    """One payout per settlement day. Expects `lines` sorted by settled_on."""
    batches: list[Batch] = []
    for settled_on, group in groupby(lines, key=lambda line: line.settled_on):
        settlement_id = f"setl_{settled_on:%Y%m%d}_01"
        utr = f"DPGN{settled_on:%y%m%d}{rng.randrange(1_000_000):06d}"  # 16 characters
        net = 0
        for line in group:
            line.settlement_id = settlement_id
            line.settlement_utr = utr
            net += line.net_paise
        batches.append(Batch(settlement_id, utr, settled_on, net))
    return batches


def make_bank_rows(rng: random.Random, config: Config, batches: list[Batch]) -> list[BankRow]:
    gateway: list[_Entry] = []
    for batch in batches:
        if batch.net_paise == 0:
            continue  # nothing moves in the bank
        ref = "" if rng.random() < config.utr_missing_rate else batch.settlement_utr
        if batch.net_paise > 0:
            gateway.append(_Entry(batch.settled_on, GATEWAY_NARRATION, ref, 0, batch.net_paise))
        else:
            gateway.append(
                _Entry(batch.settled_on, GATEWAY_DEBIT_NARRATION, ref, -batch.net_paise, 0)
            )
    credits = [e for e in gateway if e.credit > 0]
    debits = list(_noise_debits(rng, config.start_date, credits))
    # Within a day, credits are listed before debits (stable sort keeps generation order).
    entries = sorted(gateway + debits, key=lambda e: (e.day, e.credit == 0))

    rows: list[BankRow] = []
    balance = config.opening_balance_paise
    for entry in entries:
        balance += entry.credit - entry.debit
        rows.append(
            BankRow(
                txn_date=entry.day,
                value_date=entry.day,
                narration=entry.narration,
                ref_no=entry.ref_no,
                debit_paise=entry.debit,
                credit_paise=entry.credit,
                balance_paise=balance,
            )
        )
    return rows


@dataclass(slots=True)
class _Entry:
    day: date
    narration: str
    ref_no: str
    debit: int
    credit: int


def _noise_debits(rng: random.Random, start: date, credits: list[_Entry]) -> Iterable[_Entry]:
    """Rent, payroll and vendor payments, sized relative to the average daily credit so the
    balance stays plausible at any dataset size."""
    if not credits:
        return
    end = max(c.day for c in credits)
    avg_daily = sum(c.credit for c in credits) // len(credits)

    def whole_rupees(paise: int) -> int:
        return max(100, paise // 100 * 100)

    day = start
    while day <= end:
        month = f"{day:%b}".upper()
        if day.day == 5:
            yield _Entry(
                day,
                f"NEFT DR-SHREE TRADERS RENT {month}",
                _neft_ref(rng),
                debit=whole_rupees(avg_daily // 2),
                credit=0,
            )
        if (day + timedelta(days=1)).month != day.month:  # last day of the month
            yield _Entry(
                day,
                f"NEFT DR-SALARY PAYOUT {month}",
                _neft_ref(rng),
                debit=whole_rupees(avg_daily * 3),
                credit=0,
            )
        if rng.random() < 0.3:
            yield _Entry(
                day,
                rng.choice(VENDORS),
                _neft_ref(rng),
                debit=whole_rupees(avg_daily * rng.randint(5, 40) // 100),
                credit=0,
            )
        day += timedelta(days=1)


def _neft_ref(rng: random.Random) -> str:
    return f"N{rng.randrange(10**15):015d}"
