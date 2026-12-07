import random

import pytest

from datagen.money import div_round_half_up, format_rupees, parse_rupees


@pytest.mark.parametrize(
    ("numerator", "denominator", "expected"),
    [
        (0, 100, 0),
        (149, 100, 1),  # below half -> down
        (150, 100, 2),  # exactly half -> up
        (151, 100, 2),
        (539_640, 100_000, 5),  # 5.3964 -> 5
        (2_998_000, 10_000, 300),  # 299.8 -> 300
    ],
)
def test_div_round_half_up(numerator: int, denominator: int, expected: int) -> None:
    assert div_round_half_up(numerator, denominator) == expected


def test_div_round_half_up_rejects_negative() -> None:
    with pytest.raises(ValueError):
        div_round_half_up(-1, 100)


def test_card_fee_example_from_docs() -> None:
    # Rs 1499.00 by card at 200 bps: fee Rs 29.98, GST 18% of 29.98 = 5.3964 -> Rs 5.40.
    fee = div_round_half_up(149_900 * 200, 10_000)
    gst = div_round_half_up(fee * 18, 100)
    assert (fee, gst) == (2_998, 540)
    assert 149_900 - fee - gst == 146_362


@pytest.mark.parametrize(
    ("paise", "plain", "indian"),
    [
        (0, "0.00", "0.00"),
        (5, "0.05", "0.05"),
        (149_900, "1499.00", "1,499.00"),
        (14_636_240, "146362.40", "1,46,362.40"),
        (123_456_789_01, "123456789.01", "12,34,56,789.01"),
        (-50_000, "-500.00", "-500.00"),
    ],
)
def test_format_rupees(paise: int, plain: str, indian: str) -> None:
    assert format_rupees(paise) == plain
    assert format_rupees(paise, indian_grouping=True) == indian


def test_round_trip_random_amounts() -> None:
    rng = random.Random(0)
    for _ in range(5_000):
        paise = rng.randint(-(10**12), 10**12)
        assert parse_rupees(format_rupees(paise)) == paise
        assert parse_rupees(format_rupees(paise, indian_grouping=True)) == paise


@pytest.mark.parametrize("bad", ["", "abc", "1.234", "1e5", "12.3.4", "--5"])
def test_parse_rupees_rejects_malformed(bad: str) -> None:
    with pytest.raises(ValueError):
        parse_rupees(bad)
