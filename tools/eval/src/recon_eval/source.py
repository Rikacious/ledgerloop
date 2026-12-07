"""Where exceptions come from: the recon-engine API (decision 15) or a saved JSON file."""

import json
import urllib.parse
import urllib.request
from pathlib import Path

PAGE_SIZE = 10_000
TIMEOUT_SECONDS = 60


def _get_json(url: str) -> dict:
    with urllib.request.urlopen(url, timeout=TIMEOUT_SECONDS) as response:
        return json.load(response)


def fetch_exceptions(api: str, run_id: int) -> list[dict]:
    """Every exception of a run, following the keyset cursor (`next_after_id`)."""
    base = f"{api.rstrip('/')}/recon-runs/{run_id}/exceptions"
    exceptions: list[dict] = []
    after = 0
    while True:
        query = urllib.parse.urlencode({"limit": PAGE_SIZE, "after_id": after})
        page = _get_json(f"{base}?{query}")
        exceptions.extend(page["exceptions"])
        if page.get("next_after_id") is None:
            return exceptions
        after = page["next_after_id"]


def load_exceptions(path: Path) -> list[dict]:
    """A JSON file holding either a list of exceptions or one API page."""
    data = json.loads(path.read_text(encoding="utf-8"))
    return data["exceptions"] if isinstance(data, dict) else data
