"""invoice-eval: scoring, review metrics, raw files and the budget guard. Offline only: every
provider here is the extractor's FakeProvider."""

import asyncio
import json
from pathlib import Path

import pytest

from datagen.invoices.generate import InvoiceConfig, generate_invoices
from datagen.invoices.writer import write_invoices
from invoice_extractor.extract.fake import FakeProvider, extraction_from_truth, with_read
from invoice_extractor.extract.pipeline import sha256_hex
from invoice_extractor.extract.provider import ProviderError
from recon_eval.invoices import (
    Budget,
    build_report,
    load_raw,
    load_truth,
    percentile,
    reassess,
    run_set,
    to_dict,
    to_markdown,
    worst_call_micro_usd,
)

PER_PROBLEM = 2  # x 6 problem types = 12 problem invoices out of 16


@pytest.fixture(scope="module")
def eval_set(tmp_path_factory) -> Path:
    out = tmp_path_factory.mktemp("invoice-eval")
    cfg = InvoiceConfig(count=16, per_problem=PER_PROBLEM, seed=99, scan_rate=0.4)
    write_invoices(generate_invoices(cfg), out, cfg.seed)
    return out


def answers(set_dir: Path, change=None) -> FakeProvider:
    """A perfect reader of the answer key; `change(record, extraction)` may plant a misreading."""
    table = {}
    for r in load_truth(set_dir):
        x = extraction_from_truth(r)
        if change is not None:
            x = change(r, x)
        table[sha256_hex((set_dir / r["file"]).read_bytes())] = x
    return FakeProvider(table, model="fake")


def run(set_dir: Path, provider, raw: Path, **kw):
    return asyncio.run(run_set(set_dir, provider, raw, **kw))


def report(set_dir: Path, raw: Path):
    return build_report("fake", load_truth(set_dir), load_raw(raw))


def first(set_dir: Path, *, scan: bool):
    want = "image/jpeg" if scan else "application/pdf"
    return next(r for r in load_truth(set_dir) if not r["problems"] and r["media_type"] == want)


def test_a_perfect_reader_scores_everything_right(eval_set, tmp_path):
    raw = tmp_path / "raw.jsonl"
    result = run(eval_set, answers(eval_set), raw)
    assert result.done == 16 and result.errors == 0
    r = report(eval_set, raw)
    assert r.overall["all"].rate == 1.0 and r.overall["key"].rate == 1.0
    assert r.overall["scan"].total > 0  # the set has scans, scored in their own column
    # Exactly the injected problems are reviewed: the rules catch 5 types, and the
    # in-memory duplicate-bill check (in upload order) the sixth.
    assert r.reviewed == r.should_review == r.review_tp == 6 * PER_PROBLEM
    assert r.reasons["duplicate_invoice"] == PER_PROBLEM
    assert (r.slip_through, r.slip_through_key) == (0, 0)
    assert r.calibration["high"].rate == 1.0 and r.calibration["low"].total == 0


def test_planted_misreadings_are_counted_and_slip_through(eval_set, tmp_path):
    pdf, scan = first(eval_set, scan=False), first(eval_set, scan=True)

    def change(r, x):
        if r["file"] == pdf["file"]:
            # A wrong date, read with confidence and backed by printed text: no rule can catch
            # it, so it reaches "ready to approve". The worst case: a key field slips through.
            return with_read(x, "invoice_date", "2026-01-01", evidence=r["invoice_date_text"])
        if r["file"] == scan["file"]:
            # A misspelt name in a scan, rated medium: a field error, but names don't decide
            # review (the GSTIN identifies the party).
            return with_read(x, "supplier_name", "Wrong Name Pvt Ltd", confidence="medium")
        return x

    raw = tmp_path / "raw.jsonl"
    run(eval_set, answers(eval_set, change), raw)
    r = report(eval_set, raw)
    assert r.fields["invoice_date"]["pdf"].correct == r.fields["invoice_date"]["pdf"].total - 1
    assert r.fields["supplier_name"]["scan"].correct == r.fields["supplier_name"]["scan"].total - 1
    assert (r.slip_through, r.slip_through_key) == (2, 1)
    assert r.calibration["medium"].total == 1 and r.calibration["medium"].rate == 0.0
    assert r.should_review == 6 * PER_PROBLEM + 2
    per = {s.file: s for s in r.per_invoice}
    assert per[pdf["file"]].wrong_key == ["invoice_date"]


def test_a_missing_line_is_wrong_in_every_field(eval_set, tmp_path):
    target = first(eval_set, scan=False)

    def change(r, x):
        return x.model_copy(update={"lines": x.lines[1:]}) if r["file"] == target["file"] else x

    raw = tmp_path / "raw.jsonl"
    run(eval_set, answers(eval_set, change), raw)
    per = {s.file: s for s in report(eval_set, raw).per_invoice}
    # Lines are paired by position, so every line after the first shifts too.
    assert len(per[target["file"]].wrong) >= 9
    assert per[target["file"]].reviewed  # the line sum no longer matches the total


