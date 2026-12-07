"""Write a Dataset as the three CSV files described in DOCUMENTATION.md section 7.1."""

import csv
from pathlib import Path

from datagen.generate import Dataset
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


def write_dataset(dataset: Dataset, out_dir: Path) -> dict[str, Path]:
    out_dir.mkdir(parents=True, exist_ok=True)
    paths = {
        "orders": out_dir / "orders.csv",
        "settlements": out_dir / "settlements.csv",
        "bank": out_dir / "bank.csv",
    }
    _write(
        paths["orders"],
        ORDERS_HEADER,
        (
            (
                o.order_id,
                o.created_at.isoformat(timespec="seconds"),
                o.customer_ref,
                format_rupees(o.amount_paise),
                o.payment_method,
                o.payment_id,
                o.status,
                format_rupees(o.refunded_paise),
            )
            for o in dataset.orders
        ),
    )
    _write(
        paths["settlements"],
        SETTLEMENTS_HEADER,
        (
            (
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
            for s in dataset.settlement_lines
        ),
    )
    _write(
        paths["bank"],
        BANK_HEADER,
        (
            (
                f"{b.txn_date:%d/%m/%Y}",
                f"{b.value_date:%d/%m/%Y}",
                b.narration,
                b.ref_no,
                format_rupees(b.debit_paise, indian_grouping=True) if b.debit_paise else "",
                format_rupees(b.credit_paise, indian_grouping=True) if b.credit_paise else "",
                format_rupees(b.balance_paise, indian_grouping=True),
            )
            for b in dataset.bank_rows
        ),
    )
    return paths


def _write(path: Path, header: tuple[str, ...], rows) -> None:
    # "\n" line endings and utf-8 regardless of OS, so the same seed gives identical bytes.
    with path.open("w", newline="", encoding="utf-8") as f:
        writer = csv.writer(f, lineterminator="\n")
        writer.writerow(header)
        writer.writerows(rows)
