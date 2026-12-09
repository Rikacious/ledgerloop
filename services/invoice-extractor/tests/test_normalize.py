"""The normalisation step between the model and the GST rules (extract/normalize.py).

The two slips it fixes were measured on the local model (DOCUMENTATION §13): dates copied as
printed, and CGST/SGST filled on inter-state invoices that print only IGST. The tests that
matter most are the ones showing what it must *not* do: hide a supplier's wrong tax split,
touch a scan, or overwrite a reviewer's correction.
"""

import asyncio
from datetime import date
from pathlib import Path

from hypothesis import given
from hypothesis import strategies as st

from invoice_extractor.extract.cache import MemoryCache
from invoice_extractor.extract.fake import FakeProvider, extraction_from_truth, with_read
from invoice_extractor.extract.normalize import day_first_date, normalize_extraction
from invoice_extractor.extract.pipeline import Extractor
from invoice_extractor.extract.ratelimit import RateLimiter
from invoice_extractor.extract.schema import InvoiceExtraction

PDF = "application/pdf"


def run_pipeline(invoice_dir: Path, r: dict, x: InvoiceExtraction):
    ex = Extractor(
        FakeProvider(lambda d, m: x), MemoryCache(), RateLimiter(4, 1_000), paise_per_usd=8_800
    )
    data = (invoice_dir / r["file"]).read_bytes()
    return asyncio.run(ex.run(data, r["media_type"]))


def copy_igst_into_cgst_sgst(x: InvoiceExtraction) -> InvoiceExtraction:
    """The local model's slip: the IGST amount also returned as CGST and SGST."""
    lines = [li.model_copy(update={"cgst": li.igst, "sgst": li.igst}) for li in x.lines]
    return x.model_copy(
        update={"lines": lines, "cgst_total": x.igst_total, "sgst_total": x.igst_total}
    )


def pick(truth, *, media_type: str, supply: str, problems: list[str]) -> dict:
    return next(
        r
        for r in truth
        if r["media_type"] == media_type
        and r["supply_type"] == supply
        and r["problems"] == problems
    )


# --- dates --------------------------------------------------------------------------------


def test_printed_dates_are_read_day_first() -> None:
    for text in ("02/11/2026", "02-11-2026", "02.11.2026", "2/11/2026", "02 Nov 2026",
                 "02-Nov-2026", "2 November, 2026", "02 NOV 2026", "2026-11-02"):  # fmt: skip
        assert day_first_date(text) == date(2026, 11, 2), text


def test_ambiguous_or_impossible_dates_stay_unreadable() -> None:
    for text in ("02/11/26", "31/02/2026", "13/13/2026", "02/11-2026", "02 Smarch 2026",
                 "Nov 02 2026", "2026/11/02", "", "today"):  # fmt: skip
        assert day_first_date(text) is None, text


@given(st.dates(min_value=date(1990, 1, 1), max_value=date(2099, 12, 31)))
def test_every_printed_form_round_trips(d: date) -> None:
    for fmt in ("%d/%m/%Y", "%d-%m-%Y", "%d.%m.%Y", "%d %b %Y", "%d %B %Y", "%Y-%m-%d"):
        assert day_first_date(d.strftime(fmt)) == d


def test_every_generated_date_layout_passes_once_read_day_first(invoice_dir, truth) -> None:
    """The model copying the printed date no longer sends a clean invoice to review."""
    clean = [r for r in truth if not r["problems"] and r["media_type"] == PDF]
    for r in clean:
        printed = r["invoice_date_text"]
        x = with_read(extraction_from_truth(r), "invoice_date", printed, evidence=printed)
        out = run_pipeline(invoice_dir, r, x)
        assert out.status == "extracted", (r["file"], printed, out.reasons)
        assert out.fields.invoice_date.value == r["invoice_date"]
        assert out.extraction.invoice_date.value == printed  # the model's output is kept


# --- tax heads ----------------------------------------------------------------------------


def test_unprinted_heads_are_cleared_on_a_pdf(invoice_dir, truth) -> None:
    r = pick(truth, media_type=PDF, supply="inter_state", problems=[])
    x = copy_igst_into_cgst_sgst(extraction_from_truth(r))
    out = run_pipeline(invoice_dir, r, x)
    assert out.status == "extracted", out.reasons
    assert out.invoice.cgst_total_paise == out.invoice.sgst_total_paise == 0
    assert out.invoice.igst_total_paise == r["totals"]["igst"]["paise"]
    fields = {c.field for c in out.changes}
    n = len(r["lines"])
    assert fields == {"cgst_total", "sgst_total"} | {
        f"lines[{i}].{h}" for i in range(1, n + 1) for h in ("cgst", "sgst")
    }
    assert out.extraction.cgst_total.value is not None  # the model's output is kept


def test_a_wrong_tax_split_still_fails_its_rule(invoice_dir, truth) -> None:
    """The supplier printed CGST + SGST on an inter-state supply: those labels are on the page,
    so nothing printed is cleared and `tax_heads` still fails. A made-up IGST is cleared."""
    r = pick(truth, media_type=PDF, supply="inter_state", problems=["wrong_tax_split"])
    perfect = extraction_from_truth(r)
    out = run_pipeline(invoice_dir, r, perfect)
    assert out.changes == []
    assert ("rule_failed", "tax_heads") in {(x.code, x.field) for x in out.reasons}

    plus_igst = with_read(perfect, "igst_total", perfect.cgst_total.value)
    out = run_pipeline(invoice_dir, r, plus_igst)
    assert [c.field for c in out.changes] == ["igst_total"]
    assert ("rule_failed", "tax_heads") in {(x.code, x.field) for x in out.reasons}


def test_scans_are_never_changed(invoice_dir, truth) -> None:
    r = pick(truth, media_type="image/jpeg", supply="inter_state", problems=[])
    out = run_pipeline(invoice_dir, r, copy_igst_into_cgst_sgst(extraction_from_truth(r)))
    assert out.changes == []
    assert out.status == "needs_review"
    assert ("rule_failed", "tax_heads") in {(x.code, x.field) for x in out.reasons}


def test_reviewer_corrections_and_headless_text_are_left_alone(truth) -> None:
    r = pick(truth, media_type=PDF, supply="inter_state", problems=[])
    x = with_read(copy_igst_into_cgst_sgst(extraction_from_truth(r)), "invoice_date", "02/11/2026")
    text = "TAX INVOICE ... IGST @18% ... Grand Total"

    _, changes = normalize_extraction(x, text)
    assert changes  # the baseline: there is something to normalise

    skip = frozenset({"invoice_date", "cgst_total", "sgst_total", "lines"})
    same, changes = normalize_extraction(x, text, skip)
    assert changes == [] and same == x

    _, changes = normalize_extraction(x, "TAX INVOICE ... Total 1,000.00")
    assert [c.field for c in changes] == ["invoice_date"]  # no head named: none cleared
