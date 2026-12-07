"""Command line: uv run datagen --orders 100000 --days 30 --seed 42 --out data/bench-100k"""

import argparse
from datetime import date
from pathlib import Path

from datagen.generate import Config, generate
from datagen.writer import write_dataset


def _rate(text: str) -> float:
    value = float(text)
    if not 0.0 <= value <= 1.0:
        raise argparse.ArgumentTypeError(f"rate must be between 0 and 1, got {text}")
    return value


def _positive(text: str) -> int:
    value = int(text)
    if value <= 0:
        raise argparse.ArgumentTypeError(f"must be a positive integer, got {text}")
    return value


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        prog="datagen",
        description="Generate synthetic orders, gateway settlements and bank statement CSVs.",
    )
    parser.add_argument("--orders", type=_positive, required=True, help="number of orders")
    parser.add_argument("--days", type=_positive, required=True, help="days the orders span")
    parser.add_argument("--seed", type=int, default=42)
    parser.add_argument("--start-date", type=date.fromisoformat, default=date(2026, 11, 1))
    parser.add_argument("--refund-rate", type=_rate, default=0.03)
    parser.add_argument(
        "--utr-missing-rate",
        type=_rate,
        default=0.10,
        help="share of gateway bank credits with a blank UTR (not an anomaly)",
    )
    parser.add_argument("--out", type=Path, required=True, help="output directory")
    args = parser.parse_args(argv)

    config = Config(
        n_orders=args.orders,
        days=args.days,
        seed=args.seed,
        start_date=args.start_date,
        refund_rate=args.refund_rate,
        utr_missing_rate=args.utr_missing_rate,
    )
    dataset = generate(config)
    paths = write_dataset(dataset, args.out)

    print(f"orders:      {len(dataset.orders):>9,}  -> {paths['orders']}")
    print(f"settlements: {len(dataset.settlement_lines):>9,}  -> {paths['settlements']}")
    print(f"bank rows:   {len(dataset.bank_rows):>9,}  -> {paths['bank']}")
    print(f"batches:     {len(dataset.batches):>9,}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
