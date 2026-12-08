"""Where results come from: the recon-engine API (decision 15) or a saved JSON file."""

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


def fetch_batch_matches(api: str, run_id: int) -> list[dict]:
    """Every batch -> bank match of a run (GET /matches?type=batch), following `next_after`."""
    base = f"{api.rstrip('/')}/matches"
    matches: list[dict] = []
    after = ""
    while True:
        params = {"run_id": run_id, "type": "batch", "limit": PAGE_SIZE}
        if after:
            params["after"] = after
        page = _get_json(f"{base}?{urllib.parse.urlencode(params)}")
        matches.extend(page["matches"])
        if page.get("next_after") is None:
            return matches
        after = page["next_after"]


def fetch_payable_matches(api: str, run_id: int) -> list[dict]:
    """Every payable -> debit match of a run (GET /matches?type=payable), following
    `next_after`. A combined payment appears once per payable."""
    base = f"{api.rstrip('/')}/matches"
    matches: list[dict] = []
    after = ""
    while True:
        params = {"run_id": run_id, "type": "payable", "limit": PAGE_SIZE}
        if after:
            params["after"] = after
        page = _get_json(f"{base}?{urllib.parse.urlencode(params)}")
        matches.extend(page["matches"])
        if page.get("next_after") is None:
            return matches
        after = page["next_after"]


def fetch_daily(api: str, run_id: int) -> dict:
    """GET /reports/daily for a run: per-day matched and eligible counts, ₹ at risk."""
    query = urllib.parse.urlencode({"run_id": run_id})
    return _get_json(f"{api.rstrip('/')}/reports/daily?{query}")


def load_exceptions(path: Path) -> list[dict]:
    """A JSON file holding either a list of exceptions or one API page."""
    data = json.loads(path.read_text(encoding="utf-8"))
    return data["exceptions"] if isinstance(data, dict) else data
