//! `bank.csv`: the merchant's bank statement (Indian layout: DD/MM/YYYY dates, Indian digit
//! grouping, separate debit and credit columns, running balance).

use chrono::NaiveDate;
use sha2::{Digest, Sha256};

use super::{FileError, ImportKind, Parsed, parse_csv};

pub const HEADER: [&str; 7] = [
    "txn_date",
    "value_date",
    "narration",
    "ref_no",
    "debit",
    "credit",
    "balance",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BankRow {
    pub txn_date: NaiveDate,
    pub value_date: NaiveDate,
    pub narration: String,
    pub ref_no: Option<String>,
    pub debit_paise: i64,
    pub credit_paise: i64,
    pub balance_paise: i64,
    /// Natural key; see [`fingerprint`].
    pub fingerprint: [u8; 32],
}

pub fn parse(bytes: &[u8], account_ref: &str) -> Result<Parsed<BankRow>, FileError> {
    parse_csv(bytes, ImportKind::Bank, &HEADER, |f| {
        let (debit, credit) = (f.money_or_zero(4)?, f.money_or_zero(5)?);
        if debit < 0 || credit < 0 {
            return Err("debit and credit cannot be negative".into());
        }
        if (debit > 0) == (credit > 0) {
            return Err("exactly one of debit and credit must be filled".into());
        }
        let value_date = f.dmy_date(1)?;
        let narration = f.required(2)?;
        let ref_no = f.optional(3);
        let balance = f.money(6)?;
        Ok(BankRow {
            txn_date: f.dmy_date(0)?,
            fingerprint: fingerprint(
                account_ref,
                value_date,
                &narration,
                ref_no.as_deref(),
                debit,
                credit,
                balance,
            ),
            value_date,
            narration,
            ref_no,
            debit_paise: debit,
            credit_paise: credit,
            balance_paise: balance,
        })
    })
}

/// SHA-256 over the normalised fields that identify a bank row.
///
/// Bank statements have no row id and the UTR is often blank. The closing balance changes
/// after every row, so two genuinely identical payments on the same day still get different
/// fingerprints, while the same row seen again in an overlapping statement gets the same one.
///
/// Each field is length-prefixed, so field boundaries can't be confused
/// (`"ab" + "c"` and `"a" + "bc"` hash differently).
pub fn fingerprint(
    account_ref: &str,
    value_date: NaiveDate,
    narration: &str,
    ref_no: Option<&str>,
    debit_paise: i64,
    credit_paise: i64,
    balance_paise: i64,
) -> [u8; 32] {
    let mut hasher = Sha256::new();
    let date = value_date.to_string();
    let amounts = [debit_paise, credit_paise, balance_paise].map(|p| p.to_string());
    for field in [
        account_ref,
        &date,
        narration,
        ref_no.unwrap_or(""),
        &amounts[0],
        &amounts[1],
        &amounts[2],
    ] {
        hasher.update((field.len() as u64).to_le_bytes());
        hasher.update(field.as_bytes());
    }
    hasher.finalize().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = "txn_date,value_date,narration,ref_no,debit,credit,balance\n";

    fn parse_str(body: &str) -> Parsed<BankRow> {
        parse(format!("{HEAD}{body}").as_bytes(), "ACC-1").unwrap()
    }

    #[test]
    fn parses_indian_formats() {
        let p = parse_str(concat!(
            "03/11/2026,03/11/2026,NEFT CR-DEMOPG PAYMENTS PVT LTD,DPGN26110300009,,\"1,46,362.40\",\"10,53,884.10\"\n",
            "05/11/2026,05/11/2026,NEFT DR-SHREE TRADERS RENT NOV,,\"45,000.00\",,\"10,08,884.10\"\n",
        ));
        assert!(p.errors.is_empty(), "{:?}", p.errors);
        assert_eq!(p.rows[0].credit_paise, 14_636_240);
        assert_eq!(p.rows[0].balance_paise, 105_388_410);
        assert_eq!(
            p.rows[0].value_date,
            NaiveDate::from_ymd_opt(2026, 11, 3).unwrap()
        );
        assert_eq!(p.rows[1].debit_paise, 4_500_000);
        assert_eq!(p.rows[1].ref_no, None);
    }

    #[test]
    fn rejects_bad_rows() {
        let p = parse_str(concat!(
            "31/02/2026,31/02/2026,X,R,,\"1.00\",\"2.00\"\n",
            "03/11/2026,03/11/2026,X,R,\"1.00\",\"1.00\",\"2.00\"\n",
            "03/11/2026,03/11/2026,X,R,,,\"2.00\"\n",
            "03/11/2026,03/11/2026,X,R,,\"1,46,362.4O\",\"2.00\"\n",
        ));
        assert!(p.rows.is_empty());
        let reasons: Vec<&str> = p.errors.iter().map(|e| e.reason.as_str()).collect();
        assert!(reasons[0].starts_with("value_date"), "{}", reasons[0]);
        assert!(reasons[1].contains("exactly one"), "{}", reasons[1]);
        assert!(reasons[2].contains("exactly one"), "{}", reasons[2]);
        assert!(reasons[3].starts_with("credit"), "{}", reasons[3]);
    }

    #[test]
    fn identical_payments_differ_by_balance_but_repeats_match() {
        let day = NaiveDate::from_ymd_opt(2026, 11, 3).unwrap();
        let fp = |balance| fingerprint("ACC-1", day, "UPI CR", None, 0, 50_000, balance);
        // Two real Rs 500 credits on the same day: different running balance, different key.
        assert_ne!(fp(100_000), fp(150_000));
        // The same row in an overlapping statement: same key.
        assert_eq!(fp(100_000), fp(100_000));
        // Another account never collides.
        assert_ne!(
            fp(100_000),
            fingerprint("ACC-2", day, "UPI CR", None, 0, 50_000, 100_000)
        );
    }

    #[test]
    fn field_boundaries_cannot_collide() {
        let day = NaiveDate::from_ymd_opt(2026, 11, 3).unwrap();
        assert_ne!(
            fingerprint("A", day, "BC", None, 0, 1, 1),
            fingerprint("AB", day, "C", None, 0, 1, 1)
        );
    }
}
