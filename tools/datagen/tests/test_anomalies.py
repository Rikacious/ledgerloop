"""Every injected anomaly is real and labelled, and nothing unlabelled is anomalous."""

import csv
from collections import Counter, defaultdict
from datetime import date
from pathlib import Path

import pytest

from datagen.anomalies import ANOMALY_TYPES, DEFAULT_RATES
from datagen.generate import Config, Dataset, generate
from datagen.money import parse_rupees
from datagen.rules import (
    GATEWAY_DEBIT_NARRATION,
    GATEWAY_NARRATION,
    MAX_SETTLEMENT_LAG_DAYS,
    SETTLEMENT_LAG_DAYS,
    expected_fee,
)
from datagen.writer import GROUND_TRUTH_HEADER, write_dataset

N_ORDERS = 20_000
DAYS = 20


@pytest.fixture(scope="module")
def ds() -> Dataset:
    return generate(Config(n_orders=N_ORDERS, days=DAYS, seed=11, refund_rate=0.05))


def _of_type(ds: Dataset, anomaly_type: str):
    return [a for a in ds.ground_truth if a.anomaly_type == anomaly_type]


def test_every_type_is_injected(ds: Dataset) -> None:
    counts = Counter(a.anomaly_type for a in ds.ground_truth)
    assert set(counts) == set(ANOMALY_TYPES)


def test_payment_level_counts_are_exact(ds: Dataset) -> None:
    unrefunded = sum(1 for o in ds.orders if o.refunded_paise == 0)
    refunded = len(ds.orders) - unrefunded
    for name in ("missing_settlement", "delayed_settlement", "partial_payment"):
        assert len(_of_type(ds, name)) == round(DEFAULT_RATES[name] * unrefunded)
    assert len(_of_type(ds, "duplicate_refund")) == round(
        DEFAULT_RATES["duplicate_refund"] * refunded
    )


def test_each_entity_has_at_most_one_anomaly(ds: Dataset) -> None:
    payments = Counter(a.payment_id for a in ds.ground_truth if a.payment_id)
    assert set(payments.values()) == {1}
    batches = Counter(a.settlement_id for a in _of_type(ds, "batch_mismatch"))
    assert set(batches.values()) == {1}


def test_anomaly_ids_are_sequential_and_unique(ds: Dataset) -> None:
    ids = [a.anomaly_id for a in ds.ground_truth]
    assert ids == [f"A-{i:06d}" for i in range(1, len(ids) + 1)]


def test_missing_settlements_have_no_payment_line(ds: Dataset) -> None:
    settled = {s.payment_id for s in ds.settlement_lines if s.txn_type == "payment"}
    amount = {o.payment_id: o.amount_paise for o in ds.orders}
    for a in _of_type(ds, "missing_settlement"):
        assert a.payment_id not in settled
        assert a.delta_paise == amount[a.payment_id]
        assert a.settlement_id == ""
    labelled = {a.payment_id for a in _of_type(ds, "missing_settlement")}
    assert {o.payment_id for o in ds.orders} - settled == labelled


def test_excess_fees_match_delta_and_nothing_else_is_overcharged(ds: Dataset) -> None:
    labelled = {a.txn_id: a for a in _of_type(ds, "excess_fee")}
    for s in ds.settlement_lines:
        if s.txn_type != "payment":
            continue
        exp_fee, exp_gst = expected_fee(s.gross_paise, s.method)
        overcharge = (s.fee_paise + s.gst_paise) - (exp_fee + exp_gst)
        if s.txn_id in labelled:
            assert overcharge == labelled[s.txn_id].delta_paise > 0
            assert s.method != "upi"
        else:
            assert overcharge == 0, f"unlabelled fee anomaly on {s.txn_id}"


def test_delayed_settlements_exceed_t_plus_3_and_nothing_else_does(ds: Dataset) -> None:
    labelled = {a.txn_id for a in _of_type(ds, "delayed_settlement")}
    for s in ds.settlement_lines:
        if s.txn_type != "payment":
            continue
        lag = (s.settled_on - s.txn_at.date()).days
        if s.txn_id in labelled:
            assert lag > MAX_SETTLEMENT_LAG_DAYS
        else:
            assert lag == SETTLEMENT_LAG_DAYS[s.method]


def test_partial_payments_settle_less_than_the_order(ds: Dataset) -> None:
    amount = {o.payment_id: o.amount_paise for o in ds.orders}
    labelled = {a.payment_id: a for a in _of_type(ds, "partial_payment")}
    for s in ds.settlement_lines:
        if s.txn_type != "payment":
            continue
        shortfall = amount[s.payment_id] - s.gross_paise
        if s.payment_id in labelled:
            assert shortfall == labelled[s.payment_id].delta_paise > 0
            assert (s.fee_paise, s.gst_paise) == expected_fee(s.gross_paise, s.method)
        else:
            assert shortfall == 0


