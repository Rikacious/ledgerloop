"""Command line: uv run datagen --orders 100000 --days 30 --seed 42 --out data/bench-100k"""

import argparse
from collections import Counter
from datetime import date
from pathlib import Path

from datagen.anomalies import ANOMALY_TYPES, DEFAULT_RATES, NO_ANOMALIES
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


def _anomaly_rate(text: str) -> tuple[str, float]:
    name, sep, value = text.partition("=")
    if not sep or name not in ANOMALY_TYPES:
        raise argparse.ArgumentTypeError(
            f"expected TYPE=RATE with TYPE one of {', '.join(ANOMALY_TYPES)}; got {text!r}"
        )
    return name, _rate(value)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        prog="datagen",
        description="Generate synthetic orders, gateway settlements and bank statement CSVs, "
        "with injected anomalies (ground_truth.csv) and malformed rows (malformed.csv).",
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
        help="share of gateway bank rows with a blank UTR (not an anomaly)",
    )
    parser.add_argument(
        "--anomaly-rate",
        type=_anomaly_rate,
        action="append",
        default=[],
        metavar="TYPE=RATE",
        help="override one anomaly rate (repeatable). Defaults: "
        + ", ".join(f"{k}={v}" for k, v in DEFAULT_RATES.items()),
    )
    parser.add_argument(
        "--cycles-per-day",
        type=_positive,
        default=1,
        help="settlement batches per day, split by transaction time of day (default 1)",
    )
    parser.add_argument(
        "--sweep-rate",
        type=_rate,
        default=0.0,
        help="share of no-UTR credits that become sweeps paying 2-4 batches (default 0)",
    )
    parser.add_argument("--no-anomalies", action="store_true", help="set every anomaly rate to 0")
    parser.add_argument(
        "--malformed-rate",
        type=_rate,
        default=0.001,
        help="share of extra corrupted rows per file (default 0.001)",
    )
    parser.add_argument("--out", type=Path, required=True, help="output directory")
    args = parser.parse_args(argv)

    rates = dict(NO_ANOMALIES if args.no_anomalies else DEFAULT_RATES)
    rates.update(dict(args.anomaly_rate))

    config = Config(
        n_orders=args.orders,
        days=args.days,
        seed=args.seed,
        start_date=args.start_date,
        refund_rate=args.refund_rate,
        utr_missing_rate=args.utr_missing_rate,
        anomaly_rates=rates,
        cycles_per_day=args.cycles_per_day,
        sweep_rate=args.sweep_rate,
    )
    try:
        dataset = generate(config)
    except ValueError as e:
        parser.error(str(e))
    paths = write_dataset(dataset, args.out, malformed_rate=args.malformed_rate)

    print(f"orders:       {len(dataset.orders):>9,}")
    print(f"settlements:  {len(dataset.settlement_lines):>9,}")
    print(f"bank rows:    {len(dataset.bank_rows):>9,}")
    print(f"batches:      {len(dataset.batches):>9,}")
    sweeps = sum(1 for p in dataset.payouts if len(p.settlement_ids) > 1)
    print(f"sweeps:       {sweeps:>9,}")
    by_type = Counter(a.anomaly_type for a in dataset.ground_truth)
    print(f"anomalies:    {len(dataset.ground_truth):>9,}")
    for name in ANOMALY_TYPES:
        print(f"  {name:<22}{by_type[name]:>7,}")
    with paths["malformed"].open(encoding="utf-8") as f:
        malformed = sum(1 for _ in f) - 1
    print(f"malformed:    {malformed:>9,}")
    print(f"written to {args.out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
