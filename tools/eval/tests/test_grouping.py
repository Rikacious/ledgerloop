"""Batch -> bank grouping scores against payouts.csv."""

from pathlib import Path

from recon_eval.grouping import (
    Payout,
    auto_match_rate,
    from_matches,
    load_payouts,
    score_grouping,
)
from recon_eval.report import grouping_markdown

PAYOUTS_CSV = """bank_date,amount_paise,bank_ref,settlement_ids
2026-11-02,1366100,DPGN261102400096,setl_20261102_01
2026-11-02,1505000,,setl_20261102_02
2026-11-02,3078100,DPGN261102387419,
2026-11-08,7612989,,setl_20261106_01;setl_20261108_02
2026-11-09,500000,,setl_20261107_01;setl_20261109_01;setl_20261109_02
"""


def _match(sid: str, row: int, date: str, amount: int, ref: str | None = None) -> dict:
    return {
        "settlement_id": sid,
        "method": "utr",
        "batch_net_paise": 0,
        "bank_transaction_id": row,
        "value_date": date,
        "bank_ref": ref,
        "bank_amount_paise": amount,
    }


def _payouts(tmp_path: Path) -> list[Payout]:
    path = tmp_path / "payouts.csv"
    path.write_bytes(PAYOUTS_CSV.encode("utf-8"))
    return load_payouts(path)


def test_orphans_are_not_payouts(tmp_path: Path) -> None:
    payouts = _payouts(tmp_path)
    assert len(payouts) == 4
    assert [p.is_sweep for p in payouts] == [False, False, True, True]


def test_exact_wrong_and_unmatched(tmp_path: Path) -> None:
    found = from_matches(
        [
            _match("setl_20261102_01", 1, "2026-11-02", 1366100, "DPGN261102400096"),
            _match("setl_20261102_02", 2, "2026-11-02", 1505000),
            # The first sweep, exactly.
            _match("setl_20261106_01", 5, "2026-11-08", 7612989),
            _match("setl_20261108_02", 5, "2026-11-08", 7612989),
            # The second sweep, with one batch too few: a wrong grouping.
            _match("setl_20261107_01", 6, "2026-11-09", 500000),
            _match("setl_20261109_01", 6, "2026-11-09", 500000),
        ]
    )
    g = score_grouping(_payouts(tmp_path), found)
    assert (g.all_payouts.total, g.all_payouts.exact, g.all_payouts.wrong) == (4, 3, 1)
    assert (g.sweeps.total, g.sweeps.exact, g.sweeps.wrong, g.sweeps.unmatched) == (2, 1, 1, 0)
    assert g.sweeps.accuracy == 0.5
    assert g.extra_groups == 1


def test_a_sweep_left_unmatched(tmp_path: Path) -> None:
    found = from_matches([_match("setl_20261102_02", 2, "2026-11-02", 1505000)])
    g = score_grouping(_payouts(tmp_path), found)
    assert (g.all_payouts.exact, g.all_payouts.unmatched) == (1, 3)
    assert (g.sweeps.exact, g.sweeps.unmatched) == (0, 2)
    assert g.extra_groups == 0


def test_no_sweeps_is_not_reported_as_100_percent() -> None:
    g = score_grouping([], [])
    assert g.sweeps.accuracy is None
    assert "n/a" in grouping_markdown(g, None)


def test_auto_match_rate_sums_every_day() -> None:
    daily = {
        "days": [
            {"orders": {"matched": 9, "eligible": 10}, "batches": {"matched": 1, "eligible": 1}},
            {"orders": {"matched": 0, "eligible": 0}, "batches": {"matched": 0, "eligible": 1}},
        ]
    }
    assert auto_match_rate(daily) == 10 / 12
    assert auto_match_rate({"days": []}) is None
