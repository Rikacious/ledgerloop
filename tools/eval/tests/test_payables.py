"""Scoring of stage 5: payable matches and payable exceptions."""

from recon_eval.payables import (
    PaymentTruth,
    from_payable_exception,
    from_payable_matches,
    score_payables,
    to_dict,
    to_markdown,
)
from recon_eval.score import Finding

G = "27AAPFU0939F1ZV"


def bill(no: str) -> str:
    return f"{G}/2026-27/{no}"


def row(no: str, method: str, ref: str, on: str = "2026-10-01") -> dict:
    return {
        "supplier_gstin": G,
        "invoice_no": no,
        "invoice_date": on,
        "method": method,
        "bank_ref": ref,
    }


TRUTH = PaymentTruth(
    payables=6,
    matches={
        bill("A"): ("reference", frozenset({"N1"})),
        bill("B"): ("tds", frozenset({"N2"})),
        bill("C"): ("combined", frozenset({"N3"})),
        bill("D"): ("combined", frozenset({"N3"})),
        bill("E"): ("amount", frozenset({"N4"})),
    },
    exceptions=[
        Finding("overdue_payable", bill("F"), 500),
        Finding("unexplained_debit", "N9", 700),
    ],
)


def test_matches_are_scored_per_method():
    found = from_payable_matches(
        [
            row("A", "reference", "N1"),
            row("B", "amount", "N2"),  # right debit, other method
            row("C", "combined", "N3"),
            row("D", "combined", "N3"),
            row("F", "amount", "N8"),  # the key says F is unpaid
        ]
    )
    r = score_payables(TRUTH, found, [])
    by = {s.method: s for s in r.methods}
    assert (by["reference"].correct, by["tds"].other_method, by["combined"].correct) == (1, 1, 2)
    assert by["amount"].unmatched == 1
    assert (r.overall.expected, r.overall.correct, r.unexpected_matches) == (5, 3, 1)
    assert r.matched_total == 5 and r.match_precision == 4 / 5
    assert "| all | 5 | 3 | 1 | 0 | 1 | 60.0% |" in to_markdown(r)


def test_a_combined_payment_must_name_the_same_debit():
    found = from_payable_matches([row("C", "combined", "N3"), row("D", "combined", "N7")])
    by = {s.method: s for s in score_payables(TRUTH, found, []).methods}
    assert (by["combined"].correct, by["combined"].wrong_debit) == (1, 1)


def test_the_financial_year_comes_from_the_invoice_date():
    found = from_payable_matches([row("A", "reference", "N1", on="2027-03-31")])
    assert bill("A") in found
    found = from_payable_matches([row("A", "reference", "N1", on="2027-04-01")])
    assert f"{G}/2027-28/A" in found


def test_exceptions_by_bill_key_or_bank_ref():
    raised = [
        from_payable_exception(
            {
                "kind": "overdue_payable",
                "exception_key": f"overdue_payable:{bill('F')}",
                "delta_paise": 500,
                "bank_ref": None,
            }
        ),
        from_payable_exception(
            {
                "kind": "unexplained_debit",
                "exception_key": "unexplained_debit:ab12",
                "delta_paise": 650,
                "bank_ref": "N9",
            }
        ),
        from_payable_exception(
            {
                "kind": "duplicate_payment",
                "exception_key": "duplicate_payment:cd34",
                "delta_paise": 100,
                "bank_ref": "N5",
            }
        ),
        Finding("excess_fee", "pay_1", 3),
    ]
    r = score_payables(TRUTH, {}, raised)
    by = {s.kind: s for s in r.kinds}
    assert (by["overdue_payable"].tp, by["overdue_payable"].delta_exact) == (1, 1)
    assert (by["unexplained_debit"].tp, by["unexplained_debit"].delta_exact) == (1, 0)
    assert (by["duplicate_payment"].fp, by["duplicate_payment"].precision) == (1, 0.0)
    assert r.unscored == {"excess_fee": 1}
    d = to_dict(r)
    assert d["overall"]["expected"] == 5 and d["exceptions"][0]["kind"] == "overdue_payable"
