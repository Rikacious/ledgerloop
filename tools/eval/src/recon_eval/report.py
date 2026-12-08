"""Render a score report as a Markdown table (for the terminal and the CI job summary) or JSON."""

from recon_eval.grouping import GroupingScore, Tally
from recon_eval.score import Report, TypeScore


def _pct(value: float | None) -> str:
    return "n/a" if value is None else f"{value:.1%}"


def _row(s: TypeScore, name: str | None = None) -> str:
    exact = f"{s.delta_exact}/{s.tp}" if s.tp else "n/a"
    cells = [
        name or s.kind,
        s.injected,
        s.raised,
        s.tp,
        s.fp,
        s.fn,
        _pct(s.precision),
        _pct(s.recall),
        exact,
    ]
    return "| " + " | ".join(str(c) for c in cells) + " |"


def to_markdown(report: Report) -> str:
    lines = [
        "| Anomaly type | Injected | Raised | TP | FP | FN | Precision | Recall | ₹ exact |",
        "|---|---:|---:|---:|---:|---:|---:|---:|---:|",
        *(_row(s) for s in report.types),
        _row(report.overall, "**all scored types**"),
    ]
    if report.unscored:
        extra = ", ".join(f"`{k}` {n}" for k, n in report.unscored.items())
        lines += ["", f"Exceptions of kinds the generator never injects: {extra}."]
    lines += [
        "",
        "₹ exact = true positives whose `delta_paise` equals the ground truth exactly. "
        "n/a = undefined (nothing injected or raised), never shown as 100%.",
    ]
    return "\n".join(lines)


def _tally_row(name: str, t: Tally) -> str:
    cells = [name, t.total, t.exact, t.wrong, t.unmatched, _pct(t.accuracy)]
    return "| " + " | ".join(str(c) for c in cells) + " |"


def grouping_markdown(g: GroupingScore, auto_match: float | None) -> str:
    lines = [
        "| Batch -> bank grouping | Bank rows | Exact | Wrong | Unmatched | Accuracy |",
        "|---|---:|---:|---:|---:|---:|",
        _tally_row("all payouts", g.all_payouts),
        _tally_row("sweeps (2-4 batches)", g.sweeps),
        "",
        f"Matched groups not in payouts.csv: {g.extra_groups}. "
        f"Auto-match rate (GET /reports/daily, all days): {_pct(auto_match)}.",
    ]
    return "\n".join(lines)


def grouping_dict(g: GroupingScore, auto_match: float | None) -> dict:
    def tally(t: Tally) -> dict:
        return {
            "total": t.total,
            "exact": t.exact,
            "wrong": t.wrong,
            "unmatched": t.unmatched,
            "accuracy": t.accuracy,
        }

    return {
        "all_payouts": tally(g.all_payouts),
        "sweeps": tally(g.sweeps),
        "extra_groups": g.extra_groups,
        "auto_match_rate": auto_match,
    }


def _as_dict(s: TypeScore) -> dict:
    return {
        "injected": s.injected,
        "raised": s.raised,
        "tp": s.tp,
        "fp": s.fp,
        "fn": s.fn,
        "precision": s.precision,
        "recall": s.recall,
        "delta_exact": s.delta_exact,
    }


def to_dict(report: Report) -> dict:
    return {
        "types": {s.kind: _as_dict(s) for s in report.types},
        "overall": _as_dict(report.overall),
        "unscored": report.unscored,
    }
