"""Generate a dataset: orders -> settlement lines -> batches -> bank, with injected anomalies.

Pipeline (each stage consumes the same `random.Random(seed)` in a fixed order, so the same
config always produces byte-identical files):
    make_orders -> make_settlement_lines -> inject_line_anomalies -> assign_batches
    -> inject_bank_anomalies -> make_bank_rows

Simplifications (documented in DOCUMENTATION.md section 12):
- one gateway ("DemoPG"), one bank account;
- `cycles_per_day` settlement batches per calendar day (default 1), split by the time of day
  of each transaction;
- settlement lag counts calendar days (no bank holidays);
- every batch produces exactly one bank row equal to its net: a credit normally, or a debit
  ("refund recovery") when refunds exceed payments, which happens at the end of the window
  after orders stop but refunds keep settling;
- except with `sweep_rate > 0`: some no-UTR credits become "sweeps" that pay 2-4 batches
  settled within 2 days as one credit with no UTR (`payouts.csv` says which).

The defaults (1 cycle, no sweeps) draw exactly the same random numbers as before these options
existed, so earlier datasets and fixtures reproduce byte for byte. Sweeps use their own random
stream for the same reason.
"""

import random
from collections import defaultdict
from collections.abc import Iterable
from dataclasses import dataclass, field
from datetime import date, datetime, time, timedelta
from itertools import groupby

from datagen.anomalies import (
    DEFAULT_RATES,
    Anomaly,
    OrphanCredit,
    inject_bank_anomalies,
    inject_line_anomalies,
)
from datagen.model import BankRow, Batch, Order, Payout, Refund, SettlementLine
from datagen.rules import (
    GATEWAY_DEBIT_NARRATION,
    GATEWAY_NARRATION,
    IST,
    METHOD_WEIGHTS,
    METHODS,
    SETTLEMENT_LAG_DAYS,
    expected_fee,
)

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
    anomaly_rates: dict[str, float] = field(default_factory=lambda: dict(DEFAULT_RATES))
    cycles_per_day: int = 1  # settlement batches per day
    sweep_rate: float = 0.0  # share of no-UTR credits that become multi-batch sweeps


MAX_CYCLES_PER_DAY = 24
SWEEP_WINDOW_DAYS = 2  # a sweep's batches settled at most this many days apart
SWEEP_MAX_BATCHES = 4


@dataclass(slots=True)
class Dataset:
    seed: int
    orders: list[Order]
    settlement_lines: list[SettlementLine]
    batches: list[Batch]
    bank_rows: list[BankRow]
    ground_truth: list[Anomaly]
    payouts: list[Payout] = field(default_factory=list)


def generate(config: Config) -> Dataset:
    if config.n_orders <= 0 or config.days <= 0:
        raise ValueError("n_orders and days must be positive")
    unknown = set(config.anomaly_rates) - set(DEFAULT_RATES)
    if unknown:
        raise ValueError(f"unknown anomaly types: {sorted(unknown)}")
    if not 1 <= config.cycles_per_day <= MAX_CYCLES_PER_DAY:
        raise ValueError(f"cycles_per_day must be between 1 and {MAX_CYCLES_PER_DAY}")
    if not 0.0 <= config.sweep_rate <= 1.0:
        raise ValueError("sweep_rate must be between 0 and 1")
    rates = {**{t: 0.0 for t in DEFAULT_RATES}, **config.anomaly_rates}

    rng = random.Random(config.seed)
    orders, refunds = make_orders(rng, config)
    lines = make_settlement_lines(orders, refunds)
    lines, truth = inject_line_anomalies(rng, orders, lines, rates)
    batches = assign_batches(rng, lines, config.cycles_per_day)
    mismatch, orphans, bank_truth = inject_bank_anomalies(
        rng, batches, rates, config.utr_missing_rate
    )
    bank_rows, batch_bank_row, payouts = make_bank_rows(rng, config, batches, mismatch, orphans)

    # Fill in references that only exist after batching and bank generation.
    settlement_of = {s.txn_id: s.settlement_id for s in lines}
    for anomaly in truth:
        anomaly.settlement_id = settlement_of.get(anomaly.txn_id, "")
    for anomaly in bank_truth:
        if anomaly.anomaly_type == "batch_mismatch":
            anomaly.bank_ref = batch_bank_row[anomaly.settlement_id].ref_no
    truth += bank_truth
    for i, anomaly in enumerate(truth, start=1):
        anomaly.anomaly_id = f"A-{i:06d}"

    return Dataset(config.seed, orders, lines, batches, bank_rows, truth, payouts)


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


def assign_batches(
    rng: random.Random, lines: list[SettlementLine], cycles_per_day: int = 1
) -> list[Batch]:
    """`cycles_per_day` payouts per settlement day. Expects `lines` sorted by settled_on.

    A line goes to the cycle its transaction time falls in (IST time of day split into equal
    slots), so batch k of a day holds that day's transactions from slot k. Cycles with no lines
    produce no batch, so suffixes can skip numbers. One UTR is drawn per batch, in order.
    """
    batches: list[Batch] = []
    for settled_on, group in groupby(lines, key=lambda line: line.settled_on):
        by_cycle: dict[int, list[SettlementLine]] = defaultdict(list)
        for line in group:
            by_cycle[_cycle_of(line.txn_at, cycles_per_day)].append(line)
        for cycle in sorted(by_cycle):
            settlement_id = f"setl_{settled_on:%Y%m%d}_{cycle + 1:02d}"
            utr = f"DPGN{settled_on:%y%m%d}{rng.randrange(1_000_000):06d}"  # 16 characters
            net = 0
            for line in by_cycle[cycle]:
                line.settlement_id = settlement_id
                line.settlement_utr = utr
                net += line.net_paise
            batches.append(Batch(settlement_id, utr, settled_on, net))
    return batches


