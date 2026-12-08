"""The invoice generator: valid GSTINs, consistent clean invoices, exact problem counts, and
deterministic files. `_broken_rules` is a small independent check of the generator's own
arithmetic; the extractor's GST validator (services/invoice-extractor) is tested separately
against the truth file this generator writes."""

import hashlib
import json
from collections import Counter
from datetime import date
from pathlib import Path

import pytest

from datagen.invoices.cli import main
from datagen.invoices.generate import (
    LINES_PER_PAGE,
    PROBLEMS,
    InvoiceConfig,
    generate_invoices,
)
from datagen.invoices.gstin import CHARSET, STATE_CODES, check_char, with_wrong_check
from datagen.invoices.model import Invoice, financial_year
from datagen.invoices.writer import TRUTH_FILE
from datagen.money import div_round_half_up, parse_rupees

# Published GSTINs of large companies (from their own invoices and filings), used only as
# known-good inputs to the check-character algorithm.
KNOWN_VALID = [
    "27AAPFU0939F1ZV",
    "29AAGCB7383J1Z4",
    "33AAACH7409R1Z8",
    "27AAACR5055K1Z7",
    "24AAACC1206D1ZM",
]


@pytest.mark.parametrize("gstin", KNOWN_VALID)
def test_check_character_matches_known_gstins(gstin: str) -> None:
    assert check_char(gstin[:14]) == gstin[14]


def test_wrong_check_is_always_wrong() -> None:
    for gstin in KNOWN_VALID:
        bad = with_wrong_check(gstin)
        assert bad[:14] == gstin[:14] and check_char(bad[:14]) != bad[14]


def test_check_char_rejects_bad_input() -> None:
    with pytest.raises(ValueError):
        check_char("27aapfu0939f1z")
    with pytest.raises(ValueError):
        check_char("27AAPFU0939F1")


def test_financial_year_runs_april_to_march() -> None:
    assert financial_year(date(2026, 3, 31)) == "2025-26"
    assert financial_year(date(2026, 4, 1)) == "2026-27"
    assert financial_year(date(2099, 12, 31)) == "2099-00"


def _gstin_ok(gstin: str) -> bool:
    return (
        len(gstin) == 15
        and all(c in CHARSET for c in gstin)
        and gstin[:2] in STATE_CODES
        and check_char(gstin[:14]) == gstin[14]
    )


def _broken_rules(inv: Invoice, seen: set[tuple[str, str, str]]) -> set[str]:
    """Which of the six problems this invoice shows, judged from the printed values only."""
    broken = set()
    if not _gstin_ok(inv.supplier.gstin):
        broken.add("bad_gstin_check")
    if inv.inter_state and (inv.cgst_total_paise or inv.sgst_total_paise):
        broken.add("wrong_tax_split")
    if sum(li.taxable_paise for li in inv.lines) != inv.taxable_total_paise:
        broken.add("line_sum_mismatch")
    for li in inv.lines:
        assert li.taxable_paise == li.qty * li.unit_price_paise
        if li.igst_paise:
            expected = (0, 0, div_round_half_up(li.taxable_paise * li.rate_pct, 100))
        else:
            half = div_round_half_up(li.taxable_paise * li.rate_pct, 200)
            expected = (half, half, 0)
        if (li.cgst_paise, li.sgst_paise, li.igst_paise) != expected:
            broken.add("tax_rate_mismatch")
    if len(inv.invoice_no) > 16:
        broken.add("invoice_no_too_long")
    key = (inv.supplier.gstin, financial_year(inv.invoice_date), inv.invoice_no)
    if key in seen:
        broken.add("duplicate_invoice")
    seen.add(key)
    return broken


@pytest.fixture(scope="module")
def cases():
    return generate_invoices(InvoiceConfig())


def test_each_invoice_breaks_exactly_its_injected_rules(cases) -> None:
    seen: set[tuple[str, str, str]] = set()
    for case in cases:
        inv = case.invoice
        assert _broken_rules(inv, seen) == set(inv.problems), case.file_name


