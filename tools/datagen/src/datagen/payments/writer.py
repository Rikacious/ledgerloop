"""Write a PaymentsDataset (formats in DOCUMENTATION §12.3).

- `payables.jsonl`: one `POST /payables` body per line.
- `bank_payments.csv`: the statement of account ACC-PAY-01, in the bank CSV format of §7.1.
- `payments_truth.csv`: the answer key, one row per payable and one per anomalous debit.
"""

import csv
import json
from pathlib import Path

from datagen.invoices.model import financial_year
from datagen.model import BankRow
from datagen.payments.generate import Debit, PaymentsDataset
from datagen.writer import BANK_HEADER, _bank_row

PAYABLES_FILE = "payables.jsonl"
BANK_FILE = "bank_payments.csv"
TRUTH_FILE = "payments_truth.csv"

# record: payable | debit. For a payable: outcome, the expected method (empty if it should
# stay unmatched), the paying debit's bank_ref(s) (";"-separated), and the exception it
# should raise, if any. For a debit: the exception (duplicate_payment, unexplained_debit),
# and for a duplicate the bill key of the invoice it pays again.
TRUTH_HEADER = (
    "record",
    "supplier_gstin",
    "financial_year",
    "invoice_no",
    "outcome",
    "method",
    "bank_refs",
    "bank_date",
    "exception",
    "delta_paise",
    "tds_rate_bp",
)

_EXCEPTION = {"short": "payment_mismatch", "overdue": "overdue_payable"}
_METHOD = {
    "reference": "reference",
    "amount": "amount",
    "tds": "tds",
    "combined": "combined",
    "short": "reference",
    "duplicate": "reference",
}


def write_payments(ds: PaymentsDataset, out_dir: Path) -> dict[str, Path]:
    out_dir.mkdir(parents=True, exist_ok=True)
    paths = {name: out_dir / name for name in (PAYABLES_FILE, BANK_FILE, TRUTH_FILE)}

    with paths[PAYABLES_FILE].open("w", newline="\n", encoding="utf-8") as f:
        for i, p in enumerate(ds.payables, start=1):
            gstin, fy, no = p.bill_key
            inv = p.invoice
            body = {
                "supplier_gstin": gstin,
                "supplier_name": inv.supplier.name,
                "invoice_no": no,
                "invoice_date": inv.invoice_date.isoformat(),
                "financial_year": fy,
                "total_paise": inv.grand_total_paise,
                "taxable_paise": inv.taxable_total_paise,
                "source_invoice_id": i,
            }
            f.write(json.dumps(body) + "\n")

    # Statement order: by value date; within a day, in the order generated. A combined
    # payment's debit appears once, however many payables it pays.
    debits: list[Debit] = []
    seen: set[int] = set()
    for p in ds.payables:
        for d in p.debits:
            if id(d) not in seen:
                seen.add(id(d))
                debits.append(d)
    debits += [u.debit for u in ds.unexplained] + ds.noise
    debits.sort(key=lambda d: d.value_date)
    balance = ds.opening_balance_paise
    rows = []
    for d in debits:
        balance -= d.amount_paise
        row = BankRow(d.value_date, d.value_date, d.narration, d.ref_no, d.amount_paise, 0, balance)
        rows.append(_bank_row(row))
    _write_csv(paths[BANK_FILE], BANK_HEADER, rows)

    truth = []
    for p in ds.payables:
        gstin, fy, no = p.bill_key
        exception = _EXCEPTION.get(p.outcome, "")
        delta = p.delta_paise if p.outcome == "short" else 0
        if p.outcome == "overdue":
            delta = p.invoice.grand_total_paise
        paying = p.debits[:1] if p.outcome == "duplicate" else p.debits
        truth.append(
            (
                "payable",
                gstin,
                fy,
                no,
                p.outcome,
                _METHOD.get(p.outcome, ""),
                ";".join(d.ref_no for d in paying),
                paying[0].value_date.isoformat() if paying else "",
                exception,
                str(delta),
                str(p.tds_rate_bp),
            )
        )
        if p.outcome == "duplicate":
            again = p.debits[1]
            truth.append(
                (
                    "debit",
                    gstin,
                    fy,
                    no,
                    "duplicate",
                    "",
                    again.ref_no,
                    again.value_date.isoformat(),
                    "duplicate_payment",
                    str(again.amount_paise),
                    "0",
                )
            )
    for u in ds.unexplained:
        d = u.debit
        truth.append(
            (
                "debit",
                u.supplier.gstin,
                financial_year(d.value_date),
                "",
                "unexplained",
                "",
                d.ref_no,
                d.value_date.isoformat(),
                "unexplained_debit",
                str(d.amount_paise),
                "0",
            )
        )
    _write_csv(paths[TRUTH_FILE], TRUTH_HEADER, truth)
    return paths


def _write_csv(path: Path, header: tuple[str, ...], rows: list[tuple[str, ...]]) -> None:
    # "\n" line endings and utf-8 regardless of OS, so the same seed gives identical bytes.
    with path.open("w", newline="", encoding="utf-8") as f:
        writer = csv.writer(f, lineterminator="\n")
        writer.writerow(header)
        writer.writerows(rows)