def _cycle_of(txn_at: datetime, cycles_per_day: int) -> int:
    local = txn_at.astimezone(IST)
    seconds = local.hour * 3_600 + local.minute * 60 + local.second
    return seconds * cycles_per_day // 86_400


@dataclass(slots=True)
class _Entry:
    day: date
    narration: str
    ref_no: str
    debit: int
    credit: int
    settlement_ids: tuple[str, ...] = ()


def make_bank_rows(
    rng: random.Random,
    config: Config,
    batches: list[Batch],
    mismatch: dict[str, int] | None = None,
    orphans: Iterable[OrphanCredit] = (),
) -> tuple[list[BankRow], dict[str, BankRow], list[Payout]]:
    """Bank statement rows, the bank row of each settlement batch (by settlement_id), and the
    payout answer key (one entry per gateway bank row, in statement order)."""
    mismatch = mismatch or {}
    gateway: list[_Entry] = []
    for batch in batches:
        amount = batch.net_paise + mismatch.get(batch.settlement_id, 0)
        if amount == 0:
            continue  # nothing moves in the bank
        ref = "" if rng.random() < config.utr_missing_rate else batch.settlement_utr
        if amount > 0:
            entry = _Entry(batch.settled_on, GATEWAY_NARRATION, ref, 0, amount)
        else:
            entry = _Entry(batch.settled_on, GATEWAY_DEBIT_NARRATION, ref, -amount, 0)
        entry.settlement_ids = (batch.settlement_id,)
        gateway.append(entry)
    if config.sweep_rate > 0:
        sweep_rng = random.Random(f"sweeps-{config.seed}")
        gateway = _make_sweeps(sweep_rng, gateway, config.sweep_rate, set(mismatch))
    gateway += [_Entry(o.day, GATEWAY_NARRATION, o.ref_no, 0, o.amount_paise) for o in orphans]

    credits = [e for e in gateway if e.credit > 0]
    debits = list(_noise_debits(rng, config.start_date, credits))
    # Within a day, credits are listed before debits (stable sort keeps generation order).
    entries = sorted(gateway + debits, key=lambda e: (e.day, e.credit == 0))

    rows: list[BankRow] = []
    batch_row: dict[str, BankRow] = {}
    payouts: list[Payout] = []
    balance = config.opening_balance_paise
    for entry in entries:
        balance += entry.credit - entry.debit
        row = BankRow(
            txn_date=entry.day,
            value_date=entry.day,
            narration=entry.narration,
            ref_no=entry.ref_no,
            debit_paise=entry.debit,
            credit_paise=entry.credit,
            balance_paise=balance,
        )
        rows.append(row)
        for settlement_id in entry.settlement_ids:
            batch_row[settlement_id] = row
        if entry.narration in (GATEWAY_NARRATION, GATEWAY_DEBIT_NARRATION):
            amount = entry.credit - entry.debit
            payouts.append(Payout(entry.day, amount, entry.ref_no, entry.settlement_ids))
    return rows, batch_row, payouts


def _make_sweeps(
    rng: random.Random, gateway: list[_Entry], rate: float, mismatched: set[str]
) -> list[_Entry]:
    """Replace some single-batch credits with sweeps: one no-UTR credit paying 2-4 batches.

    Each sweep starts from a no-UTR credit and adds 1-3 more credits settled 0-2 days later,
    with or without a UTR (the sweep pays them all at once, so their UTRs never reach the
    bank). It is dated on its latest batch's day, so every batch it pays settled within
    SWEEP_WINDOW_DAYS before the credit. Mismatched batches are never swept, so each anomaly
    keeps one cause. The target is round(rate * no-UTR candidates); a start with no partner
    left in its window is skipped, so the count can fall short on tiny datasets.
    """
    eligible = [e for e in gateway if e.credit > 0 and e.settlement_ids[0] not in mismatched]
    starts = [e for e in eligible if e.ref_no == ""]
    target = round(rate * len(starts))
    order = starts[:]
    rng.shuffle(order)
    used: set[int] = set()  # id() of consumed entries
    sweeps: list[_Entry] = []
    window = timedelta(days=SWEEP_WINDOW_DAYS)
    for start in order:
        if len(sweeps) == target:
            break
        if id(start) in used:
            continue
        partners = [
            e
            for e in eligible
            if e is not start and id(e) not in used and start.day <= e.day <= start.day + window
        ]
        if not partners:
            continue
        extra = rng.randint(1, SWEEP_MAX_BATCHES - 1)
        members = [start, *rng.sample(partners, min(extra, len(partners)))]
        members.sort(key=lambda e: (e.day, e.settlement_ids))
        used.update(id(m) for m in members)
        sweeps.append(
            _Entry(
                day=members[-1].day,
                narration=GATEWAY_NARRATION,
                ref_no="",
                debit=0,
                credit=sum(m.credit for m in members),
                settlement_ids=tuple(m.settlement_ids[0] for m in members),
            )
        )
    return [e for e in gateway if id(e) not in used] + sweeps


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
