"""Anomaly injection and ground truth.

Each anomaly type has a rate: the share of its *eligible population* that gets the anomaly.
The count is exact (round(rate * population)), not a coin flip per entity, so tests and
the eval can rely on it. Each entity receives at most one anomaly, so every exception the
matcher raises maps to exactly one cause in ground_truth.csv.

Populations:
- missing_settlement, delayed_settlement, partial_payment: orders without refunds
- excess_fee: orders without refunds, paid by a method with a non-zero MDR
- duplicate_refund: refunded orders
- batch_mismatch: batches with a positive net
- orphan_bank_credit: the number of batches (one extra credit per chosen slot)
"""

import random
from collections import defaultdict
from dataclasses import dataclass, replace
from datetime import date, timedelta

from datagen.model import Batch, Order, SettlementLine
from datagen.money import format_rupees
from datagen.rules import MDR_BPS, SETTLEMENT_LAG_DAYS, expected_fee, fee_for

ANOMALY_TYPES = (
    "missing_settlement",
    "excess_fee",
    "duplicate_refund",
    "delayed_settlement",
    "orphan_bank_credit",
    "batch_mismatch",
    "partial_payment",
)
# Payment-level types use ~0.5%. Batch-level populations are small (one batch per day),
# so their rates are higher to produce a few instances per month of data.
DEFAULT_RATES = {
    "missing_settlement": 0.005,
    "excess_fee": 0.005,
    "duplicate_refund": 0.02,
    "delayed_settlement": 0.005,
    "orphan_bank_credit": 0.10,
    "batch_mismatch": 0.10,
    "partial_payment": 0.005,
}
NO_ANOMALIES = dict.fromkeys(ANOMALY_TYPES, 0.0)


@dataclass(slots=True)
class Anomaly:
    anomaly_type: str
    delta_paise: int  # business impact, always >= 0; direction is in `detail`
    detail: str
    order_id: str = ""
    payment_id: str = ""
    txn_id: str = ""
    settlement_id: str = ""
    bank_ref: str = ""
    bank_date: date | None = None
    anomaly_id: str = ""


@dataclass(slots=True)
class OrphanCredit:
    day: date
    ref_no: str
    amount_paise: int


def _count(rate: float, population: int) -> int:
    return round(rate * population)


