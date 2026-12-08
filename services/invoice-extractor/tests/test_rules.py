"""GST rules: worked examples per rule, property tests (a valid invoice passes; each single
mutation fails exactly its rule), and the invoice generator's answer key."""

import dataclasses
from datetime import date

import pytest
from hypothesis import given, settings
from hypothesis import strategies as st

from datagen.invoices.generate import InvoiceConfig, generate_invoices
from datagen.invoices.writer import truth_record
from invoice_extractor.gst.gstin import CHARSET, check_character, gstin_problem
from invoice_extractor.gst.money import parse_amount
from invoice_extractor.gst.rules import (
    RULES,
    GstInvoice,
    Line,
    duplicate_key,
    failed,
    financial_year,
    validate,
)

KNOWN_VALID = [
    "27AAPFU0939F1ZV",
    "29AAGCB7383J1Z4",
    "33AAACH7409R1Z8",
    "27AAACR5055K1Z7",
    "24AAACC1206D1ZM",
]
SUPPLIER_MH, SUPPLIER_KA, BUYER_MH = "27AAACR5055K1Z7", "29AAGCB7383J1Z4", "27AAPFU0939F1ZV"


# --- GSTIN -------------------------------------------------------------------------------


@pytest.mark.parametrize("gstin", KNOWN_VALID)
def test_known_gstins_are_valid(gstin: str) -> None:
    assert gstin_problem(gstin) is None
    assert gstin_problem(gstin.lower()) is None  # case is normalised
    assert gstin_problem(f" {gstin[:5]} {gstin[5:]} ") is None  # so are spaces


@pytest.mark.parametrize(
    ("gstin", "words"),
    [
        ("27AAPFU0939F1ZW", "check character is W, expected V"),
        ("27AAPFU0939F1Z", "14 characters"),
        ("27AAPFU0939F0ZV", "not in the form"),  # entity number 0
        ("27AAPFU0939F1YV", "not in the form"),  # 14th character must be Z
        ("2AAAPFU0939F1ZV", "not in the form"),
    ],
)
def test_bad_gstins_say_why(gstin: str, words: str) -> None:
    assert words in (gstin_problem(gstin) or "")


@given(st.text(alphabet=CHARSET, min_size=14, max_size=14), st.integers(0, 13), st.integers(1, 35))
def test_any_single_character_change_changes_the_check(first14: str, pos: int, k: int) -> None:
    """A typo in one character (the commonest mistake when a GSTIN is keyed in or misread)
    always produces a different check character."""
    typo = first14[:pos] + CHARSET[(CHARSET.index(first14[pos]) + k) % 36] + first14[pos + 1 :]
    assert check_character(typo) != check_character(first14)


# --- worked examples -------------------------------------------------------------------


def intra_invoice(**changes) -> GstInvoice:
    """Two lines, Maharashtra to Maharashtra, 18% and 5%:
    line 1: 10 x Rs 415.80 = Rs 4,158.00 -> CGST = SGST = 4,158.00 x 9% = Rs 374.22
    line 2:  1 x Rs 2,302.75           -> CGST = SGST = 2,302.75 x 2.5% = 57.56875 -> Rs 57.57
    taxable 6,460.75 + tax 863.58 = 7,324.33 -> grand total Rs 7,324.00, round off -0.33."""
    inv = GstInvoice(
        supplier_gstin=SUPPLIER_MH,
        buyer_gstin=BUYER_MH,
        invoice_no="INV/26-27/0042",
        invoice_date=date(2026, 10, 17),
        place_of_supply="27",
        lines=(
            Line(415_800, 1800, 37_422, 37_422, 0),
            Line(230_275, 500, 5_757, 5_757, 0),
        ),
        taxable_total_paise=646_075,
        cgst_total_paise=43_179,
        sgst_total_paise=43_179,
        igst_total_paise=0,
        round_off_paise=-33,
        grand_total_paise=732_400,
    )
    return dataclasses.replace(inv, **changes)