def test_problem_counts_are_exact(cases) -> None:
    counts = Counter(p for c in cases for p in c.invoice.problems)
    assert counts == {p: InvoiceConfig().per_problem for p in PROBLEMS}
    assert all(len(c.invoice.problems) <= 1 for c in cases)


def test_every_invoice_adds_up(cases) -> None:
    """Even a problem invoice prints a grand total that agrees with its other printed totals,
    so each injected problem trips one rule and not the totals rule as a side effect."""
    for case in cases:
        inv = case.invoice
        assert inv.place_of_supply == inv.buyer.state_code
        assert _gstin_ok(inv.buyer.gstin)
        assert inv.grand_total_paise % 100 == 0
        assert -49 <= inv.round_off_paise <= 50
        assert (
            inv.taxable_total_paise + inv.tax_total_paise + inv.round_off_paise
            == inv.grand_total_paise
        )
        assert inv.cgst_total_paise == sum(li.cgst_paise for li in inv.lines)
        assert inv.igst_total_paise == sum(li.igst_paise for li in inv.lines)
        assert inv.cgst_total_paise == inv.sgst_total_paise or "tax_rate_mismatch" in inv.problems


def test_layouts_and_media(cases) -> None:
    assert {c.invoice.layout for c in cases} == {
        "classic",
        "minimal",
        "two_column",
        "landscape",
        "long",
    }
    for c in cases:
        if c.invoice.layout == "long":
            assert len(c.invoice.lines) > LINES_PER_PAGE
            assert c.media_type == "application/pdf"
    assert any(c.media_type == "image/jpeg" for c in cases)


@pytest.mark.parametrize("seed", range(40))
def test_flags_are_exact_for_any_seed(seed: int) -> None:
    # count=19 is the tightest fit: every invoice but the first carries a problem.
    for cfg in (InvoiceConfig(seed=seed), InvoiceConfig(seed=seed, count=19, per_problem=3)):
        seen: set[tuple[str, str, str]] = set()
        cases = generate_invoices(cfg)
        for case in cases:
            assert _broken_rules(case.invoice, seen) == set(case.invoice.problems)
        counts = Counter(p for c in cases for p in c.invoice.problems)
        assert counts == {p: cfg.per_problem for p in PROBLEMS}


def test_too_many_problems_is_an_error() -> None:
    with pytest.raises(ValueError):
        generate_invoices(InvoiceConfig(count=18, per_problem=3))


def _hashes(directory: Path) -> dict[str, str]:
    return {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in directory.iterdir()}


def test_cli_output_is_deterministic(tmp_path: Path) -> None:
    args = ["--count", "20", "--per-problem", "2", "--scan-rate", "0.5", "--seed", "11"]
    assert main([*args, "--out", str(tmp_path / "a")]) == 0
    assert main([*args, "--out", str(tmp_path / "b")]) == 0
    a, b = _hashes(tmp_path / "a"), _hashes(tmp_path / "b")
    assert a == b
    assert len(a) == 21  # 20 invoices + the truth file
    assert main([*args[:-1], "12", "--out", str(tmp_path / "c")]) == 0
    assert _hashes(tmp_path / "c") != a


def test_truth_file_matches_the_files(tmp_path: Path) -> None:
    assert main(["--count", "20", "--per-problem", "2", "--out", str(tmp_path)]) == 0
    records = [json.loads(line) for line in (tmp_path / TRUTH_FILE).read_text("utf-8").splitlines()]
    assert len(records) == 20
    for r in records:
        data = (tmp_path / r["file"]).read_bytes()
        if r["media_type"] == "application/pdf":
            assert data.startswith(b"%PDF")
            assert r["pages"] >= (2 if r["layout"] == "long" else 1)
        else:
            assert data.startswith(b"\xff\xd8")  # JPEG
        # The printed text and the paise always agree.
        for amount in [*r["totals"].values(), *(li["taxable"] for li in r["lines"])]:
            assert parse_rupees(amount["text"]) == amount["paise"]
        assert r["financial_year"] == financial_year(date.fromisoformat(r["invoice_date"]))
