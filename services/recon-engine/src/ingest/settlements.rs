//! `settlements.csv`: the gateway's settlement report, one row per transaction.

use chrono::{DateTime, NaiveDate, Utc};

use super::orders::METHODS;
use super::{FileError, ImportKind, Parsed, parse_csv};

pub const HEADER: [&str; 13] = [
    "settlement_id",
    "settlement_utr",
    "settled_on",
    "txn_type",
    "txn_id",
    "payment_id",
    "order_ref",
    "txn_at",
    "method",
    "gross",
    "fee",
    "gst_on_fee",
    "net",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettlementRow {
    pub txn_id: String,
    pub txn_type: String,
    pub payment_id: String,
    pub order_ref: String,
    pub settlement_id: String,
    pub settlement_utr: Option<String>,
    pub settled_on: NaiveDate,
    pub txn_at: DateTime<Utc>,
    pub method: String,
    pub gross_paise: i64,
    pub fee_paise: i64,
    pub gst_paise: i64,
    pub net_paise: i64,
}

pub fn parse(bytes: &[u8]) -> Result<Parsed<SettlementRow>, FileError> {
    parse_csv(bytes, ImportKind::Settlements, &HEADER, |f| {
        let txn_type = f.one_of(3, &["payment", "refund"])?;
        let (gross, fee, gst, net) = (f.money(9)?, f.money(10)?, f.money(11)?, f.money(12)?);
        match txn_type.as_str() {
            "payment" if gross <= 0 => return Err("gross: a payment must be positive".into()),
            "refund" if gross >= 0 => return Err("gross: a refund must be negative".into()),
            _ => {}
        }
        if fee < 0 || gst < 0 {
            return Err("fee and gst_on_fee cannot be negative".into());
        }
        // The report must be internally consistent; whether the fee is *correct* is the
        // matcher's fee check (week 2), not a parse error.
        if gross - fee - gst != net {
            return Err(format!(
                "net {} does not equal gross {} - fee {} - gst_on_fee {}",
                f.text(12),
                f.text(9),
                f.text(10),
                f.text(11)
            ));
        }
        Ok(SettlementRow {
            settlement_id: f.required(0)?,
            settlement_utr: f.optional(1),
            settled_on: f.iso_date(2)?,
            txn_type,
            txn_id: f.required(4)?,
            payment_id: f.required(5)?,
            order_ref: f.required(6)?,
            txn_at: f.timestamp(7)?,
            method: f.one_of(8, &METHODS)?,
            gross_paise: gross,
            fee_paise: fee,
            gst_paise: gst,
            net_paise: net,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = "settlement_id,settlement_utr,settled_on,txn_type,txn_id,payment_id,order_ref,txn_at,method,gross,fee,gst_on_fee,net\n";

    fn parse_str(body: &str) -> Parsed<SettlementRow> {
        parse(format!("{HEAD}{body}").as_bytes()).unwrap()
    }

    #[test]
    fn parses_payment_and_refund_rows() {
        let p = parse_str(concat!(
            "setl_1,DPGN26110400017,2026-11-04,payment,pay_1,pay_1,ORD-1,2026-11-02T14:05:11+05:30,card,1499.00,29.98,5.40,1463.62\n",
            "setl_1,,2026-11-04,refund,rfnd_1,pay_2,ORD-2,2026-11-03T10:15:00+05:30,upi,-500.00,0.00,0.00,-500.00\n",
        ));
        assert!(p.errors.is_empty(), "{:?}", p.errors);
        assert_eq!(p.rows[0].net_paise, 146_362);
        assert_eq!(p.rows[0].settlement_utr.as_deref(), Some("DPGN26110400017"));
        assert_eq!(p.rows[1].settlement_utr, None, "blank UTR becomes None");
        assert_eq!(p.rows[1].gross_paise, -50_000);
    }

    #[test]
    fn rejects_inconsistent_rows() {
        let p = parse_str(concat!(
            "setl_1,U,2026-11-04,payment,pay_1,pay_1,ORD-1,2026-11-02T14:05:11+05:30,card,1499.00,29.98,5.40,1463.63\n",
            "setl_1,U,2026-11-04,refund,rfnd_1,pay_2,ORD-2,2026-11-03T10:15:00+05:30,upi,500.00,0.00,0.00,500.00\n",
            "setl_1,U,2026-02-31,payment,pay_3,pay_3,ORD-3,2026-11-02T14:05:11+05:30,upi,10.00,0.00,0.00,10.00\n",
            "setl_1,U,2026-11-04,chargeback,c_1,pay_4,ORD-4,2026-11-02T14:05:11+05:30,upi,10.00,0.00,0.00,10.00\n",
        ));
        assert!(p.rows.is_empty());
        let reasons: Vec<&str> = p.errors.iter().map(|e| e.reason.as_str()).collect();
        assert!(reasons[0].contains("does not equal"), "{}", reasons[0]);
        assert!(
            reasons[1].contains("refund must be negative"),
            "{}",
            reasons[1]
        );
        assert!(reasons[2].starts_with("settled_on"), "{}", reasons[2]);
        assert!(reasons[3].starts_with("txn_type"), "{}", reasons[3]);
    }
}
