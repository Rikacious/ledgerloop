"""Batch -> bank grouping accuracy, scored against the generator's payouts.csv (Stage 4).

payouts.csv says, for every gateway bank row, which settlement batches it pays: one for a
normal payout, 2-4 for a sweep. The run's batch matches (GET /matches?type=batch) say the
same thing from the matcher's side. A bank row is identified by what the statement shows:
(value date, signed amount, reference), as for orphan credits in score.py.

- exact: the row pays exactly the batches the answer key lists;
- wrong: the row was matched, but to a different set of batches;
- unmatched: the answer key has the row paying batches, the run matched it to none.
"""

import csv
from collections import defaultdict
from dataclasses import dataclass
from pathlib import Path

BankKey = tuple[str, int, str]  # (date, signed amount in paise, reference or "")


@dataclass(frozen=True, slots=True)
class Payout:
    key: BankKey
    settlement_ids: frozenset[str]

    @property
    def is_sweep(self) -> bool:
        return len(self.settlement_ids) > 1


def load_payouts(path: Path) -> list[Payout]:
    """Rows of payouts.csv that pay at least one batch (orphan credits pay none)."""
    with path.open(newline="", encoding="utf-8") as f:
        return [
            Payout(
                (r["bank_date"], int(r["amount_paise"]), r["bank_ref"]),
                frozenset(r["settlement_ids"].split(";")),
            )
            for r in csv.DictReader(f)
            if r["settlement_ids"]
        ]


def from_matches(matches: list[dict]) -> list[Payout]:
    """Groups the API's batch matches by bank row."""
    keys: dict[int, BankKey] = {}
    ids: dict[int, set[str]] = defaultdict(set)
    for m in matches:
        row = m["bank_transaction_id"]
        keys[row] = (m["value_date"], int(m["bank_amount_paise"]), m["bank_ref"] or "")
        ids[row].add(m["settlement_id"])
    return [Payout(keys[row], frozenset(ids[row])) for row in sorted(keys)]


@dataclass(frozen=True, slots=True)
class Tally:
    total: int
    exact: int
    wrong: int
    unmatched: int

    @property
    def accuracy(self) -> float | None:
        return self.exact / self.total if self.total else None


@dataclass(frozen=True, slots=True)
class GroupingScore:
    all_payouts: Tally
    sweeps: Tally
    # Matched groups that pay batches no answer-key row pays in that combination, for
    # example an orphan credit matched to leftover batches.
    extra_groups: int


def score_grouping(expected: list[Payout], found: list[Payout]) -> GroupingScore:
    found_by_key = {p.key: p.settlement_ids for p in found}

    def tally(payouts: list[Payout]) -> Tally:
        exact = sum(1 for p in payouts if found_by_key.get(p.key) == p.settlement_ids)
        unmatched = sum(1 for p in payouts if p.key not in found_by_key)
        return Tally(len(payouts), exact, len(payouts) - exact - unmatched, unmatched)

    expected_set = set(expected)
    return GroupingScore(
        all_payouts=tally(expected),
        sweeps=tally([p for p in expected if p.is_sweep]),
        extra_groups=sum(1 for p in found if p not in expected_set),
    )


def auto_match_rate(daily: dict) -> float | None:
    """(matched orders + batches) / eligible ones, summed over GET /reports/daily days."""
    matched = eligible = 0
    for day in daily["days"]:
        for side in ("orders", "batches"):
            matched += day[side]["matched"]
            eligible += day[side]["eligible"]
    return matched / eligible if eligible else None
