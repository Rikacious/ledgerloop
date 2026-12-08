"""Writes the invoice files and `invoices_truth.jsonl`, the answer key for the extractor eval.

Each truth record holds what is printed on the invoice: every amount both as the exact text
the layout shows and as integer paise, so the eval can score the extractor's reading of the
text and its parsing separately. On an invoice with an injected problem the record shows the
printed (wrong) value, because that is what a correct extraction returns; `problems` says
which GST rule the validator should then flag.
"""

import json
import random
from dataclasses import asdict
from pathlib import Path

import pypdfium2 as pdfium

from datagen.invoices.generate import InvoiceCase
from datagen.invoices.model import Invoice, financial_year
from datagen.invoices.render import date_text, money_text, render_pdf, render_scan

TRUTH_FILE = "invoices_truth.jsonl"


def _amount(inv: Invoice, paise: int) -> dict:
    return {"text": money_text(inv, paise), "paise": paise}


def truth_record(case: InvoiceCase, pages: int) -> dict:
    inv = case.invoice
    return {
        "file": case.file_name,
        "media_type": case.media_type,
        "layout": inv.layout,
        "pages": pages,
        "problems": list(inv.problems),
        "invoice_no": inv.invoice_no,
        "invoice_date": inv.invoice_date.isoformat(),
        "invoice_date_text": date_text(inv),
        "financial_year": financial_year(inv.invoice_date),
        "supplier": asdict(inv.supplier),
        "buyer": asdict(inv.buyer),
        "place_of_supply": inv.place_of_supply,
        "supply_type": "inter_state" if inv.inter_state else "intra_state",
        "lines": [
            {
                "description": li.description,
                "hsn": li.hsn,
                "qty": li.qty,
                "rate_pct": li.rate_pct,
                "unit_price": _amount(inv, li.unit_price_paise),
                "taxable": _amount(inv, li.taxable_paise),
                "cgst": _amount(inv, li.cgst_paise),
                "sgst": _amount(inv, li.sgst_paise),
                "igst": _amount(inv, li.igst_paise),
            }
            for li in inv.lines
        ],
        "totals": {
            "taxable": _amount(inv, inv.taxable_total_paise),
            "cgst": _amount(inv, inv.cgst_total_paise),
            "sgst": _amount(inv, inv.sgst_total_paise),
            "igst": _amount(inv, inv.igst_total_paise),
            "round_off": _amount(inv, inv.round_off_paise),
            "grand_total": _amount(inv, inv.grand_total_paise),
        },
    }


def write_invoices(cases: list[InvoiceCase], out: Path, seed: int) -> None:
    """Write each case as a PDF or a scanned JPEG, plus the truth file. A scan's degradation
    draws from its own rng (seed, file number), so changing one invoice leaves the others'
    bytes alone."""
    out.mkdir(parents=True, exist_ok=True)
    with (out / TRUTH_FILE).open("w", encoding="utf-8", newline="\n") as truth:
        for i, case in enumerate(cases, start=1):
            pdf = render_pdf(case.invoice)
            doc = pdfium.PdfDocument(pdf)
            pages = len(doc)
            doc.close()
            if case.media_type == "image/jpeg":
                data = render_scan(pdf, random.Random(seed * 100_003 + i))
                pages = 1  # a scan is page 1 only; the generator never scans a long invoice
            else:
                data = pdf
            (out / case.file_name).write_bytes(data)
            truth.write(json.dumps(truth_record(case, pages), ensure_ascii=False) + "\n")