def inter_invoice(**changes) -> GstInvoice:
    """Karnataka to Maharashtra, one line: Rs 27,199.60 at 18% IGST = 4,895.928 -> Rs 4,895.93;
    total 32,095.53 -> Rs 32,096.00, round off +0.47."""
    inv = intra_invoice(
        supplier_gstin=SUPPLIER_KA,
        lines=(Line(2_719_960, 1800, 0, 0, 489_593),),
        taxable_total_paise=2_719_960,
        cgst_total_paise=0,
        sgst_total_paise=0,
        igst_total_paise=489_593,
        round_off_paise=47,
        grand_total_paise=3_209_600,
    )
    return dataclasses.replace(inv, **changes)


def test_worked_examples_pass() -> None:
    assert failed(validate(intra_invoice())) == []
    assert failed(validate(inter_invoice())) == []
    assert [r.rule for r in validate(intra_invoice())] == list(RULES)


def test_bad_supplier_gstin() -> None:
    results = validate(intra_invoice(supplier_gstin="27AAACR5055K1Z8"))
    assert failed(results) == ["supplier_gstin"]
    assert "expected 7" in results[0].detail


def test_unknown_state_code() -> None:
    assert failed(validate(intra_invoice(place_of_supply="40"))) == ["state_code", "tax_heads"]


def test_inter_state_charged_cgst_sgst() -> None:
    half = 244_796  # 27,199.60 x 9% = 2,447.964 -> 2,447.96
    inv = inter_invoice(
        lines=(Line(2_719_960, 1800, half, half, 0),),
        cgst_total_paise=half,
        sgst_total_paise=half,
        igst_total_paise=0,
        round_off_paise=48,  # 27,199.60 + 4,895.92 = 32,095.52
    )
    results = validate(inv)
    assert failed(results) == ["tax_heads"]
    tax_heads = next(r for r in results if r.rule == "tax_heads")
    assert tax_heads.delta_paise == 2 * half
    assert "29 to 27" in tax_heads.detail


def test_intra_state_charged_igst() -> None:
    assert failed(validate(inter_invoice(supplier_gstin=SUPPLIER_MH))) == ["tax_heads"]


def test_missing_place_of_supply_falls_back_to_the_buyer_state() -> None:
    assert failed(validate(intra_invoice(place_of_supply=None))) == []
    assert failed(validate(inter_invoice(place_of_supply=None))) == []


def test_line_sum_mismatch_carries_the_difference() -> None:
    inv = intra_invoice(taxable_total_paise=656_075, grand_total_paise=742_400)  # Rs 100 more
    results = validate(inv)
    assert failed(results) == ["line_sum"]
    assert next(r for r in results if r.rule == "line_sum").delta_paise == 10_000


def test_line_tax_tolerates_one_paisa() -> None:
    # A supplier that truncates: 57.56875 -> 57.56 per half.
    inv = intra_invoice(
        lines=(Line(415_800, 1800, 37_422, 37_422, 0), Line(230_275, 500, 5_756, 5_756, 0)),
        cgst_total_paise=43_178,
        sgst_total_paise=43_178,
        round_off_paise=-31,
    )
    assert failed(validate(inv)) == []


def test_line_tax_off_by_more_than_a_paisa() -> None:
    inv = intra_invoice(
        lines=(Line(415_800, 1800, 37_522, 37_522, 0), Line(230_275, 500, 5_757, 5_757, 0)),
        cgst_total_paise=43_279,
        sgst_total_paise=43_279,
        round_off_paise=-33,  # 7,326.33 -> 7,326.00
        grand_total_paise=732_600,
    )
    results = validate(inv)
    assert failed(results) == ["line_tax"]
    line_tax = next(r for r in results if r.rule == "line_tax")
    assert line_tax.delta_paise == 200
    assert line_tax.detail.startswith("line 1:")


def test_tax_only_on_totals() -> None:
    no_tax_lines = (Line(415_800, 1800), Line(230_275, 500))
    assert failed(validate(intra_invoice(lines=no_tax_lines))) == []
    wrong = intra_invoice(
        lines=no_tax_lines,
        cgst_total_paise=43_279,
        sgst_total_paise=43_279,
        round_off_paise=-33,
        grand_total_paise=732_600,
    )
    assert failed(validate(wrong)) == ["line_tax"]


