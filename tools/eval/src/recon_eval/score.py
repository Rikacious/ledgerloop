"""Pair exceptions with ground-truth anomalies and compute precision and recall per type.

An exception and an anomaly are the same finding when they have the same type and the same
*identity*: the reference that names the affected entity for that type (DOCUMENTATION §12).

| Type                                   | Identity                          |
|----------------------------------------|-----------------------------------|
| missing_settlement, partial_payment,   | payment_id                        |
| excess_fee, delayed_settlement         |                                   |
| duplicate_refund                       | txn_id (the duplicate refund line)|
| batch_mismatch                         | settlement_id                     |
| orphan_bank_credit                     | bank_date, amount, bank_ref       |

Orphan credits have no id of their own, so they are identified by what the bank shows.
"""

import csv
from collections import Counter
from dataclasses import dataclass, field
from pathlib import Path

# The anomaly types the generator injects, in report order.
SCORED_TYPES = (
    "missing_settlement",
    "partial_payment",
    "excess_fee",
    "delayed_settlement",
    "duplicate_refund",
    "batch_mismatch",
    "orphan_bank_credit",
)


@dataclass(frozen=True, slots=True)
class Finding:
    kind: str
    identity: str
    delta_paise: int


def identity(
    kind: str,
    *,
    payment_id: str = "",
    txn_id: str = "",
    settlement_id: str = "",
    bank_date: str = "",
    bank_ref: str = "",
    delta_paise: int = 0,
) -> str:
    if kind == "duplicate_refund":
        return txn_id
    if kind == "batch_mismatch":
        return settlement_id
    if kind == "orphan_bank_credit":
        return f"{bank_date}|{delta_paise}|{bank_ref}"
    return payment_id


def load_truth(path: Path) -> list[Finding]:
    with path.open(newline="", encoding="utf-8") as f:
        return [
            Finding(
                row["anomaly_type"],
                identity(
                    row["anomaly_type"],
                    payment_id=row["payment_id"],
                    txn_id=row["txn_id"],
                    settlement_id=row["settlement_id"],
                    bank_date=row["bank_date"],
                    bank_ref=row["bank_ref"],
                    delta_paise=int(row["delta_paise"]),
                ),
                int(row["delta_paise"]),
            )
            for row in csv.DictReader(f)
        ]


def from_exception(e: dict) -> Finding:
    """An exception as `GET /recon-runs/{id}/exceptions` returns it."""

    def text(name: str) -> str:
        return e.get(name) or ""

    delta = int(e["delta_paise"])
    return Finding(
        e["kind"],
        identity(
            e["kind"],
            payment_id=text("payment_id"),
            txn_id=text("txn_id"),
            settlement_id=text("settlement_id"),
            bank_date=text("bank_date"),
            bank_ref=text("bank_ref"),
            delta_paise=delta,
        ),
        delta,
    )


@dataclass(slots=True)
class TypeScore:
    kind: str
    injected: int = 0
    raised: int = 0
    tp: int = 0
    # True positives whose ₹ delta equals the ground truth exactly.
    delta_exact: int = 0

    @property
    def fp(self) -> int:
        return self.raised - self.tp

    @property
    def fn(self) -> int:
        return self.injected - self.tp

    @property
    def precision(self) -> float | None:
        """None when nothing was raised: precision is undefined, not 100%."""
        return self.tp / self.raised if self.raised else None

    @property
    def recall(self) -> float | None:
        """None when nothing was injected: recall is undefined, not 100%."""
        return self.tp / self.injected if self.injected else None


@dataclass(slots=True)
class Report:
    types: list[TypeScore]
    overall: TypeScore
    # Exceptions of kinds the generator never injects (e.g. missing_payout).
    unscored: dict[str, int] = field(default_factory=dict)


def score(truth: list[Finding], raised: list[Finding]) -> Report:
    by_type = {k: TypeScore(k) for k in SCORED_TYPES}
    unscored: Counter[str] = Counter()

    expected: dict[tuple[str, str], int] = {}
    for t in truth:
        by_type[t.kind].injected += 1
        expected[(t.kind, t.identity)] = t.delta_paise

    seen: set[tuple[str, str]] = set()
    for r in raised:
        if r.kind not in by_type:
            unscored[r.kind] += 1
            continue
        s = by_type[r.kind]
        s.raised += 1
        key = (r.kind, r.identity)
        # A second exception for the same finding is a false positive, not a second hit.
        if key in expected and key not in seen:
            seen.add(key)
            s.tp += 1
            if expected[key] == r.delta_paise:
                s.delta_exact += 1

    types = list(by_type.values())
    overall = TypeScore(
        "overall",
        injected=sum(s.injected for s in types),
        raised=sum(s.raised for s in types),
        tp=sum(s.tp for s in types),
        delta_exact=sum(s.delta_exact for s in types),
    )
    return Report(types, overall, dict(sorted(unscored.items())))
