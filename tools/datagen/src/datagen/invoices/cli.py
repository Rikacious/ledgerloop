"""Command line: uv run datagen-invoices --count 50 --seed 7 --out data/invoices

A separate command from `datagen` because its flags (orders, days, anomaly rates) describe a
different dataset; sharing one parser would make every flag apply to only half the runs.
"""

import argparse
from collections import Counter
from datetime import date
from pathlib import Path

from datagen.invoices.generate import PROBLEMS, InvoiceConfig, generate_invoices
from datagen.invoices.writer import TRUTH_FILE, write_invoices


def _positive(text: str) -> int:
    value = int(text)
    if value <= 0:
        raise argparse.ArgumentTypeError(f"must be a positive integer, got {text}")
    return value


def _non_negative(text: str) -> int:
    value = int(text)
    if value < 0:
        raise argparse.ArgumentTypeError(f"must be 0 or more, got {text}")
    return value


def _rate(text: str) -> float:
    value = float(text)
    if not 0.0 <= value <= 1.0:
        raise argparse.ArgumentTypeError(f"rate must be between 0 and 1, got {text}")
    return value


def main(argv: list[str] | None = None) -> int:
    defaults = InvoiceConfig()
    parser = argparse.ArgumentParser(
        prog="datagen-invoices",
        description="Generate synthetic GST purchase invoices (PDFs and scanned JPEGs) with "
        f"injected rule violations, and their answer key ({TRUTH_FILE}).",
    )
    parser.add_argument("--count", type=_positive, default=defaults.count)
    parser.add_argument("--seed", type=int, default=defaults.seed)
    parser.add_argument(
        "--per-problem",
        type=_non_negative,
        default=defaults.per_problem,
        help=f"invoices per injected problem ({', '.join(PROBLEMS)})",
    )
    parser.add_argument(
        "--scan-rate",
        type=_rate,
        default=defaults.scan_rate,
        help="share of single-page invoices delivered as a degraded JPEG scan",
    )
    parser.add_argument("--start-date", type=date.fromisoformat, default=defaults.start)
    parser.add_argument("--days", type=_positive, default=defaults.days)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args(argv)

    cfg = InvoiceConfig(
        count=args.count,
        seed=args.seed,
        per_problem=args.per_problem,
        scan_rate=args.scan_rate,
        start=args.start_date,
        days=args.days,
    )
    try:
        cases = generate_invoices(cfg)
    except ValueError as e:
        parser.error(str(e))
    write_invoices(cases, args.out, cfg.seed)

    media = Counter(c.media_type for c in cases)
    problems = Counter(p for c in cases for p in c.invoice.problems)
    print(f"wrote {len(cases)} invoices to {args.out}: {dict(media)}")
    print(f"injected problems: {dict(sorted(problems.items()))}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