def test_grand_total() -> None:
    assert failed(validate(intra_invoice(grand_total_paise=742_400))) == ["grand_total"]
    assert failed(validate(intra_invoice(round_off_paise=None))) == []  # 33 paise gap is fine
    big_gap = intra_invoice(round_off_paise=None, grand_total_paise=742_400)
    assert failed(validate(big_gap)) == ["grand_total"]
    big_round_off = intra_invoice(round_off_paise=-10_033, grand_total_paise=722_400)
    assert failed(validate(big_round_off)) == ["grand_total"]


@pytest.mark.parametrize(
    ("invoice_no", "ok"),
    [
        ("INV/26-27/0042", True),
        ("A" * 16, True),
        ("A" * 17, False),
        ("INV 42", False),
        ("INV#42", False),
        ("INV_42", False),
        ("", False),
    ],
)
def test_invoice_number(invoice_no: str, ok: bool) -> None:
    assert failed(validate(intra_invoice(invoice_no=invoice_no))) == ([] if ok else ["invoice_no"])


def test_duplicate_key_spans_the_financial_year() -> None:
    a = intra_invoice(invoice_date=date(2026, 4, 1))
    b = intra_invoice(invoice_date=date(2027, 3, 31), invoice_no=" inv/26-27/0042")
    c = intra_invoice(invoice_date=date(2027, 4, 1))
    assert duplicate_key(a) == duplicate_key(b) != duplicate_key(c)
    assert financial_year(date(2027, 3, 31)) == "2026-27"


# --- properties --------------------------------------------------------------------------


def _half_up(n: int, d: int) -> int:
    return (2 * n + d) // (2 * d)  # n >= 0 here


@st.composite
def valid_invoices(draw) -> GstInvoice:
    intra = draw(st.booleans())
    supplier = SUPPLIER_MH if intra else SUPPLIER_KA
    lines = []
    for _ in range(draw(st.integers(1, 10))):
        taxable = draw(st.integers(0, 10**10))
        rate = draw(st.sampled_from([0, 10, 25, 150, 300, 500, 1200, 1800, 2800, 4000]))
        if intra:
            half = _half_up(taxable * rate, 20_000)
            lines.append(Line(taxable, rate, half, half, 0))
        else:
            lines.append(Line(taxable, rate, 0, 0, _half_up(taxable * rate, 10_000)))
    taxable_total = sum(li.taxable_paise for li in lines)
    cgst = sum(li.cgst_paise for li in lines)
    igst = sum(li.igst_paise for li in lines)
    exact = taxable_total + 2 * cgst + igst
    grand = _half_up(exact, 100) * 100
    return GstInvoice(
        supplier_gstin=supplier,
        buyer_gstin=BUYER_MH,
        invoice_no=draw(st.from_regex(r"[A-Z0-9/-]{1,16}", fullmatch=True)),
        invoice_date=draw(st.dates(date(2017, 7, 1), date(2030, 12, 31))),
        place_of_supply="27",
        lines=tuple(lines),
        taxable_total_paise=taxable_total,
        cgst_total_paise=cgst,
        sgst_total_paise=cgst,
        igst_total_paise=igst,
        round_off_paise=grand - exact,
        grand_total_paise=grand,
    )


@settings(max_examples=300)
@given(valid_invoices())
def test_valid_invoices_pass_every_rule(inv: GstInvoice) -> None:
    assert failed(validate(inv)) == []


def _shift_check(gstin: str, k: int) -> str:
    return gstin[:-1] + CHARSET[(CHARSET.index(gstin[-1]) + k) % 36]


