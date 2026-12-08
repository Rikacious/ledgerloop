"""Score stage 5 (payables <-> bank debits, DOCUMENTATION §7.10) against `payments_truth.csv`.

    uv run payables-eval --truth data/payments/payments_truth.csv \\
        --api http://localhost:8080 --run-id 7 [--json out.json]

Two questions:
1. Matching: for each payable the answer key says should be paid, did the run pair it with
   the same debit(s), by the expected method? A match to the wrong debit, a match the key
   doesn't have, and a payable left unmatched are each counted.
2. Exceptions: precision and recall per stage 5 kind. A payable-level exception is identified
   by its bill key (GSTIN/FY/invoice number), a debit-level one by its bank reference.
"""

import argparse
import csv
import json
import sys
from collections import Counter
from dataclasses import dataclass, field
from datetime import date
from pathlib import Path

from recon_eval.report import _pct
from recon_eval.score import Finding, TypeScore
from recon_eval.source import fetch_exceptions, fetch_payable_matches

METHODS = ("reference", "amount", "tds", "combined")
KINDS = ("overdue_payable", "payment_mismatch", "duplicate_payment", "unexplained_debit")
PAYABLE_KINDS = ("overdue_payable", "payment_mismatch")

Paid = tuple[str, frozenset[str]]  # (method, bank refs)


@dataclass
class PaymentTruth:
    payables: int
    matches: dict[str, Paid]  # bill key -> expected payment
    exceptions: list[Finding]


def financial_year(d: date) -> str:
    start = d.year if d.month >= 4 else d.year - 1
    return f"{start}-{(start + 1) % 100:02d}"


def load_payment_truth(path: Path) -> PaymentTruth:
    truth = PaymentTruth(0, {}, [])
    with path.open(newline="", encoding="utf-8") as f:
        for r in csv.DictReader(f):
            bill = f"{r['supplier_gstin']}/{r['financial_year']}/{r['invoice_no']}"
            delta = int(r["delta_paise"])
            if r["record"] == "payable":
                truth.payables += 1
                if r["method"]:
                    truth.matches[bill] = (r["method"], frozenset(r["bank_refs"].split(";")))
                if r["exception"]:
                    truth.exceptions.append(Finding(r["exception"], bill, delta))
            else:
                truth.exceptions.append(Finding(r["exception"], r["bank_refs"], delta))
    return truth


def from_payable_matches(rows: list[dict]) -> dict[str, Paid]:
    """GET /matches?type=payable rows -> bill key -> (method, bank refs)."""
    found: dict[str, tuple[str, set[str]]] = {}
    for m in rows:
        fy = financial_year(date.fromisoformat(m["invoice_date"]))
        bill = f"{m['supplier_gstin']}/{fy}/{m['invoice_no']}"
        found.setdefault(bill, (m["method"], set()))[1].add(m["bank_ref"] or "")
    return {bill: (method, frozenset(refs)) for bill, (method, refs) in found.items()}


def from_payable_exception(e: dict) -> Finding:
    kind = e["kind"]
    if kind in PAYABLE_KINDS:
        identity = e["exception_key"].split(":", 1)[1]
    else:
        identity = e.get("bank_ref") or ""
    return Finding(kind, identity, int(e["delta_paise"]))


@dataclass(slots=True)
class MethodScore:
    method: str
    expected: int = 0
    correct: int = 0  # the same debit(s) by the same method
    other_method: int = 0  # the same debit(s) by another method
    wrong_debit: int = 0
    unmatched: int = 0

    @property
    def accuracy(self) -> float | None:
        return self.correct / self.expected if self.expected else None


@dataclass
class PayablesReport:
    methods: list[MethodScore]
    overall: MethodScore
    # Payables the run matched although the key says they are unpaid.
    unexpected_matches: int
    matched_total: int
    kinds: list[TypeScore]
    unscored: dict[str, int] = field(default_factory=dict)

    @property
    def match_precision(self) -> float | None:
        """Of the payables the run matched, the share matched to the right debit(s)."""
        right = self.overall.correct + self.overall.other_method
        return right / self.matched_total if self.matched_total else None


