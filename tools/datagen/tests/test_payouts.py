"""Payout cycles, sweeps and the payouts.csv answer key (Week 3)."""

import hashlib
from collections import Counter, defaultdict
from datetime import timedelta
from pathlib import Path

import pytest

from datagen.generate import Config, Dataset, _cycle_of, generate
from datagen.rules import GATEWAY_DEBIT_NARRATION, GATEWAY_NARRATION
from datagen.writer import write_dataset

FIXTURE_DIR = Path(__file__).resolve().parents[3] / "services/recon-engine/tests/fixtures/small"
SWEEP_RATE = 0.3


def _config(**overrides: object) -> Config:
    base = {"n_orders": 6_000, "days": 40, "seed": 5, "utr_missing_rate": 0.3}
    return Config(**{**base, **overrides})  # type: ignore[arg-type]


@pytest.fixture(scope="module")
def plain() -> Dataset:
    return generate(_config(cycles_per_day=3))


@pytest.fixture(scope="module")
def swept() -> Dataset:
    return generate(_config(cycles_per_day=3, sweep_rate=SWEEP_RATE))


def _mismatched(ds: Dataset) -> set[str]:
    return {a.settlement_id for a in ds.ground_truth if a.anomaly_type == "batch_mismatch"}


def test_defaults_reproduce_the_week1_fixture_byte_for_byte(tmp_path: Path) -> None:
    # The fixture was made with: --orders 600 --days 30 --seed 7 --malformed-rate 0.03
    write_dataset(generate(Config(n_orders=600, days=30, seed=7)), tmp_path, malformed_rate=0.03)
    names = sorted(p.name for p in FIXTURE_DIR.glob("*.csv"))
    assert len(names) == 5
    for name in names:
        assert (tmp_path / name).read_bytes() == (FIXTURE_DIR / name).read_bytes(), name


def test_cycles_split_each_day_by_time_of_day(plain: Dataset) -> None:
    per_day = Counter(b.settled_on for b in plain.batches)
    assert max(per_day.values()) == 3
    assert len(plain.batches) > 2 * len(per_day)
    for line in plain.settlement_lines:
        slot = int(line.settlement_id.rsplit("_", 1)[1]) - 1
        assert slot == _cycle_of(line.txn_at, 3)
        assert line.settlement_id.startswith(f"setl_{line.settled_on:%Y%m%d}_")
    assert len({b.settlement_utr for b in plain.batches}) == len(plain.batches)


def test_batch_net_is_the_sum_of_its_lines(plain: Dataset) -> None:
    net: dict[str, int] = defaultdict(int)
    for line in plain.settlement_lines:
        net[line.settlement_id] += line.net_paise
    assert {b.settlement_id: b.net_paise for b in plain.batches} == dict(net)


@pytest.mark.parametrize("name", ["plain", "swept"])
def test_every_batch_is_paid_by_exactly_one_payout(
    name: str, request: pytest.FixtureRequest
) -> None:
    ds: Dataset = request.getfixturevalue(name)
    paid = Counter(sid for p in ds.payouts for sid in p.settlement_ids)
    nonzero = {b.settlement_id for b in ds.batches if b.net_paise != 0}
    assert set(paid) == nonzero
    assert set(paid.values()) == {1}


@pytest.mark.parametrize("name", ["plain", "swept"])
def test_payout_amount_is_the_sum_of_its_batches(name: str, request: pytest.FixtureRequest) -> None:
    ds: Dataset = request.getfixturevalue(name)
    net = {b.settlement_id: b.net_paise for b in ds.batches}
    delta = {
        a.settlement_id: a.delta_paise
        for a in ds.ground_truth
        if a.anomaly_type == "batch_mismatch"
    }
    for p in ds.payouts:
        if not p.settlement_ids:
            continue  # orphan credit
        expected = sum(net[sid] for sid in p.settlement_ids)
        if p.settlement_ids[0] in delta:
            assert abs(p.amount_paise - expected) == delta[p.settlement_ids[0]]
        else:
            assert p.amount_paise == expected


def test_payouts_follow_the_bank_statement(swept: Dataset) -> None:
    gateway_narrations = (GATEWAY_NARRATION, GATEWAY_DEBIT_NARRATION)
    gateway = [b for b in swept.bank_rows if b.narration in gateway_narrations]
    assert [(b.value_date, b.credit_paise - b.debit_paise, b.ref_no) for b in gateway] == [
        (p.bank_date, p.amount_paise, p.bank_ref) for p in swept.payouts
    ]


def test_sweep_shape(swept: Dataset) -> None:
    settled_on = {b.settlement_id: b.settled_on for b in swept.batches}
    mismatched = _mismatched(swept)
    sweeps = [p for p in swept.payouts if len(p.settlement_ids) > 1]
    assert sweeps
    for p in sweeps:
        assert 2 <= len(p.settlement_ids) <= 4
        assert p.bank_ref == "" and p.amount_paise > 0
        days = [settled_on[sid] for sid in p.settlement_ids]
        assert p.bank_date == max(days)
        assert max(days) - min(days) <= timedelta(days=2)
        assert not mismatched & set(p.settlement_ids)


def test_sweep_count_follows_the_rate(plain: Dataset, swept: Dataset) -> None:
    mismatched = _mismatched(plain)
    candidates = [
        p
        for p in plain.payouts
        if p.settlement_ids
        and p.bank_ref == ""
        and p.amount_paise > 0
        and p.settlement_ids[0] not in mismatched
    ]
    sweeps = [p for p in swept.payouts if len(p.settlement_ids) > 1]
    assert len(sweeps) == round(SWEEP_RATE * len(candidates))


def test_sweeps_change_only_the_bank_side(plain: Dataset, swept: Dataset) -> None:
    # Sweeps use their own random stream: orders, lines, batches and anomalies are untouched.
    assert swept.orders == plain.orders
    assert swept.settlement_lines == plain.settlement_lines
    assert swept.batches == plain.batches
    assert swept.ground_truth == plain.ground_truth


def _hashes(directory: Path) -> dict[str, str]:
    return {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in directory.glob("*.csv")}


def test_cycles_and_sweeps_are_deterministic(tmp_path: Path) -> None:
    config = _config(n_orders=2_000, days=10, cycles_per_day=4, sweep_rate=0.5)
    write_dataset(generate(config), tmp_path / "a")
    write_dataset(generate(config), tmp_path / "b")
    assert _hashes(tmp_path / "a") == _hashes(tmp_path / "b")
    assert len(_hashes(tmp_path / "a")) == 6


@pytest.mark.parametrize(
    ("overrides", "message"),
    [({"cycles_per_day": 0}, "cycles_per_day"), ({"sweep_rate": 1.5}, "sweep_rate")],
)
def test_bad_options_are_rejected(overrides: dict[str, object], message: str) -> None:
    with pytest.raises(ValueError, match=message):
        generate(_config(**overrides))
