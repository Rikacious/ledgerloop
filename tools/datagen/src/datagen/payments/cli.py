"""Command line: uv run datagen-payments --count 1000 --seed 7 --out data/payments"""

import argparse
from collections import Counter
from datetime import date
from pathlib import Path

from datagen.payments.generate import ACCOUNT_REF, PaymentsConfig, generate_payments
from datagen.payments.writer import write_payments


def _positive(text: str) -> int:
    value = int(text)
    if value <= 0:
        raise argparse.ArgumentTypeError(f"must be a positive integer, got {text}")
    return value


def main(argv: list[str] | None = None) -> int:
    defaults = PaymentsConfig()
    parser = argparse.ArgumentParser(
        prog="datagen-payments",
        description="Generate approved payables and a supplier-payments bank statement with "
        "an answer key, for recon-engine's payable matching.",
    )
    parser.add_argument("--count", type=_positive, default=defaults.count, help="payables")
    parser.add_argument(
        "--per-anomaly",
        type=_positive,
        default=defaults.per_anomaly,
        help="of each: short payment, duplicate payment, overdue payable, unexplained debit",
    )
    parser.add_argument("--seed", type=int, default=defaults.seed)
    parser.add_argument("--start-date", type=date.fromisoformat, default=defaults.start)
    parser.add_argument("--days", type=_positive, default=defaults.days)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args(argv)

    cfg = PaymentsConfig(
        count=args.count,
        per_anomaly=args.per_anomaly,
        seed=args.seed,
        start=args.start_date,
        days=args.days,
    )
    try:
        ds = generate_payments(cfg)
    except ValueError as e:
        parser.error(str(e))
    paths = write_payments(ds, args.out)
    outcomes = Counter(p.outcome for p in ds.payables)
    print(f"{len(ds.payables)} payables, statement to {ds.as_of} (account {ACCOUNT_REF})")
    for outcome, n in sorted(outcomes.items()):
        print(f"  {outcome:<10} {n}")
    print(f"  unexplained debits {len(ds.unexplained)}, noise debits {len(ds.noise)}")
    for path in paths.values():
        print(f"wrote {path}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