@settings(max_examples=300)
@given(valid_invoices(), st.data())
def test_each_mutation_fails_exactly_its_rule(inv: GstInvoice, data) -> None:
    mutation = data.draw(
        st.sampled_from(["supplier_gstin", "buyer_gstin", "line_sum", "line_tax", "invoice_no"])
    )
    k = data.draw(st.integers(1, 35))
    delta = data.draw(st.integers(2, 10**6)) * data.draw(st.sampled_from([-1, 1]))
    if mutation == "supplier_gstin":
        bad = dataclasses.replace(inv, supplier_gstin=_shift_check(inv.supplier_gstin, k))
    elif mutation == "buyer_gstin":
        bad = dataclasses.replace(inv, buyer_gstin=_shift_check(inv.buyer_gstin, k))
    elif mutation == "line_sum":
        # The printed taxable total moves; the grand total moves with it, so it still adds up.
        bad = dataclasses.replace(
            inv,
            taxable_total_paise=inv.taxable_total_paise + delta * 100,
            grand_total_paise=inv.grand_total_paise + delta * 100,
        )
    elif mutation == "line_tax":
        # One line charges more tax than its rate gives; the totals follow the lines and the
        # grand total is re-rounded, so only the per-line check can notice.
        i = data.draw(st.integers(0, len(inv.lines) - 1))
        li, bump = inv.lines[i], abs(delta)
        if inv.supplier_gstin == SUPPLIER_KA:  # inter-state: IGST
            new = dataclasses.replace(li, igst_paise=li.igst_paise + bump)
            heads = {"igst_total_paise": inv.igst_total_paise + bump}
        else:
            new = dataclasses.replace(
                li, cgst_paise=li.cgst_paise + bump, sgst_paise=li.sgst_paise + bump
            )
            heads = {
                "cgst_total_paise": inv.cgst_total_paise + bump,
                "sgst_total_paise": inv.sgst_total_paise + bump,
            }
        changed = dataclasses.replace(
            inv, lines=(*inv.lines[:i], new, *inv.lines[i + 1 :]), **heads
        )
        exact = changed.taxable_total_paise + changed.tax_total_paise
        grand = _half_up(exact, 100) * 100
        bad = dataclasses.replace(changed, round_off_paise=grand - exact, grand_total_paise=grand)
    else:
        bad = dataclasses.replace(inv, invoice_no=inv.invoice_no + "X" * (17 - len(inv.invoice_no)))
    assert failed(validate(bad)) == [mutation]


# --- the generator's answer key --------------------------------------------------------

EXPECTED_RULE = {
    "bad_gstin_check": "supplier_gstin",
    "wrong_tax_split": "tax_heads",
    "line_sum_mismatch": "line_sum",
    "tax_rate_mismatch": "line_tax",
    "invoice_no_too_long": "invoice_no",
    "duplicate_invoice": "duplicate_invoice",
}


def from_truth(r: dict) -> GstInvoice:
    """Build the invoice from the truth record's *printed text*, through the parser."""
    amount = lambda a: parse_amount(a["text"])  # noqa: E731
    return GstInvoice(
        supplier_gstin=r["supplier"]["gstin"],
        buyer_gstin=r["buyer"]["gstin"],
        invoice_no=r["invoice_no"],
        invoice_date=date.fromisoformat(r["invoice_date"]),
        place_of_supply=r["place_of_supply"],
        lines=tuple(
            Line(
                amount(li["taxable"]),
                li["rate_pct"] * 100,
                amount(li["cgst"]),
                amount(li["sgst"]),
                amount(li["igst"]),
                li["description"],
                li["hsn"],
            )
            for li in r["lines"]
        ),
        taxable_total_paise=amount(r["totals"]["taxable"]),
        cgst_total_paise=amount(r["totals"]["cgst"]),
        sgst_total_paise=amount(r["totals"]["sgst"]),
        igst_total_paise=amount(r["totals"]["igst"]),
        round_off_paise=amount(r["totals"]["round_off"]),
        grand_total_paise=amount(r["totals"]["grand_total"]),
    )


@pytest.mark.parametrize("seed", [7, 1, 2, 3, 4])
def test_generated_invoices_get_exactly_their_injected_flags(seed: int) -> None:
    seen: set[tuple[str, str, str]] = set()
    for case in generate_invoices(InvoiceConfig(seed=seed)):
        inv = from_truth(truth_record(case, pages=1))
        flags = set(failed(validate(inv)))
        key = duplicate_key(inv)
        if key in seen:
            flags.add("duplicate_invoice")
        seen.add(key)
        assert flags == {EXPECTED_RULE[p] for p in case.invoice.problems}, case.file_name