def test_refusals_and_outages(eval_set, tmp_path):
    truth = load_truth(eval_set)
    refused, down = truth[0]["file"], truth[1]["file"]
    table = answers(eval_set).answers
    table[sha256_hex((eval_set / refused).read_bytes())] = ProviderError("refused", "no")
    table[sha256_hex((eval_set / down).read_bytes())] = ProviderError("unavailable", "529")
    raw = tmp_path / "raw.jsonl"
    result = run(eval_set, FakeProvider(table, model="fake"), raw)
    assert result.errors == 1
    r = report(eval_set, raw)
    assert (r.invoices, r.errors, r.refused) == (16, 1, 1)
    per = {s.file: s for s in r.per_invoice}
    assert per[refused].reviewed and per[refused].wrong == ["(no extraction)"]

    table[sha256_hex((eval_set / down).read_bytes())] = ProviderError("config", "bad key")
    with pytest.raises(ProviderError):
        run(eval_set, FakeProvider(table, model="fake"), tmp_path / "other.jsonl")


def test_raw_results_resume_and_rescore(eval_set, tmp_path):
    raw = tmp_path / "raw.jsonl"
    provider = answers(eval_set)
    assert run(eval_set, provider, raw, limit=5).done == 5
    with pytest.raises(FileExistsError):
        run(eval_set, provider, raw)
    again = run(eval_set, provider, raw, resume=True)
    assert (again.done, again.skipped_resume) == (11, 5)
    assert provider.calls == 16  # no file was sent twice
    first_report = to_dict(report(eval_set, raw), 8_800)
    assert first_report == to_dict(report(eval_set, raw), 8_800)  # scoring is deterministic
    assert json.loads(json.dumps(first_report))["overall"]["all"]["accuracy"] == 1.0
    assert "### fake" in to_markdown([report(eval_set, raw)], 8_800)


def test_the_budget_stops_before_a_call_that_could_exceed_it(eval_set, tmp_path):
    model = "claude-opus-5-5"  # priced, so the fake's 1,000 in / 500 out tokens cost money
    provider = replace_model(answers(eval_set), model)
    worst = worst_call_micro_usd(model, 2_000, 16_000, True)
    actual = 1_000 * 4 + 500 * 20  # micro-USD at $4 / $20 per MTok
    budget = Budget(worst + actual)  # room for the worst case after one real call, not two

    async def count(data: bytes, media_type: str) -> int:
        return 2_000

    raw = tmp_path / "raw.jsonl"
    result = run(eval_set, provider, raw, budget=budget, counter=count, concurrency=1)
    assert (result.done, result.stopped_at_budget) == (2, 14)
    assert result.spent_micro_usd == 2 * actual <= budget.cap
    assert budget.reserved == 0


def replace_model(provider: FakeProvider, model: str) -> FakeProvider:
    provider.model = model
    return provider


def test_worst_case_includes_a_fallback_hop():
    alone = worst_call_micro_usd("claude-haiku-5-5", 1_000, 16_000, False)
    assert alone == round(1_000 * 0.10 + 16_000 * 0.50)
    assert worst_call_micro_usd("claude-haiku-5-5", 1_000, 16_000, True) > 10 * alone
    with pytest.raises(ValueError):
        worst_call_micro_usd("no-such-model", 1, 1, False)


def test_percentile_is_nearest_rank():
    assert percentile([], 0.5) is None
    assert percentile([30, 10, 20], 0.5) == 20
    assert percentile(list(range(1, 101)), 0.95) == 95
    assert percentile([7], 0.95) == 7


def test_scoring_reads_the_normalised_fields_and_reassess_reproduces_a_run(eval_set, tmp_path):
    """Every PDF's date returned as printed (the local model's slip). The pipeline reads it day
    first, so the stored fields are right and score 100%. Re-assessing a record saved before
    normalisation existed (no `fields`, the old status) gives exactly what a fresh run gives."""

    def printed_dates(r, x):
        text = r["invoice_date_text"]
        return with_read(x, "invoice_date", text, evidence=text)

    raw = tmp_path / "raw.jsonl"
    run(eval_set, answers(eval_set, printed_dates), raw)
    fresh = load_raw(raw)
    assert any(r["changes"] for r in fresh.values())
    r = report(eval_set, raw)
    assert r.fields["invoice_date"]["all"].rate == 1.0
    assert r.reviewed == 6 * PER_PROBLEM  # only the injected problems

    old = tmp_path / "old.jsonl"
    with old.open("w", encoding="utf-8") as f:
        for rec in fresh.values():
            rec = {k: v for k, v in rec.items() if k not in ("fields", "changes")}
            f.write(json.dumps({**rec, "status": "needs_review", "reasons": []}) + "\n")
    redone = {r["file"]: r for r in reassess(eval_set, load_raw(old))}
    for name, rec in fresh.items():
        for k in ("status", "reasons", "fields", "changes", "extraction"):
            assert redone[name][k] == rec[k], (name, k)
