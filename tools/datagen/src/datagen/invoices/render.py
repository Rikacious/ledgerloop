"""Renders an invoice as a PDF (reportlab) or as a degraded scan (JPEG).

Five layouts vary what an extractor has to cope with: where the parties and totals sit,
how dates and amounts are written, portrait vs landscape, and a two-page invoice.
PDFs are written with reportlab's `invariant` mode, so the same invoice gives the same bytes.
"""

import io
import random

import pypdfium2 as pdfium
from PIL import Image, ImageDraw, ImageFilter
from reportlab.lib.pagesizes import A4, landscape
from reportlab.pdfgen.canvas import Canvas

from datagen.invoices.generate import LINES_PER_PAGE
from datagen.invoices.gstin import STATE_CODES
from datagen.invoices.model import Invoice, LineItem
from datagen.money import format_rupees

_MONTHS = ("Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec")

# How each layout writes dates and money. The truth file records exactly these strings.
DATE_FORMATS = {
    "classic": "%d/%m/%Y",
    "minimal": "%d-%m-%Y",
    "two_column": "named",  # 07 Nov 2026
    "landscape": "%d/%m/%Y",
    "long": "%d.%m.%Y",
}
INDIAN_GROUPING = {"classic": True, "minimal": False, "two_column": True, "landscape": True}


def date_text(inv: Invoice) -> str:
    fmt = DATE_FORMATS[inv.layout]
    d = inv.invoice_date
    if fmt == "named":
        return f"{d.day:02d} {_MONTHS[d.month - 1]} {d.year}"
    return d.strftime(fmt)


def money_text(inv: Invoice, paise: int) -> str:
    return format_rupees(paise, indian_grouping=INDIAN_GROUPING.get(inv.layout, True))


def place_of_supply_text(inv: Invoice) -> str:
    return f"{STATE_CODES[inv.place_of_supply]} ({inv.place_of_supply})"


def render_pdf(inv: Invoice) -> bytes:
    buf = io.BytesIO()
    size = landscape(A4) if inv.layout == "landscape" else A4
    c = Canvas(buf, pagesize=size, invariant=1)
    c.setTitle(f"Tax Invoice {inv.invoice_no}")
    _LAYOUTS[inv.layout](c, inv, size)
    c.save()
    return buf.getvalue()


