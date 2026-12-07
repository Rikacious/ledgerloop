//! `orders.csv`: the store's order export, one row per order.

use chrono::{DateTime, NaiveDate, Utc};

use super::fields::ist;
use super::{FileError, ImportKind, Parsed, parse_csv};

pub const HEADER: [&str; 8] = [
    "order_id",
    "created_at",
    "customer_ref",
    "amount",
    "payment_method",
    "payment_id",
    "status",
    "refunded_amount",
];
pub const METHODS: [&str; 4] = ["upi", "card", "netbanking", "wallet"];
const STATUSES: [&str; 3] = ["paid", "refunded", "partially_refunded"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrderRow {
    pub order_id: String,
    pub created_at: DateTime<Utc>,
    /// IST calendar day of `created_at`.
    pub business_date: NaiveDate,
    pub customer_ref: String,
    pub amount_paise: i64,
    pub payment_method: String,
    pub payment_id: String,
    pub status: String,
    pub refunded_paise: i64,
}

pub fn parse(bytes: &[u8]) -> Result<Parsed<OrderRow>, FileError> {
    parse_csv(bytes, ImportKind::Orders, &HEADER, |f| {
        let created_at = f.timestamp(1)?;
        let amount_paise = f.money(3)?;
        if amount_paise <= 0 {
            return Err("amount: must be greater than zero".into());
        }
        let refunded_paise = f.money(7)?;
        let status = f.one_of(6, &STATUSES)?;
        // The status must agree with the refunded amount.
        let consistent = match status.as_str() {
            "paid" => refunded_paise == 0,
            "refunded" => refunded_paise == amount_paise,
            _ => refunded_paise > 0 && refunded_paise < amount_paise,
        };
        if !consistent {
            return Err(format!(
                "status {status:?} does not match refunded_amount {} for amount {}",
                f.text(7),
                f.text(3)
            ));
        }
        Ok(OrderRow {
            order_id: f.required(0)?,
            created_at,
            business_date: created_at.with_timezone(&ist()).date_naive(),
            customer_ref: f.required(2)?,
            amount_paise,
            payment_method: f.one_of(4, &METHODS)?,
            payment_id: f.required(5)?,
            status,
            refunded_paise,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = "order_id,created_at,customer_ref,amount,payment_method,payment_id,status,refunded_amount\n";

    fn parse_str(body: &str) -> Parsed<OrderRow> {
        parse(format!("{HEAD}{body}").as_bytes()).unwrap()
    }

    #[test]
    fn parses_a_valid_row_and_converts_ist_to_utc() {
        let p = parse_str("ORD-1,2026-11-02T00:30:00+05:30,C1,1499.00,card,pay_1,paid,0.00\n");
        assert!(p.errors.is_empty(), "{:?}", p.errors);
        let row = &p.rows[0];
        assert_eq!(row.amount_paise, 149_900);
        assert_eq!(row.created_at.to_rfc3339(), "2026-11-01T19:00:00+00:00");
        // 00:30 IST on 2 Nov is still 1 Nov in UTC, but the business day is 2 Nov.
        assert_eq!(
            row.business_date,
            NaiveDate::from_ymd_opt(2026, 11, 2).unwrap()
        );
    }

    #[test]
    fn reports_each_bad_row_with_its_line_and_keeps_going() {
        let p = parse_str(concat!(
            "ORD-1,2026-11-02T10:00:00+05:30,C1,433.00,upi,pay_1,paid,0.00\n",
            "ORD-1,2026-11-02T10:00:00+05:30,C1,433.005,upi,pay_1,paid,0.00\n",
            "ORD-2,2026-02-31T10:00:00+05:30,C1,10.00,upi,pay_2,paid,0.00\n",
            "ORD-3,2026-11-02T10:00:00,C1,10.00,upi,pay_3,paid,0.00\n",
            "ORD-4,2026-11-02T10:00:00+05:30,C1,10.00,upi,pay_4,paid\n",
            "ORD-5,2026-11-02T10:00:00+05:30,C1,10.00,cash,pay_5,paid,0.00\n",
            "ORD-6,2026-11-02T10:00:00+05:30,C1,10.00,upi,pay_6,refunded,4.00\n",
            "ORD-7,2026-11-02T10:00:00+05:30,C1,10.00,upi,pay_7,partially_refunded,4.00\n",
        ));
        assert_eq!(p.rows.len(), 2);
        let lines: Vec<u32> = p.errors.iter().map(|e| e.line_no).collect();
        assert_eq!(lines, [3, 4, 5, 6, 7, 8]);
        let reasons: Vec<&str> = p.errors.iter().map(|e| e.reason.as_str()).collect();
        assert!(
            reasons[0].contains("more than 2 decimal places"),
            "{}",
            reasons[0]
        );
        assert!(reasons[1].starts_with("created_at"), "{}", reasons[1]);
        assert!(reasons[2].contains("with offset"), "{}", reasons[2]);
        assert_eq!(reasons[3], "expected 8 columns, found 7");
        assert!(reasons[4].contains("not one of"), "{}", reasons[4]);
        assert!(reasons[5].contains("does not match"), "{}", reasons[5]);
        assert_eq!(
            p.errors[0].raw_line,
            "ORD-1,2026-11-02T10:00:00+05:30,C1,433.005,upi,pay_1,paid,0.00"
        );
    }

    #[test]
    fn rejects_a_file_with_the_wrong_header() {
        let err = parse(b"txn_date,value_date,narration\n1,2,3\n").unwrap_err();
        assert!(matches!(
            err,
            FileError::BadHeader {
                kind: ImportKind::Orders,
                ..
            }
        ));
    }

    #[test]
    fn accepts_crlf_and_a_byte_order_mark() {
        let body = format!(
            "\u{feff}{}ORD-1,2026-11-02T10:00:00+05:30,C1,1.00,upi,pay_1,paid,0.00\r\n",
            HEAD.replace('\n', "\r\n")
        );
        let p = parse(body.as_bytes()).unwrap();
        assert_eq!((p.rows.len(), p.errors.len()), (1, 0));
    }

    #[test]
    fn rejects_an_empty_file() {
        assert_eq!(parse(b"  \n").unwrap_err(), FileError::Empty);
    }
}