def inject_line_anomalies(
    rng: random.Random,
    orders: list[Order],
    lines: list[SettlementLine],
    rates: dict[str, float],
) -> tuple[list[SettlementLine], list[Anomaly]]:
    """Apply settlement-line anomalies. Returns the new (sorted) lines and their ground truth."""
    payment_line = {s.txn_id: s for s in lines if s.txn_type == "payment"}
    refund_lines: dict[str, list[SettlementLine]] = defaultdict(list)
    for s in lines:
        if s.txn_type == "refund":
            refund_lines[s.payment_id].append(s)
    txn_ids = {s.txn_id for s in lines}

    candidates = [o for o in orders if o.refunded_paise == 0]
    rng.shuffle(candidates)
    used: set[str] = set()

    def pick(n: int, eligible=lambda o: True) -> list[Order]:
        chosen: list[Order] = []
        for o in candidates:
            if len(chosen) == n:
                break
            if o.payment_id not in used and eligible(o):
                chosen.append(o)
                used.add(o.payment_id)
        return chosen

    truth: list[Anomaly] = []
    removed: set[str] = set()

    for o in pick(_count(rates["missing_settlement"], len(candidates))):
        removed.add(o.payment_id)
        truth.append(
            Anomaly(
                "missing_settlement",
                o.amount_paise,
                "paid order never settled by the gateway",
                order_id=o.order_id,
                payment_id=o.payment_id,
                txn_id=o.payment_id,
            )
        )

    def has_mdr(o: Order) -> bool:
        return MDR_BPS[o.payment_method] > 0

    with_mdr = sum(1 for o in candidates if has_mdr(o))
    for o in pick(_count(rates["excess_fee"], with_mdr), has_mdr):
        line = payment_line[o.payment_id]
        charged_bps = MDR_BPS[line.method] + rng.randint(50, 150)
        fee, gst = fee_for(line.gross_paise, charged_bps)
        exp_fee, exp_gst = expected_fee(line.gross_paise, line.method)
        line.fee_paise, line.gst_paise = fee, gst
        line.net_paise = line.gross_paise - fee - gst
        truth.append(
            Anomaly(
                "excess_fee",
                (fee + gst) - (exp_fee + exp_gst),
                f"charged {charged_bps} bps, contracted {MDR_BPS[line.method]} bps",
                order_id=o.order_id,
                payment_id=o.payment_id,
                txn_id=o.payment_id,
            )
        )

    for o in pick(_count(rates["delayed_settlement"], len(candidates))):
        line = payment_line[o.payment_id]
        lag = rng.randint(4, 7)
        line.settled_on = line.txn_at.date() + timedelta(days=lag)
        truth.append(
            Anomaly(
                "delayed_settlement",
                0,
                f"settled T+{lag}, contracted T+{SETTLEMENT_LAG_DAYS[line.method]}",
                order_id=o.order_id,
                payment_id=o.payment_id,
                txn_id=o.payment_id,
            )
        )

    for o in pick(_count(rates["partial_payment"], len(candidates))):
        line = payment_line[o.payment_id]
        shortfall = (o.amount_paise * rng.randint(10, 50) // 100) // 100 * 100
        shortfall = max(100, min(shortfall, o.amount_paise - 100))
        gross = o.amount_paise - shortfall
        fee, gst = expected_fee(gross, line.method)
        line.gross_paise, line.fee_paise, line.gst_paise = gross, fee, gst
        line.net_paise = gross - fee - gst
        truth.append(
            Anomaly(
                "partial_payment",
                shortfall,
                f"settled {format_rupees(gross)} of order {format_rupees(o.amount_paise)}",
                order_id=o.order_id,
                payment_id=o.payment_id,
                txn_id=o.payment_id,
            )
        )

    refunded = [o for o in orders if o.refunded_paise > 0]
    rng.shuffle(refunded)
    duplicates: list[SettlementLine] = []
    for o in refunded[: _count(rates["duplicate_refund"], len(refunded))]:
        original = refund_lines[o.payment_id][0]
        dup_id = original.txn_id
        while dup_id in txn_ids:
            dup_id = f"rfnd_{rng.getrandbits(48):012x}"
        txn_ids.add(dup_id)
        duplicates.append(
            replace(
                original,
                txn_id=dup_id,
                settled_on=original.settled_on + timedelta(days=rng.randint(0, 2)),
                txn_at=original.txn_at + timedelta(seconds=rng.randint(60, 86_400)),
            )
        )
        truth.append(
            Anomaly(
                "duplicate_refund",
                o.refunded_paise,
                f"refund {original.txn_id} processed a second time as {dup_id}",
                order_id=o.order_id,
                payment_id=o.payment_id,
                txn_id=dup_id,
            )
        )

    new_lines = [s for s in lines if s.txn_id not in removed] + duplicates
    new_lines.sort(key=lambda s: (s.settled_on, s.txn_at, s.txn_id))
    return new_lines, truth


def inject_bank_anomalies(
    rng: random.Random,
    batches: list[Batch],
    rates: dict[str, float],
    utr_missing_rate: float,
) -> tuple[dict[str, int], list[OrphanCredit], list[Anomaly]]:
    """Choose batch mismatches and orphan credits.

    Returns (settlement_id -> signed difference added to the bank credit, orphan credits,
    ground truth). bank_ref of mismatches is filled in once bank rows exist.
    """
    truth: list[Anomaly] = []
    positive = [b for b in batches if b.net_paise > 0]

    mismatch: dict[str, int] = {}
    shuffled = positive[:]
    rng.shuffle(shuffled)
    for b in shuffled[: _count(rates["batch_mismatch"], len(positive))]:
        # Up to 1% of the batch, at least Rs 1; never makes the credit non-positive.
        magnitude = rng.randint(100, max(100, b.net_paise // 100))
        diff = magnitude if rng.random() < 0.5 else -magnitude
        mismatch[b.settlement_id] = diff
        truth.append(
            Anomaly(
                "batch_mismatch",
                magnitude,
                f"bank {'over' if diff > 0 else 'under'}-credited: "
                f"{format_rupees(b.net_paise + diff)} for batch net {format_rupees(b.net_paise)}",
                settlement_id=b.settlement_id,
                bank_date=b.settled_on,
            )
        )

    orphans: list[OrphanCredit] = []
    if positive:
        used_utrs = {b.settlement_utr for b in batches}
        avg_net = sum(b.net_paise for b in positive) // len(positive)
        for _ in range(_count(rates["orphan_bank_credit"], len(batches))):
            day = rng.choice(positive).settled_on
            amount = rng.randint(max(100, avg_net // 10), max(100, avg_net)) // 100 * 100
            ref = ""
            if rng.random() >= utr_missing_rate:
                ref = f"DPGN{day:%y%m%d}{rng.randrange(1_000_000):06d}"
                while ref in used_utrs:
                    ref = f"DPGN{day:%y%m%d}{rng.randrange(1_000_000):06d}"
                used_utrs.add(ref)
            orphans.append(OrphanCredit(day, ref, amount))
            truth.append(
                Anomaly(
                    "orphan_bank_credit",
                    amount,
                    "gateway-style credit with no settlement batch behind it",
                    bank_ref=ref,
                    bank_date=day,
                )
            )
    return mismatch, orphans, truth
