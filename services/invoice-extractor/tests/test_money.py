"""The paise parser: the same cases as recon-engine's money.rs tests, plus invoice extras."""

import pytest
from hypothesis import given
from hypothesis import strategies as st

from datagen.money import format_rupees
from invoice_extractor.gst.money import (
    MoneyError,
    parse_amount,
    parse_rate_bp,
    parse_rupees,
)


@pytest.mark.parametrize(
    ("text", "paise"),
    [
        ("0", 0),
        ("0.00", 0),
        ("1499.00", 149_900),
        ("1499", 149_900),
        ("1499.5", 149_950),
        ("1499.05", 149_905),
        ("-500.00", -50_000),
        ("+12.34", 1_234),
        ("  42.10 ", 4_210),
        ("1,46,362.40", 14_636_240),
        ("146,362.40", 14_636_240),
        ("12,34,56,789.01", 12_345_678_901),
        ("1,234,567.00", 123_456_700),
    ],
)
def test_parses_like_the_rust_parser(text: str, paise: int) -> None:
    assert parse_rupees(text) == paise


@pytest.mark.parametrize(
    ("text", "kind"),
    [
        ("", "empty"),
        ("   ", "empty"),
        ("433.005", "too_many_decimals"),
        ("1,46,362.405", "too_many_decimals"),
        ("1e5", "invalid"),
        ("12a.50", "invalid"),
        ("1,46,362.4O", "invalid"),
        ("12.", "invalid"),
        (".5", "invalid"),
        ("--5", "invalid"),
        ("12.3.4", "invalid"),
        ("1,2,3", "bad_grouping"),
        (",123", "bad_grouping"),
        ("1234,567", "bad_grouping"),
        ("92233720368547758.08", "overflow"),
        ("١٢٣", "invalid"),  # Arabic-Indic digits: str.isdigit() says yes, int() would accept
    ],
)
def test_rejects_like_the_rust_parser(text: str, kind: str) -> None:
    with pytest.raises(MoneyError) as e:
        parse_rupees(text)
    assert e.value.kind == kind


@given(st.integers(min_value=-(10**17), max_value=10**17), st.booleans())
def test_round_trips_the_generators_format(paise: int, indian: bool) -> None:
    assert parse_rupees(format_rupees(paise, indian_grouping=indian)) == paise


@pytest.mark.parametrize(
    ("text", "paise"),
    [
        ("₹ 1,23,721.00", 12_372_100),
        ("₹1,23,721", 12_372_100),
        ("Rs. 500", 50_000),
        ("rs 500.5", 50_050),
        ("INR 12.50", 1_250),
        ("500/-", 50_000),
        ("1,500.00 INR", 150_000),
        ("-₹0.28", -28),
        ("₹-0.28", -28),
        ("-0.28", -28),
    ],
)
def test_parse_amount_strips_currency_marks(text: str, paise: int) -> None:
    assert parse_amount(text) == paise


@pytest.mark.parametrize("text", ["₹", "Rs.", "₹ 12.345", "USD 5", "5 ₹ 5"])
def test_parse_amount_rejects(text: str) -> None:
    with pytest.raises(ValueError):
        parse_amount(text)


@pytest.mark.parametrize(
    ("text", "bp"),
    [("18%", 1800), ("18", 1800), (" 5 % ", 500), ("0.25%", 25), ("1.5", 150), ("0", 0)],
)
def test_rate_in_basis_points(text: str, bp: int) -> None:
    assert parse_rate_bp(text) == bp


@pytest.mark.parametrize("text", ["", "%", "18.125%", "-5%", "abc", "101%", "1e1"])
def test_rate_rejects(text: str) -> None:
    with pytest.raises(ValueError):
        parse_rate_bp(text)