def score_payables(
    truth: PaymentTruth, found: dict[str, Paid], raised: list[Finding]
) -> PayablesReport:
    by_method = {m: MethodScore(m) for m in METHODS}
    for bill, (method, refs) in truth.matches.items():
        s = by_method[method]
        s.expected += 1
        got = found.get(bill)
        if got is None:
            s.unmatched += 1
        elif got[1] != refs:
            s.wrong_debit += 1
        elif got[0] == method:
            s.correct += 1
        else:
            s.other_method += 1
    overall = MethodScore("all")
    for s in by_method.values():
        overall.expected += s.expected
        overall.correct += s.correct
        overall.other_method += s.other_method
        overall.wrong_debit += s.wrong_debit
        overall.unmatched += s.unmatched
    unexpected = sum(1 for bill in found if bill not in truth.matches)

    kinds = {k: TypeScore(k) for k in KINDS}
    expected = {(f.kind, f.identity): f for f in truth.exceptions}
    for f in truth.exceptions:
        kinds[f.kind].injected += 1
    unscored: Counter[str] = Counter()
    for f in raised:
        if f.kind not in kinds:
            unscored[f.kind] += 1
            continue
        s = kinds[f.kind]
        s.raised += 1
        hit = expected.pop((f.kind, f.identity), None)
        if hit is not None:
            s.tp += 1
            s.delta_exact += hit.delta_paise == f.delta_paise
    return PayablesReport(
        methods=list(by_method.values()),
        overall=overall,
        unexpected_matches=unexpected,
        matched_total=len(found),
        kinds=list(kinds.values()),
        unscored=dict(sorted(unscored.items())),
    )


def to_markdown(r: PayablesReport) -> str:
    lines = [
        "| Method | Expected | Correct | Other method | Wrong debit | Unmatched | Accuracy |",
        "|---|---:|---:|---:|---:|---:|---:|",
    ]
    for s in [*r.methods, r.overall]:
        cells = [
            s.method,
            s.expected,
            s.correct,
            s.other_method,
            s.wrong_debit,
            s.unmatched,
            _pct(s.accuracy),
        ]
        lines.append("| " + " | ".join(str(c) for c in cells) + " |")
    lines += [
        "",
        f"Matched payables: {r.matched_total}; matched to the right debit: "
        f"{_pct(r.match_precision)}; matched although unpaid in the key: "
        f"{r.unexpected_matches}.",
        "",
        "| Exception | Injected | Raised | TP | FP | FN | Precision | Recall | ₹ exact |",
        "|---|---:|---:|---:|---:|---:|---:|---:|---:|",
    ]
    for s in r.kinds:
        exact = f"{s.delta_exact}/{s.tp}" if s.tp else "n/a"
        cells = [s.kind, s.injected, s.raised, s.tp, s.fp, s.fn, _pct(s.precision)]
        cells += [_pct(s.recall), exact]
        lines.append("| " + " | ".join(str(c) for c in cells) + " |")
    if r.unscored:
        other = ", ".join(f"{k}: {n}" for k, n in r.unscored.items())
        lines += ["", f"Other exception kinds in the run (not scored here): {other}."]
    return "\n".join(lines)


def to_dict(r: PayablesReport) -> dict:
    def method(s: MethodScore) -> dict:
        return {
            "method": s.method,
            "expected": s.expected,
            "correct": s.correct,
            "other_method": s.other_method,
            "wrong_debit": s.wrong_debit,
            "unmatched": s.unmatched,
            "accuracy": s.accuracy,
        }

    def kind(s: TypeScore) -> dict:
        return {
            "kind": s.kind,
            "injected": s.injected,
            "raised": s.raised,
            "tp": s.tp,
            "precision": s.precision,
            "recall": s.recall,
            "delta_exact": s.delta_exact,
        }

    return {
        "methods": [method(s) for s in r.methods],
        "overall": method(r.overall),
        "matched_total": r.matched_total,
        "match_precision": r.match_precision,
        "unexpected_matches": r.unexpected_matches,
        "exceptions": [kind(s) for s in r.kinds],
        "unscored": r.unscored,
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        prog="payables-eval",
        description="Score a run's payable matches and stage 5 exceptions against the answer "
        "key of datagen-payments.",
    )
    parser.add_argument("--truth", type=Path, required=True, help="payments_truth.csv")
    parser.add_argument("--api", required=True, help="recon-engine base URL")
    parser.add_argument("--run-id", type=int, required=True)
    parser.add_argument("--json", type=Path, help="also write the scores as JSON here")
    args = parser.parse_args(argv)

    truth = load_payment_truth(args.truth)
    found = from_payable_matches(fetch_payable_matches(args.api, args.run_id))
    raised = [from_payable_exception(e) for e in fetch_exceptions(args.api, args.run_id)]
    report = score_payables(truth, found, raised)
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8")
    print(to_markdown(report))
    if args.json:
        args.json.write_text(json.dumps(to_dict(report), indent=2) + "\n", encoding="utf-8")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
