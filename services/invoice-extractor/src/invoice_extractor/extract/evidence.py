"""Evidence check: was the value really on the page?

A PDF with a text layer lets code verify the model. For each key field the model's evidence
must occur in the PDF's text, and a verbatim field's value (GSTIN, invoice number, amount)
must occur in its evidence. Both comparisons ignore case and all whitespace, since text
extraction splits and joins lines unpredictably.

This catches a value the model made up or read from the wrong place. It can't help with
photos or scanned PDFs (no text layer): those rely on the model's confidence alone.
"""

import io
import logging

from pypdf import PdfReader
from pypdf.errors import PdfReadError

from invoice_extractor.extract.schema import KEY_FIELDS, VERBATIM_FIELDS, InvoiceExtraction

log = logging.getLogger(__name__)


def squash(text: str) -> str:
    return "".join(text.split()).lower()


def pdf_text(data: bytes) -> str | None:
    """The text layer of every page, or None if there is none (a scan) or it can't be read."""
    try:
        reader = PdfReader(io.BytesIO(data))
        text = "\n".join(page.extract_text() or "" for page in reader.pages)
    except (PdfReadError, ValueError, KeyError) as e:
        log.warning("pdf text layer unreadable: %s", e)
        return None
    return text if text.strip() else None


def evidence_misses(
    extraction: InvoiceExtraction, text: str, skip: frozenset[str] = frozenset()
) -> list[tuple[str, str]]:
    """(field, why) for each key field whose evidence doesn't hold up against the text.
    `skip`: fields a reviewer has corrected or confirmed; the reviewer is their evidence."""
    page = squash(text)
    misses = []
    for name in KEY_FIELDS:
        read = getattr(extraction, name)
        if read.value is None or name in skip:
            continue
        if not read.evidence or not squash(read.evidence):
            misses.append((name, "no evidence given"))
        elif squash(read.evidence) not in page:
            misses.append((name, f"evidence {read.evidence!r} is not in the PDF text"))
        elif name in VERBATIM_FIELDS and squash(read.value) not in squash(read.evidence):
            misses.append((name, f"value {read.value!r} is not in its evidence {read.evidence!r}"))
    return misses