def render_scan(pdf: bytes, rng: random.Random) -> bytes:
    """Page 1 of the PDF as a photo-like JPEG: lower resolution, slight rotation, speckle
    noise, blur, grey, and JPEG artefacts. Deterministic for a given rng state."""
    doc = pdfium.PdfDocument(pdf)
    dpi = rng.choice((110, 130, 150))
    img = doc[0].render(scale=dpi / 72).to_pil().convert("L")
    doc.close()
    img = img.rotate(rng.uniform(-3.0, 3.0), expand=True, fillcolor=255, resample=Image.BICUBIC)
    draw = ImageDraw.Draw(img)
    w, h = img.size
    for _ in range(w * h // 400):
        x, y = rng.randrange(w), rng.randrange(h)
        draw.point((x, y), fill=rng.randrange(80, 200))
    img = img.filter(ImageFilter.GaussianBlur(radius=rng.choice((0.4, 0.6, 0.8))))
    out = io.BytesIO()
    img.save(out, format="JPEG", quality=rng.choice((55, 65, 75)))
    return out.getvalue()


# --- layouts -----------------------------------------------------------------------------


def _party_block(c: Canvas, x: float, y: float, title: str, inv: Invoice, who: str) -> float:
    p = inv.supplier if who == "supplier" else inv.buyer
    c.setFont("Helvetica-Bold", 9)
    c.drawString(x, y, title)
    c.setFont("Helvetica", 9)
    c.drawString(x, y - 12, p.name)
    c.drawString(x, y - 24, p.address)
    c.drawString(x, y - 36, f"GSTIN: {p.gstin}")
    c.drawString(x, y - 48, f"State: {STATE_CODES[p.state_code]} ({p.state_code})")
    return y - 60


def _columns(inv: Invoice) -> list[str]:
    tax_cols = ["IGST"] if inv.igst_total_paise and not inv.cgst_total_paise else ["CGST", "SGST"]
    return ["#", "Description", "HSN/SAC", "Qty", "Rate", "Taxable", "GST %", *tax_cols, "Amount"]


def _row(inv: Invoice, n: int, li: LineItem) -> list[str]:
    m = lambda p: money_text(inv, p)  # noqa: E731
    tax = [m(li.igst_paise)] if "IGST" in _columns(inv) else [m(li.cgst_paise), m(li.sgst_paise)]
    return [
        str(n),
        li.description,
        li.hsn,
        str(li.qty),
        m(li.unit_price_paise),
        m(li.taxable_paise),
        f"{li.rate_pct}%",
        *tax,
        m(li.taxable_paise + li.tax_paise),
    ]


def _table(c: Canvas, inv: Invoice, x: float, y: float, width: float, lines, start_n: int):
    cols = _columns(inv)
    # Relative widths: the description column takes the slack.
    weights = {"#": 2, "Description": 14, "HSN/SAC": 5, "Qty": 3, "GST %": 4}
    total_w = sum(weights.get(col, 6) for col in cols)
    xs, cx = [], x
    for col in cols:
        xs.append(cx)
        cx += width * weights.get(col, 6) / total_w
    c.setFont("Helvetica-Bold", 8)
    for col, cx in zip(cols, xs, strict=True):
        c.drawString(cx + 2, y, col)
    c.line(x, y - 4, x + width, y - 4)
    c.setFont("Helvetica", 8)
    for i, li in enumerate(lines):
        y -= 15
        for text, cx in zip(_row(inv, start_n + i, li), xs, strict=True):
            c.drawString(cx + 2, y, text)
    c.line(x, y - 6, x + width, y - 6)
    return y - 20


def _totals_block(c: Canvas, inv: Invoice, x: float, y: float, label_x: float) -> float:
    rows = [("Taxable value", inv.taxable_total_paise)]
    if inv.cgst_total_paise or inv.sgst_total_paise:
        rows += [("CGST", inv.cgst_total_paise), ("SGST", inv.sgst_total_paise)]
    if inv.igst_total_paise:
        rows.append(("IGST", inv.igst_total_paise))
    rows += [("Round off", inv.round_off_paise), ("Grand total", inv.grand_total_paise)]
    for label, paise in rows:
        c.setFont("Helvetica-Bold" if label == "Grand total" else "Helvetica", 9)
        c.drawString(label_x, y, label)
        c.drawRightString(x, y, money_text(inv, paise))
        y -= 13
    return y


def _header_meta(c: Canvas, inv: Invoice, x: float, y: float) -> None:
    c.setFont("Helvetica", 9)
    c.drawString(x, y, f"Invoice No: {inv.invoice_no}")
    c.drawString(x, y - 12, f"Invoice Date: {date_text(inv)}")
    c.drawString(x, y - 24, f"Place of Supply: {place_of_supply_text(inv)}")


def _classic(c: Canvas, inv: Invoice, size) -> None:
    w, h = size
    c.setFont("Helvetica-Bold", 16)
    c.drawCentredString(w / 2, h - 50, "TAX INVOICE")
    _party_block(c, 40, h - 85, "Supplier", inv, "supplier")
    _header_meta(c, inv, w - 230, h - 85)
    _party_block(c, 40, h - 160, "Bill To", inv, "buyer")
    y = _table(c, inv, 40, h - 240, w - 80, inv.lines, 1)
    _totals_block(c, inv, w - 40, y, w - 200)
    c.setFont("Helvetica-Oblique", 8)
    c.drawString(40, 50, "Amounts in INR. This is a computer generated invoice.")


def _minimal(c: Canvas, inv: Invoice, size) -> None:
    w, h = size
    c.setFont("Helvetica-Bold", 13)
    c.drawString(40, h - 50, inv.supplier.name)
    c.setFont("Helvetica", 9)
    c.drawString(40, h - 64, f"{inv.supplier.address}  |  GSTIN {inv.supplier.gstin}")
    c.drawString(40, h - 92, f"Tax Invoice {inv.invoice_no}  dated {date_text(inv)}")
    c.drawString(40, h - 104, f"To: {inv.buyer.name}, GSTIN {inv.buyer.gstin}")
    c.drawString(40, h - 116, f"Place of supply: {place_of_supply_text(inv)}")
    y = _table(c, inv, 40, h - 150, w - 80, inv.lines, 1)
    _totals_block(c, inv, w - 40, y, w - 200)


def _two_column(c: Canvas, inv: Invoice, size) -> None:
    w, h = size
    c.setFont("Helvetica-Bold", 14)
    c.drawString(40, h - 50, "GST INVOICE")
    _header_meta(c, inv, 40, h - 72)
    _party_block(c, 40, h - 120, "Billed by", inv, "supplier")
    _party_block(c, w / 2 + 10, h - 120, "Billed to", inv, "buyer")
    y = _table(c, inv, 40, h - 200, w - 80, inv.lines, 1)
    c.setFont("Helvetica-Bold", 9)
    c.drawString(40, y, "Summary")
    _totals_block(c, inv, 240, y - 14, 40)


def _landscape(c: Canvas, inv: Invoice, size) -> None:
    w, h = size
    c.setFont("Helvetica-Bold", 15)
    c.drawString(40, h - 45, "TAX INVOICE")
    _party_block(c, 40, h - 75, "From", inv, "supplier")
    _party_block(c, 330, h - 75, "To", inv, "buyer")
    _header_meta(c, inv, w - 240, h - 75)
    y = _table(c, inv, 40, h - 160, w - 80, inv.lines, 1)
    _totals_block(c, inv, w - 40, y, w - 220)


def _long(c: Canvas, inv: Invoice, size) -> None:
    w, h = size
    pages = [inv.lines[i : i + LINES_PER_PAGE] for i in range(0, len(inv.lines), LINES_PER_PAGE)]
    for p, chunk in enumerate(pages):
        if p == 0:
            c.setFont("Helvetica-Bold", 16)
            c.drawCentredString(w / 2, h - 50, "TAX INVOICE")
            _party_block(c, 40, h - 85, "Supplier", inv, "supplier")
            _header_meta(c, inv, w - 230, h - 85)
            _party_block(c, 40, h - 160, "Recipient", inv, "buyer")
            top = h - 240
        else:
            c.setFont("Helvetica", 9)
            c.drawString(40, h - 50, f"Invoice No: {inv.invoice_no} (continued)")
            top = h - 80
        y = _table(c, inv, 40, top, w - 80, chunk, 1 + p * LINES_PER_PAGE)
        c.setFont("Helvetica", 8)
        c.drawRightString(w - 40, 40, f"Page {p + 1} of {len(pages)}")
        if p < len(pages) - 1:
            c.showPage()
    _totals_block(c, inv, w - 40, y, w - 200)


_LAYOUTS = {
    "classic": _classic,
    "minimal": _minimal,
    "two_column": _two_column,
    "landscape": _landscape,
    "long": _long,
}
