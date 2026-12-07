//! Money is `i64` paise everywhere. Rupee strings from CSV files are parsed with integer
//! arithmetic only: no float ever touches an amount, so `0.1 + 0.2` problems can't happen.

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MoneyError {
    #[error("amount is empty")]
    Empty,
    #[error("invalid amount {0:?}: expected digits, optional sign, commas and up to 2 decimals")]
    Invalid(String),
    #[error("amount {0:?} has more than 2 decimal places")]
    TooManyDecimals(String),
    #[error("amount {0:?} has misplaced digit-grouping commas")]
    BadGrouping(String),
    #[error("amount {0:?} is too large")]
    Overflow(String),
}

/// Parse a rupee amount into paise.
///
/// Accepts an optional sign, Western (`1,462,362.40`) or Indian (`14,62,362.40`) digit
/// grouping, and 0–2 decimal places. Rejects exponents, 3+ decimals, stray commas and
/// anything that overflows `i64`.
pub fn parse_rupees(text: &str) -> Result<i64, MoneyError> {
    let s = text.trim();
    if s.is_empty() {
        return Err(MoneyError::Empty);
    }
    let invalid = || MoneyError::Invalid(text.to_owned());

    let (negative, unsigned) = match s.as_bytes()[0] {
        b'-' => (true, &s[1..]),
        b'+' => (false, &s[1..]),
        _ => (false, s),
    };
    let (whole, fraction) = match unsigned.split_once('.') {
        Some((w, f)) => (w, Some(f)),
        None => (unsigned, None),
    };

    let digits = whole_digits(whole).map_err(|grouping| {
        if grouping {
            MoneyError::BadGrouping(text.to_owned())
        } else {
            invalid()
        }
    })?;

    let fraction_paise = match fraction {
        None => 0,
        Some(f) if f.is_empty() || !f.bytes().all(|b| b.is_ascii_digit()) => return Err(invalid()),
        Some(f) if f.len() > 2 => return Err(MoneyError::TooManyDecimals(text.to_owned())),
        // "5" means 50 paise, "05" means 5 paise.
        Some(f) => {
            f.bytes().fold(0, |acc, b| acc * 10 + i64::from(b - b'0'))
                * 10_i64.pow(2 - f.len() as u32)
        }
    };

    let overflow = || MoneyError::Overflow(text.to_owned());
    let mut rupees: i64 = 0;
    for b in digits.bytes() {
        rupees = rupees
            .checked_mul(10)
            .and_then(|r| r.checked_add(i64::from(b - b'0')))
            .ok_or_else(overflow)?;
    }
    let paise = rupees
        .checked_mul(100)
        .and_then(|p| p.checked_add(fraction_paise))
        .ok_or_else(overflow)?;
    Ok(if negative { -paise } else { paise })
}

/// Validate the integer part and strip its commas.
/// `Err(true)` means bad comma placement, `Err(false)` means not a number at all.
fn whole_digits(whole: &str) -> Result<String, bool> {
    if whole.is_empty() || !whole.bytes().all(|b| b.is_ascii_digit() || b == b',') {
        return Err(false);
    }
    if whole.contains(',') {
        // Groups: first 1–3 digits, middle 2 (Indian) or 3 (Western), last exactly 3.
        let groups: Vec<&str> = whole.split(',').collect();
        let (first, rest) = groups
            .split_first()
            .expect("split yields at least one part");
        let (last, middle) = rest
            .split_last()
            .expect("contains a comma, so rest is non-empty");
        let ok = (1..=3).contains(&first.len())
            && last.len() == 3
            && middle.iter().all(|g| g.len() == 2 || g.len() == 3);
        if !ok {
            return Err(true);
        }
    }
    Ok(whole.replace(',', ""))
}

/// Format paise as rupees, e.g. `146236240` -> `1462362.40` or `14,62,362.40` (Indian).
pub fn format_rupees(paise: i64, indian_grouping: bool) -> String {
    let sign = if paise < 0 { "-" } else { "" };
    let abs = paise.unsigned_abs();
    let (rupees, fraction) = (abs / 100, abs % 100);
    let whole = if indian_grouping {
        group_indian(rupees)
    } else {
        rupees.to_string()
    };
    format!("{sign}{whole}.{fraction:02}")
}

fn group_indian(rupees: u64) -> String {
    let digits = rupees.to_string();
    if digits.len() <= 3 {
        return digits;
    }
    let (head, tail) = digits.split_at(digits.len() - 3);
    let mut groups: Vec<&str> = Vec::new();
    let mut rest = head;
    while rest.len() > 2 {
        let (h, g) = rest.split_at(rest.len() - 2);
        groups.push(g);
        rest = h;
    }
    if !rest.is_empty() {
        groups.push(rest);
    }
    groups.reverse();
    groups.push(tail);
    groups.join(",")
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn parses_common_forms() {
        for (text, paise) in [
            ("0", 0),
            ("0.00", 0),
            ("1499.00", 149_900),
            ("1499", 149_900),
            ("1499.5", 149_950),
            ("1499.05", 149_905),
            ("-500.00", -50_000),
            ("+12.34", 1_234),
            ("  42.10 ", 4_210),
            ("1,46,362.40", 14_636_240), // Indian grouping
            ("146,362.40", 14_636_240),  // Western grouping
            ("12,34,56,789.01", 12_345_678_901),
            ("1,234,567.00", 123_456_700),
        ] {
            assert_eq!(parse_rupees(text), Ok(paise), "{text}");
        }
    }

    #[test]
    fn rejects_malformed() {
        use MoneyError::*;
        for (text, expected) in [
            ("", Empty),
            ("   ", Empty),
            ("433.005", TooManyDecimals("433.005".into())),
            ("1,46,362.405", TooManyDecimals("1,46,362.405".into())),
            ("1e5", Invalid("1e5".into())),
            ("12a.50", Invalid("12a.50".into())),
            ("1,46,362.4O", Invalid("1,46,362.4O".into())),
            ("12.", Invalid("12.".into())),
            (".5", Invalid(".5".into())),
            ("--5", Invalid("--5".into())),
            ("12.3.4", Invalid("12.3.4".into())),
            ("1,2,3", BadGrouping("1,2,3".into())),
            (",123", BadGrouping(",123".into())),
            ("1234,567", BadGrouping("1234,567".into())),
            (
                "92233720368547758.08",
                Overflow("92233720368547758.08".into()),
            ),
        ] {
            assert_eq!(parse_rupees(text), Err(expected), "{text:?}");
        }
    }

    #[test]
    fn formats_like_the_generator() {
        assert_eq!(format_rupees(14_636_240, true), "1,46,362.40");
        assert_eq!(format_rupees(14_636_240, false), "146362.40");
        assert_eq!(format_rupees(-50_000, true), "-500.00");
        assert_eq!(format_rupees(5, false), "0.05");
    }

    proptest! {
        /// Whatever amount we format, parsing gives the same paise back, in both groupings.
        #[test]
        fn round_trips(paise in -1_000_000_000_000_000_i64..1_000_000_000_000_000_i64) {
            prop_assert_eq!(parse_rupees(&format_rupees(paise, false)), Ok(paise));
            prop_assert_eq!(parse_rupees(&format_rupees(paise, true)), Ok(paise));
        }
    }
}