def test_duplicate_refunds_double_the_refunded_amount(ds: Dataset) -> None:
    refunded: dict[str, int] = defaultdict(int)
    for s in ds.settlement_lines:
        if s.txn_type == "refund":
            refunded[s.payment_id] += -s.gross_paise
    labelled = {a.payment_id: a for a in _of_type(ds, "duplicate_refund")}
    for o in ds.orders:
        if o.payment_id in labelled:
            assert refunded[o.payment_id] == 2 * o.refunded_paise
            assert labelled[o.payment_id].delta_paise == o.refunded_paise
        else:
            assert refunded.get(o.payment_id, 0) == o.refunded_paise
    txn_ids = [s.txn_id for s in ds.settlement_lines]
    assert len(txn_ids) == len(set(txn_ids)), "duplicate refunds get new txn ids"


def _gateway_rows(ds: Dataset):
    return [b for b in ds.bank_rows if b.narration in (GATEWAY_NARRATION, GATEWAY_DEBIT_NARRATION)]


def test_batch_mismatches_and_clean_batches(ds: Dataset) -> None:
    labelled = {a.settlement_id: a for a in _of_type(ds, "batch_mismatch")}
    rows_by_day: dict[date, list] = defaultdict(list)
    for row in _gateway_rows(ds):
        rows_by_day[row.value_date].append(row)
    for batch in ds.batches:
        movements = [r.credit_paise - r.debit_paise for r in rows_by_day[batch.settled_on]]
        if batch.settlement_id in labelled:
            a = labelled[batch.settlement_id]
            assert batch.net_paise not in movements
            assert any(abs(m - batch.net_paise) == a.delta_paise for m in movements)
        else:
            assert batch.net_paise in movements


def test_orphan_credits_exist_and_have_no_batch(ds: Dataset) -> None:
    batch_utrs = {b.settlement_utr for b in ds.batches}
    for a in _of_type(ds, "orphan_bank_credit"):
        assert a.bank_ref == "" or a.bank_ref not in batch_utrs
        candidates = [
            r
            for r in _gateway_rows(ds)
            if r.value_date == a.bank_date and r.credit_paise == a.delta_paise
        ]
        assert candidates, f"orphan {a.anomaly_id} not found in bank rows"
    # Gateway rows = one per batch + one per orphan.
    assert len(_gateway_rows(ds)) == len(ds.batches) + len(_of_type(ds, "orphan_bank_credit"))


def test_running_balance_still_consistent(ds: Dataset) -> None:
    balance = Config(n_orders=1, days=1).opening_balance_paise
    for row in ds.bank_rows:
        balance += row.credit_paise - row.debit_paise
        assert row.balance_paise == balance


def test_ground_truth_file(tmp_path: Path, ds: Dataset) -> None:
    write_dataset(ds, tmp_path)
    with (tmp_path / "ground_truth.csv").open(newline="", encoding="utf-8") as f:
        rows = list(csv.DictReader(f))
    assert tuple(rows[0].keys()) == GROUND_TRUTH_HEADER
    assert len(rows) == len(ds.ground_truth)
    assert all(int(r["delta_paise"]) >= 0 for r in rows)


def _is_valid(file_name: str, fields: list[str], width: int) -> bool:
    """A strict mini-validator: the right width, a parseable date and amount."""
    if len(fields) != width:
        return False
    try:
        if file_name == "orders.csv":
            date.fromisoformat(fields[1][:10])
            parse_rupees(fields[3])
        elif file_name == "settlements.csv":
            date.fromisoformat(fields[2])
            parse_rupees(fields[9])
        else:
            day, month, year = fields[1].split("/")
            date(int(year), int(month), int(day))
            parse_rupees(fields[4] or fields[5])
    except ValueError:
        return False
    return True


def test_malformed_rows_are_listed_and_everything_else_is_valid(tmp_path: Path) -> None:
    small = generate(Config(n_orders=3_000, days=5, seed=3))
    write_dataset(small, tmp_path, malformed_rate=0.01)
    with (tmp_path / "malformed.csv").open(newline="", encoding="utf-8") as f:
        listed = {(r["file"], int(r["line_no"])) for r in csv.DictReader(f)}
    assert listed

    for name in ("orders.csv", "settlements.csv", "bank.csv"):
        with (tmp_path / name).open(newline="", encoding="utf-8") as f:
            rows = list(csv.reader(f))
        width = len(rows[0])
        data_rows = len(rows) - 1
        bad = {i for i, r in enumerate(rows[1:], start=2) if not _is_valid(name, r, width)}
        assert bad == {line for (file, line) in listed if file == name}
        # round(rate * clean rows) corrupted copies were added.
        assert len(bad) == round(0.01 * (data_rows - len(bad)))
