import json

from recon_eval.cli import main
from recon_eval.report import to_markdown
from recon_eval.score import Finding, from_exception, load_truth, score

TRUTH_CSV = """\
anomaly_id,anomaly_type,order_id,payment_id,txn_id,settlement_id,bank_ref,bank_date,delta_paise,detail
A-000001,missing_settlement,ORD-1,pay_1,pay_1,,,,119600,x
A-000002,excess_fee,ORD-2,pay_2,pay_2,setl_1,,,900,x
A-000003,duplicate_refund,ORD-3,pay_3,rfnd_dup,setl_2,,,5000,x
A-000004,batch_mismatch,,,,setl_3,DPGN1,2026-11-26,10576,x
A-000005,orphan_bank_credit,,,,,DPGN9,2026-12-01,2210100,x
"""


def exception(kind: str, delta: int, **refs: str) -> dict:
    """An exception shaped like the API's JSON (unset references are null)."""
    base = {
        "kind": kind,
        "delta_paise": delta,
        "payment_id": None,
        "txn_id": None,
        "settlement_id": None,
        "bank_ref": None,
        "bank_date": None,
    }
    return base | refs


PERFECT = [
    exception("missing_settlement", 119600, payment_id="pay_1"),
    exception("excess_fee", 900, payment_id="pay_2", txn_id="pay_2"),
    exception("duplicate_refund", 5000, payment_id="pay_3", txn_id="rfnd_dup"),
    exception("batch_mismatch", 10576, settlement_id="setl_3", bank_ref="DPGN1"),
    exception("orphan_bank_credit", 2210100, bank_ref="DPGN9", bank_date="2026-12-01"),
]


def truth(tmp_path):
    path = tmp_path / "ground_truth.csv"
    path.write_text(TRUTH_CSV, encoding="utf-8")
    return load_truth(path)


def by_kind(report):
    return {s.kind: s for s in report.types}


def test_perfect_run_scores_100_percent(tmp_path):
    report = score(truth(tmp_path), [from_exception(e) for e in PERFECT])
    assert report.overall.tp == 5
    assert report.overall.precision == 1.0
    assert report.overall.recall == 1.0
    assert report.overall.delta_exact == 5


def test_missed_anomaly_lowers_recall_only(tmp_path):
    report = score(truth(tmp_path), [from_exception(e) for e in PERFECT[1:]])
    s = by_kind(report)["missing_settlement"]
    assert (s.tp, s.fn, s.recall, s.precision) == (0, 1, 0.0, None)
    assert report.overall.precision == 1.0


def test_extra_exception_lowers_precision_only(tmp_path):
    extra = exception("excess_fee", 50, payment_id="pay_99", txn_id="pay_99")
    report = score(truth(tmp_path), [from_exception(e) for e in [*PERFECT, extra]])
    s = by_kind(report)["excess_fee"]
    assert (s.tp, s.fp, s.precision, s.recall) == (1, 1, 0.5, 1.0)


def test_right_entity_wrong_kind_is_a_miss_and_a_false_positive(tmp_path):
    wrong = exception("partial_payment", 119600, payment_id="pay_1")
    report = score(truth(tmp_path), [from_exception(e) for e in [wrong, *PERFECT[1:]]])
    kinds = by_kind(report)
    assert kinds["missing_settlement"].fn == 1
    assert kinds["partial_payment"].fp == 1


def test_wrong_amount_is_found_but_not_exact(tmp_path):
    off = exception("excess_fee", 899, payment_id="pay_2", txn_id="pay_2")
    report = score(truth(tmp_path), [from_exception(e) for e in [PERFECT[0], off]])
    s = by_kind(report)["excess_fee"]
    assert (s.tp, s.delta_exact) == (1, 0)


def test_duplicate_exception_for_one_anomaly_counts_once():
    t = [Finding("excess_fee", "pay_2", 900)]
    r = [Finding("excess_fee", "pay_2", 900), Finding("excess_fee", "pay_2", 900)]
    s = by_kind(score(t, r))["excess_fee"]
    assert (s.tp, s.fp) == (1, 1)


def test_empty_types_are_not_reported_as_100_percent(tmp_path):
    report = score(truth(tmp_path), [from_exception(e) for e in PERFECT])
    s = by_kind(report)["delayed_settlement"]
    assert s.precision is None and s.recall is None
    table = to_markdown(report)
    assert "| delayed_settlement | 0 | 0 | 0 | 0 | 0 | n/a | n/a | n/a |" in table


def test_unscored_kinds_are_listed_separately(tmp_path):
    payout = exception("missing_payout", 100, settlement_id="setl_9")
    report = score(truth(tmp_path), [from_exception(e) for e in [*PERFECT, payout]])
    assert report.unscored == {"missing_payout": 1}
    assert report.overall.fp == 0
    assert "`missing_payout` 1" in to_markdown(report)


def test_cli_with_an_exceptions_file(tmp_path, capsys):
    truth_path = tmp_path / "ground_truth.csv"
    truth_path.write_text(TRUTH_CSV, encoding="utf-8")
    exceptions_path = tmp_path / "exceptions.json"
    # The API page format is accepted as well as a bare list.
    exceptions_path.write_text(json.dumps({"exceptions": PERFECT}), encoding="utf-8")
    out_json = tmp_path / "scores.json"

    code = main(
        [
            "--truth",
            str(truth_path),
            "--exceptions",
            str(exceptions_path),
            "--json",
            str(out_json),
        ]
    )
    assert code == 0
    assert "| **all scored types** | 5 | 5 | 5 | 0 | 0 | 100.0% | 100.0% | 5/5 |" in (
        capsys.readouterr().out
    )
    assert json.loads(out_json.read_text())["overall"]["recall"] == 1.0
