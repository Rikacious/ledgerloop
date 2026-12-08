"""The payments test set must be exactly what its answer key says it is."""

import csv
import json
from collections import Counter
from datetime import timedelta

import pytest

from datagen.money import div_round_half_up, parse_rupees
from datagen.payments.generate import (
    ANOMALIES,
    DUE_DAYS,
    TDS_RATES_BP,
    WINDOW_DAYS,
    PaymentsConfig,
    generate_payments,
    payable_amounts,
    tds_paise,
)
from datagen.payments.writer import BANK_FILE, PAYABLES_FILE, TRUTH_FILE, write_payments


def alnum(text: str) -> str:
    return "".join(c for c in text.upper() if c.isalnum())


def name_key(name: str) -> str:
    """The matcher's supplier key (DOCUMENTATION §7.10): letters and digits, 'M/S' dropped,
    the first 12."""
    upper = name.upper()
    if upper.startswith("M/S"):
        upper = upper[3:]
    return alnum(upper)[:12]


@pytest.fixture(scope="module", params=[7, 11, 2026])
def ds(request):
    return generate_payments(PaymentsConfig(count=600, per_anomaly=15, seed=request.param))


def test_exact_counts(ds):
    outcomes = Counter(p.outcome for p in ds.payables)
    assert len(ds.payables) == 600
    for anomaly in ("short", "duplicate", "overdue"):
        assert outcomes[anomaly] == 15
    assert len(ds.unexplained) == 15
    assert set(ANOMALIES) == {"short", "duplicate", "overdue", "unexplained"}
    assert all(p.outcome for p in ds.payables)
    for method in ("reference", "amount", "tds", "combined", "not_due"):
        assert outcomes[method] > 0, method


def test_every_payment_is_what_its_outcome_says(ds):
    for p in ds.payables:
        inv = p.invoice
        total = inv.grand_total_paise
        for d in p.debits:
            assert inv.invoice_date <= d.value_date <= ds.as_of
            assert (d.value_date - inv.invoice_date).days <= WINDOW_DAYS
            assert name_key(inv.supplier.name) in alnum(d.narration)
        has_ref = [alnum(inv.invoice_no) in alnum(d.narration) for d in p.debits]
        match p.outcome:
            case "reference":
                assert [d.amount_paise for d in p.debits] == [total] and has_ref == [True]
            case "amount":
                assert [d.amount_paise for d in p.debits] == [total] and has_ref == [False]
            case "tds":
                (d,) = p.debits
                assert d.amount_paise == total - tds_paise(inv.taxable_total_paise, p.tds_rate_bp)
                exact = total - div_round_half_up(inv.taxable_total_paise * p.tds_rate_bp, 10_000)
                assert abs(d.amount_paise - exact) <= 100 and d.amount_paise <= total - 200
            case "combined":
                (d,) = p.debits
                group = [q for q in ds.payables if q.debits and q.debits[0] is d]
                assert 2 <= len(group) <= 4
                assert d.amount_paise == sum(q.invoice.grand_total_paise for q in group)
                assert {q.invoice.supplier.gstin for q in group} == {inv.supplier.gstin}
            case "short":
                (d,) = p.debits
                assert has_ref == [True] and d.amount_paise == total - p.delta_paise
                assert all(abs(d.amount_paise - a) > 100 for a in payable_amounts(inv))
            case "duplicate":
                assert [d.amount_paise for d in p.debits] == [total, total]
                assert has_ref == [True, True] and p.debits[0].value_date < p.debits[1].value_date
            case "overdue":
                assert not p.debits
                assert inv.invoice_date + timedelta(days=DUE_DAYS) <= ds.as_of
            case "not_due":
                assert not p.debits
                assert inv.invoice_date + timedelta(days=DUE_DAYS) > ds.as_of


def test_a_suppliers_payable_amounts_never_collide(ds):
    by_supplier: dict[str, list[int]] = {}
    for p in ds.payables:
        by_supplier.setdefault(p.invoice.supplier.gstin, []).append(p)
    for payables in by_supplier.values():
        for i, a in enumerate(payables):
            for b in payables[i + 1 :]:
                for x in payable_amounts(a.invoice):
                    assert all(abs(x - y) > 100 for y in payable_amounts(b.invoice))


def test_unexplained_and_noise_debits_pay_no_invoice(ds):
    amounts: dict[str, list[int]] = {}
    for p in ds.payables:
        amounts.setdefault(p.invoice.supplier.gstin, []).extend(payable_amounts(p.invoice))
    for u in ds.unexplained:
        assert name_key(u.supplier.name) in alnum(u.debit.narration)
        assert all(abs(u.debit.amount_paise - a) > 100 for a in amounts[u.supplier.gstin])
    keys = {name_key(p.invoice.supplier.name) for p in ds.payables}
    for d in ds.noise:
        assert not any(k in alnum(d.narration) for k in keys), d.narration


def test_files_agree_with_the_dataset(tmp_path, ds):
    paths = write_payments(ds, tmp_path)
    bodies = [json.loads(line) for line in paths[PAYABLES_FILE].read_text("utf-8").splitlines()]
    assert len(bodies) == 600
    assert all(0 <= b["taxable_paise"] <= b["total_paise"] for b in bodies)
    assert len({(b["supplier_gstin"], b["financial_year"], b["invoice_no"]) for b in bodies}) == 600

    with paths[BANK_FILE].open(newline="", encoding="utf-8") as f:
        rows = list(csv.DictReader(f))
    assert rows[-1]["value_date"] == f"{ds.as_of:%d/%m/%Y}"  # the run's default as_of
    assert all(r["credit"] == "" and parse_rupees(r["balance"]) > 0 for r in rows)
    assert len({r["ref_no"] for r in rows if r["ref_no"]}) == sum(1 for r in rows if r["ref_no"])

    with paths[TRUTH_FILE].open(newline="", encoding="utf-8") as f:
        truth = list(csv.DictReader(f))
    exceptions = Counter(r["exception"] for r in truth if r["exception"])
    assert exceptions == {
        "payment_mismatch": 15,
        "duplicate_payment": 15,
        "overdue_payable": 15,
        "unexplained_debit": 15,
    }
    refs = {r["ref_no"] for r in rows}
    for r in truth:
        for ref in filter(None, r["bank_refs"].split(";")):
            assert ref in refs


def test_same_seed_same_bytes(tmp_path):
    cfg = PaymentsConfig(count=200, per_anomaly=5, seed=3)
    a = write_payments(generate_payments(cfg), tmp_path / "a")
    b = write_payments(generate_payments(cfg), tmp_path / "b")
    for name in a:
        assert a[name].read_bytes() == b[name].read_bytes(), name


def test_too_few_invoices_for_the_anomalies_is_an_error():
    with pytest.raises(ValueError, match="raise --count"):
        generate_payments(PaymentsConfig(count=20, per_anomaly=10))


def test_tds_rates_and_rounding():
    assert TDS_RATES_BP == (10, 100, 200, 1_000)
    assert tds_paise(1_234_567, 200) == 24_700  # Rs 246.91 -> Rs 247
    assert tds_paise(1_225_000, 200) == 24_500  # Rs 245.00 exactly
    assert tds_paise(12_525_000, 10) == 12_500  # Rs 125.25 -> Rs 125
