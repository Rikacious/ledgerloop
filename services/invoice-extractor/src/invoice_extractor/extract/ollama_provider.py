"""A local vision model served by Ollama as the extraction provider (decision 38).

No API key, no per-token charge: the model runs on this machine. One `POST /api/chat` per
invoice, `stream: false`:
- `format` is the same JSON schema Claude gets (`schema.py`), so Ollama constrains decoding to
  it; `temperature` 0 (and a fixed seed) so a re-run gives the same answer;
- Ollama takes text and images, not PDFs. A PDF is sent as its **text layer** (pypdf, the same
  text the evidence check uses) **plus each page rendered as a PNG** (pypdfium2): the text
  gives exact characters, the image gives the layout (which number sits in which column).
  A JPEG/PNG scan is sent as it is.

The model name is recorded as `ollama/<name>`, which `cost.py` prices at zero.
"""

import base64
import io
import json
import time

import httpx
import pypdfium2

from invoice_extractor.extract.evidence import pdf_text
from invoice_extractor.extract.prompt import SYSTEM_PROMPT, USER_TEXT
from invoice_extractor.extract.provider import Hop, ProviderError, ProviderResult
from invoice_extractor.extract.schema import InvoiceExtraction, response_schema

LOCAL_PREFIX = "ollama/"

# Ollama gets the page as text and images instead of the PDF itself, so the prompt says so.
TEXT_LAYER_NOTE = (
    "The PDF's text layer is below, followed by an image of each page. Copy characters from "
    "the text layer; use the images to see which value belongs to which label or column.\n\n"
    "--- text layer ---\n"
)


def render_pages(data: bytes, dpi: int) -> list[bytes]:
    """Every page of a PDF as PNG bytes, at `dpi`."""
    pdf = pypdfium2.PdfDocument(data)
    try:
        pages = []
        for i in range(len(pdf)):
            image = pdf[i].render(scale=dpi / 72).to_pil()
            buf = io.BytesIO()
            image.save(buf, format="PNG")
            pages.append(buf.getvalue())
        return pages
    finally:
        pdf.close()


def user_message(data: bytes, media_type: str, dpi: int) -> dict:
    if media_type == "application/pdf":
        text = pdf_text(data)
        images = render_pages(data, dpi)
        content = TEXT_LAYER_NOTE + (text or "(none)") + "\n--- end ---\n\n" + USER_TEXT
    elif media_type in ("image/jpeg", "image/png"):
        images = [data]
        content = USER_TEXT
    else:
        raise ValueError(f"unsupported media type {media_type}")
    return {
        "role": "user",
        "content": content,
        "images": [base64.standard_b64encode(i).decode("ascii") for i in images],
    }


def request_body(
    name: str, data: bytes, media_type: str, *, dpi: int, num_ctx: int, num_predict: int
) -> dict:
    return {
        "model": name,
        "messages": [
            {"role": "system", "content": SYSTEM_PROMPT},
            user_message(data, media_type, dpi),
        ],
        "format": response_schema(),
        "stream": False,
        "options": {
            "temperature": 0,
            "seed": 0,
            "num_ctx": num_ctx,
            "num_predict": num_predict,
        },
        "keep_alive": "30m",  # keep the model loaded between invoices of an eval run
    }


class OllamaProvider:
    def __init__(
        self,
        name: str,
        *,
        base_url: str = "http://localhost:11434",
        client: httpx.AsyncClient | None = None,
        dpi: int = 110,
        num_ctx: int = 16_384,
        num_predict: int = 8_192,
        timeout_secs: float = 600,
    ) -> None:
        self.name = name
        self.model = LOCAL_PREFIX + name
        self.base_url = base_url.rstrip("/")
        self.dpi = dpi
        self.num_ctx = num_ctx
        self.num_predict = num_predict
        # A 7B model partly on the CPU can take minutes on a long invoice: a generous timeout.
        self.client = client or httpx.AsyncClient(timeout=httpx.Timeout(timeout_secs, connect=5))

    async def extract(self, data: bytes, media_type: str) -> ProviderResult:
        body = request_body(
            self.name,
            data,
            media_type,
            dpi=self.dpi,
            num_ctx=self.num_ctx,
            num_predict=self.num_predict,
        )
        started = time.perf_counter()
        try:
            resp = await self.client.post(f"{self.base_url}/api/chat", json=body)
        except httpx.TimeoutException as e:
            raise ProviderError("unavailable", "Ollama timed out", self.model) from e
        except httpx.TransportError as e:
            raise ProviderError(
                "unavailable", f"Ollama not reachable at {self.base_url}", self.model
            ) from e
        latency_ms = round((time.perf_counter() - started) * 1000)

        if resp.status_code != 200:
            detail = _error_text(resp)
            if resp.status_code == 404 or "not found" in detail.lower():
                raise ProviderError(
                    "config",
                    f"model not available: run `ollama pull {self.name}` ({detail})",
                    self.model,
                )
            kind = "unavailable" if resp.status_code >= 500 else "config"
            raise ProviderError(kind, f"HTTP {resp.status_code}: {detail}", self.model)

        reply = resp.json()
        hops = (
            Hop(
                model=self.model,
                input_tokens=int(reply.get("prompt_eval_count") or 0),
                output_tokens=int(reply.get("eval_count") or 0),
            ),
        )
        done_reason = reply.get("done_reason") or ""
        # The docs list no enum for done_reason; llama.cpp's "length" means num_predict was hit.
        if done_reason == "length" or hops[0].output_tokens >= self.num_predict:
            raise ProviderError(
                "truncated",
                f"stopped at num_predict={self.num_predict}",
                self.model,
                hops,
                latency_ms,
            )
        text = (reply.get("message") or {}).get("content") or ""
        try:
            extraction = InvoiceExtraction.model_validate_json(text)
        except ValueError as e:
            raise ProviderError("invalid_output", str(e)[:500], self.model, hops, latency_ms) from e
        return ProviderResult(
            extraction=extraction,
            model=self.model,
            served_model=self.model,
            hops=hops,
            latency_ms=latency_ms,
            stop_reason=done_reason,
        )


def _error_text(resp: httpx.Response) -> str:
    try:
        return str(resp.json().get("error") or resp.text)[:300]
    except (json.JSONDecodeError, AttributeError):
        return resp.text[:300]
