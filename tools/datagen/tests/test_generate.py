"""Invariants of a clean dataset (no anomalies), determinism, and the CLI."""

import csv
import hashlib
from collections import Counter, defaultdict
from pathlib import Path

import pytest

from datagen.anomalies import NO_ANOMALIES
from datagen.cli import main
from datagen.generate import Config, Dataset, generate
from datagen.rules import (
    GATEWAY_DEBIT_NARRATION,
    GATEWAY_NARRATION,
    SETTLEMENT_LAG_DAYS,
    expected_fee,
)
from datagen.writer import BANK_HEADER, ORDERS_HEADER, SETTLEMENTS_HEADER, write_dataset


@pytest.fixture(scope="module")
def clean() -> Dataset:
    return generate(
        Config(n_orders=3_000, days=10, seed=7, refund_rate=0.05, anomaly_rates=NO_ANOMALIES)
    )


def test_every_order_has_exactly_one_payment_line(clean: Dataset) -> None:
    payments = Counter(s.payment_id for s in clean.settlement_lines if s.txn_type == "payment")
    assert set(payments) == {o.payment_id for o in clean.orders}
    assert set(payments.values()) == {1}


def test_payment_lines_carry_the_order_amount(clean: Dataset) -> None:
    by_payment = {s.payment_id: s for s in clean.settlement_lines if s.txn_type == "payment"}
    for order in clean.orders:
        line = by_payment[order.payment_id]
        assert line.gross_paise == order.amount_paise
        assert line.order_ref == order.order_id


def test_refund_lines_match_order_refunds(clean: Dataset) -> None:
    refunded: dict[str, int] = defaultdict(int)
    for s in clean.settlement_lines:
        if s.txn_type == "refund":
            assert s.gross_paise < 0 and s.fee_paise == 0 and s.gst_paise == 0
            refunded[s.payment_id] += -s.gross_paise
    assert refunded, "fixture should contain refunds"
    for order in clean.orders:
        assert refunded.get(order.payment_id, 0) == order.refunded_paise
        expected_status = {
            0: "paid",
            order.amount_paise: "refunded",
        }.get(order.refunded_paise, "partially_refunded")
        assert order.status == expected_status


def test_fees_follow_contracted_mdr(clean: Dataset) -> None:
    for s in clean.settlement_lines:
        if s.txn_type == "payment":
            assert (s.fee_paise, s.gst_paise) == expected_fee(s.gross_paise, s.method)


def test_net_is_gross_minus_fee_minus_gst(clean: Dataset) -> None:
    for s in clean.settlement_lines:
        assert s.net_paise == s.gross_paise - s.fee_paise - s.gst_paise


def test_payments_settle_on_contracted_lag(clean: Dataset) -> None:
    for s in clean.settlement_lines:
        if s.txn_type == "payment":
            assert (s.settled_on - s.txn_at.date()).days == SETTLEMENT_LAG_DAYS[s.method]


def test_refunds_never_settle_before_their_payment(clean: Dataset) -> None:
    payment_day = {
        s.payment_id: s.settled_on for s in clean.settlement_lines if s.txn_type == "payment"
    }
    for s in clean.settlement_lines:
        if s.txn_type == "refund":
            assert s.settled_on >= payment_day[s.payment_id]


def test_each_batch_has_one_bank_row_equal_to_its_net(clean: Dataset) -> None:
    line_net: dict[str, int] = defaultdict(int)
    for s in clean.settlement_lines:
        line_net[s.settlement_id] += s.net_paise
    gateway_rows = [
        b for b in clean.bank_rows if b.narration in (GATEWAY_NARRATION, GATEWAY_DEBIT_NARRATION)
    ]
    by_day = {b.value_date: b for b in gateway_rows}
    assert len(by_day) == len(gateway_rows), "one gateway bank row per settlement day"
    for batch in clean.batches:
        assert batch.net_paise == line_net[batch.settlement_id]
        row = by_day[batch.settled_on]
        assert row.credit_paise - row.debit_paise == batch.net_paise
        assert row.ref_no in ("", batch.settlement_utr)
    assert len(gateway_rows) == len(clean.batches)


def test_window_tail_has_refund_only_batches_recovered_by_debit(clean: Dataset) -> None:
    # After orders stop, refunds still settle: those batches are negative and become debits.
    negative = [b for b in clean.batches if b.net_paise < 0]
    assert negative, "fixture should end with refund-only batches"
    debits = {b.value_date for b in clean.bank_rows if b.narration == GATEWAY_DEBIT_NARRATION}
    assert {b.settled_on for b in negative} == debits


def test_running_balance_is_consistent(clean: Dataset) -> None:
    balance = Config(n_orders=1, days=1).opening_balance_paise
    for row in clean.bank_rows:
        assert (row.debit_paise == 0) != (row.credit_paise == 0), "exactly one side set"
        balance += row.credit_paise - row.debit_paise
        assert row.balance_paise == balance


def test_bank_has_noise_debits(clean: Dataset) -> None:
    assert any(row.debit_paise > 0 for row in clean.bank_rows)


@pytest.mark.parametrize(("rate", "expect_blank"), [(0.0, False), (1.0, True)])
def test_utr_missing_rate_extremes(rate: float, expect_blank: bool) -> None:
    ds = generate(Config(n_orders=200, days=5, utr_missing_rate=rate, anomaly_rates=NO_ANOMALIES))
    refs = [b.ref_no for b in ds.bank_rows if b.narration == GATEWAY_NARRATION]
    assert refs and all((ref == "") == expect_blank for ref in refs)


def _hashes(directory: Path) -> dict[str, str]:
    return {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in directory.glob("*.csv")}


def test_same_seed_gives_identical_files(tmp_path: Path) -> None:
    # Default anomaly rates and malformed rows included: all five files must be reproducible.
    config = Config(n_orders=2_000, days=4, seed=99)
    write_dataset(generate(config), tmp_path / "a", malformed_rate=0.01)
    write_dataset(generate(config), tmp_path / "b", malformed_rate=0.01)
    hashes = _hashes(tmp_path / "a")
    assert len(hashes) == 5
    assert hashes == _hashes(tmp_path / "b")

    other = Config(n_orders=2_000, days=4, seed=100)
    write_dataset(generate(other), tmp_path / "c", malformed_rate=0.01)
    assert hashes != _hashes(tmp_path / "c")


def test_cli_writes_three_files_with_expected_headers(tmp_path: Path) -> None:
    assert main(["--orders", "50", "--days", "3", "--seed", "1", "--out", str(tmp_path)]) == 0
    for name, header in [
        ("orders.csv", ORDERS_HEADER),
        ("settlements.csv", SETTLEMENTS_HEADER),
        ("bank.csv", BANK_HEADER),
    ]:
        with (tmp_path / name).open(newline="", encoding="utf-8") as f:
            rows = list(csv.reader(f))
        assert tuple(rows[0]) == header
        assert len(rows) > 1
    with (tmp_path / "orders.csv").open(newline="", encoding="utf-8") as f:
        assert len(list(csv.DictReader(f))) == 50
