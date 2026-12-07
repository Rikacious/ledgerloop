"""`uv run recon-eval`: score a run's exceptions against ground_truth.csv.

    uv run recon-eval --truth data/eval-small/ground_truth.csv \\
        --api http://localhost:8080 --run-id 1 [--json out.json]
    uv run recon-eval --truth .../ground_truth.csv --exceptions exceptions.json
"""

import argparse
import json
import sys
from pathlib import Path

from recon_eval.report import to_dict, to_markdown
from recon_eval.score import from_exception, load_truth, score
from recon_eval.source import fetch_exceptions, load_exceptions


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        prog="recon-eval", description="Precision and recall per anomaly type."
    )
    parser.add_argument("--truth", type=Path, required=True, help="ground_truth.csv")
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--api", help="recon-engine base URL, e.g. http://localhost:8080")
    source.add_argument("--exceptions", type=Path, help="JSON file of exceptions")
    parser.add_argument("--run-id", type=int, help="run to score (with --api)")
    parser.add_argument("--json", type=Path, help="also write the scores as JSON here")
    args = parser.parse_args(argv)

    if args.api and args.run_id is None:
        parser.error("--api needs --run-id")

    raw = fetch_exceptions(args.api, args.run_id) if args.api else load_exceptions(args.exceptions)
    report = score(load_truth(args.truth), [from_exception(e) for e in raw])

    # The table contains "₹"; a Windows console defaults to cp1252, which can't encode it.
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8")
    print(to_markdown(report))
    if args.json:
        args.json.write_text(json.dumps(to_dict(report), indent=2) + "\n", encoding="utf-8")
    return 0


if __name__ == "__main__":
    sys.exit(main())
