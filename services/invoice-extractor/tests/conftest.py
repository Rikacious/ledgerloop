"""Shared fixtures: a small generated invoice set (PDFs, scans and the answer key) on disk."""

import json
from pathlib import Path

import pytest

from datagen.invoices.cli import main as datagen_invoices


@pytest.fixture(scope="session")
def invoice_dir(tmp_path_factory) -> Path:
    out = tmp_path_factory.mktemp("invoices")
    assert (
        datagen_invoices(
            [
                "--count",
                "30",
                "--per-problem",
                "2",
                "--scan-rate",
                "0.3",
                "--seed",
                "7",
                "--out",
                str(out),
            ]
        )
        == 0
    )
    return out


@pytest.fixture(scope="session")
def truth(invoice_dir: Path) -> list[dict]:
    lines = (invoice_dir / "invoices_truth.jsonl").read_text("utf-8").splitlines()
    return [json.loads(line) for line in lines]
