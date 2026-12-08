"""Write a Dataset as CSV files (formats in DOCUMENTATION.md section 7.1).

Outputs: orders.csv, settlements.csv, bank.csv, ground_truth.csv, malformed.csv, payouts.csv.

Malformed rows are *extra* corrupted copies of real rows, placed right after the original.
Corrupting real rows instead would remove them from the data and distort reconciliation.
"""

import csv
import random
from collections.abc import Iterable
from pathlib import Path

from datagen.generate import Dataset
from datagen.model import BankRow, Order, SettlementLine
from datagen.money import format_rupees

ORDERS_HEADER = (
    "order_id",
    "created_at",
    "customer_ref",
    "amount",
    "payment_method",
    "payment_id",
    "status",
    "refunded_amount",
)
SETTLEMENTS_HEADER = (
    "settlement_id",
    "settlement_utr",
    "settled_on",
    "txn_type",
    "txn_id",
    "payment_id",
    "order_ref",
    "txn_at",
    "method",
    "gross",
    "fee",
    "gst_on_fee",
    "net",
)
BANK_HEADER = ("txn_date", "value_date", "narration", "ref_no", "debit", "credit", "balance")
GROUND_TRUTH_HEADER = (
    "anomaly_id",
    "anomaly_type",
    "order_id",
    "payment_id",
    "txn_id",
    "settlement_id",
    "bank_ref",
    "bank_date",
    "delta_paise",
    "detail",
)
MALFORMED_HEADER = ("file", "line_no", "defect")
# Answer key for batch -> bank grouping: one row per gateway bank row, in statement order.
# settlement_ids is ";"-separated: one id for a single payout, 2-4 for a sweep, none for
# an orphan credit. amount_paise is signed (a refund recovery debit is negative).
PAYOUTS_HEADER = ("bank_date", "amount_paise", "bank_ref", "settlement_ids")

DEFECTS = ("bad_date", "bad_amount", "missing_column", "too_many_decimals")
# Column index of the date and amount fields that defects target, per file.
_DATE_COL = {"orders.csv": 1, "settlements.csv": 2, "bank.csv": 1}
_BAD_DATE = {
    "orders.csv": "2026-02-31T10:00:00+05:30",
    "settlements.csv": "2026-02-31",
    "bank.csv": "31/02/2026",
}

Row = tuple[str, ...]


def write_dataset(dataset: Dataset, out_dir: Path, malformed_rate: float = 0.0) -> dict[str, Path]:
    out_dir.mkdir(parents=True, exist_ok=True)
    # Separate stream so the malformed rate never changes the generated data itself.
    rng = random.Random(f"malformed-{dataset.seed}")
    malformed: list[Row] = []

    files: dict[str, tuple[Row, list[Row]]] = {
        "orders.csv": (ORDERS_HEADER, [_order_row(o) for o in dataset.orders]),
        "settlements.csv": (
            SETTLEMENTS_HEADER,
            [_settlement_row(s) for s in dataset.settlement_lines],
        ),
        "bank.csv": (BANK_HEADER, [_bank_row(b) for b in dataset.bank_rows]),
    }
    paths: dict[str, Path] = {}
    for name, (header, rows) in files.items():
        rows, records = inject_malformed(rng, name, rows, malformed_rate)
        malformed += records
        paths[name.removesuffix(".csv")] = _write(out_dir / name, header, rows)

    paths["ground_truth"] = _write(
        out_dir / "ground_truth.csv",
        GROUND_TRUTH_HEADER,
        (
            (
                a.anomaly_id,
                a.anomaly_type,
                a.order_id,
                a.payment_id,
                a.txn_id,
                a.settlement_id,
                a.bank_ref,
                a.bank_date.isoformat() if a.bank_date else "",
                str(a.delta_paise),
                a.detail,
            )
            for a in dataset.ground_truth
        ),
    )
    paths["malformed"] = _write(out_dir / "malformed.csv", MALFORMED_HEADER, malformed)
    paths["payouts"] = _write(
        out_dir / "payouts.csv",
        PAYOUTS_HEADER,
        (
            (p.bank_date.isoformat(), str(p.amount_paise), p.bank_ref, ";".join(p.settlement_ids))
            for p in dataset.payouts
        ),
    )
    return paths


def inject_malformed(
    rng: random.Random, file_name: str, rows: list[Row], rate: float
) -> tuple[list[Row], list[Row]]:
    """Insert round(rate * len(rows)) corrupted copies. Returns (rows, malformed records)."""
    count = round(rate * len(rows))
    if count == 0:
        return rows, []
    sources = set(rng.sample(range(len(rows)), count))
    out: list[Row] = []
    records: list[Row] = []
    for i, row in enumerate(rows):
        out.append(row)
        if i in sources:
            defect = rng.choice(DEFECTS)
            out.append(_corrupt(file_name, row, defect))
            # Line 1 is the header, so data row k (0-based) is on line k + 2.
            records.append((file_name, str(len(out) + 1), defect))
    return out, records


def _amount_col(file_name: str, row: Row) -> int:
    if file_name == "orders.csv":
        return 3
    if file_name == "settlements.csv":
        return 9
    return 4 if row[4] else 5  # bank: whichever of debit/credit is filled


def _corrupt(file_name: str, row: Row, defect: str) -> Row:
    fields = list(row)
    if defect == "bad_date":
        fields[_DATE_COL[file_name]] = _BAD_DATE[file_name]
    elif defect == "bad_amount":
        col = _amount_col(file_name, row)
        fields[col] = fields[col].replace("0", "O", 1) if "0" in fields[col] else "1O.00"
    elif defect == "missing_column":
        fields = fields[:-1]
    elif defect == "too_many_decimals":
        col = _amount_col(file_name, row)
        fields[col] = fields[col] + "5"
    return tuple(fields)


def _order_row(o: Order) -> Row:
    return (
        o.order_id,
        o.created_at.isoformat(timespec="seconds"),
        o.customer_ref,
        format_rupees(o.amount_paise),
        o.payment_method,
        o.payment_id,
        o.status,
        format_rupees(o.refunded_paise),
    )


def _settlement_row(s: SettlementLine) -> Row:
    return (
        s.settlement_id,
        s.settlement_utr,
        s.settled_on.isoformat(),
        s.txn_type,
        s.txn_id,
        s.payment_id,
        s.order_ref,
        s.txn_at.isoformat(timespec="seconds"),
        s.method,
        format_rupees(s.gross_paise),
        format_rupees(s.fee_paise),
        format_rupees(s.gst_paise),
        format_rupees(s.net_paise),
    )


def _bank_row(b: BankRow) -> Row:
    return (
        f"{b.txn_date:%d/%m/%Y}",
        f"{b.value_date:%d/%m/%Y}",
        b.narration,
        b.ref_no,
        format_rupees(b.debit_paise, indian_grouping=True) if b.debit_paise else "",
        format_rupees(b.credit_paise, indian_grouping=True) if b.credit_paise else "",
        format_rupees(b.balance_paise, indian_grouping=True),
    )


def _write(path: Path, header: Row, rows: Iterable[Row]) -> Path:
    # "\n" line endings and utf-8 regardless of OS, so the same seed gives identical bytes.
    with path.open("w", newline="", encoding="utf-8") as f:
        writer = csv.writer(f, lineterminator="\n")
        writer.writerow(header)
        writer.writerows(rows)
    return path
