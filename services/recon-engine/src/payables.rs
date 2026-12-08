//! Payables: approved purchase invoices received from invoice-extractor (DOCUMENTATION §7.9).
//!
//! `receive` is idempotent on the bill key (supplier GSTIN, financial year, invoice number),
//! because the extractor's outbox delivers at least once:
//! - a new key is inserted (`Created`);
//! - the same key with the same content is the same delivery again (`Duplicate`);
//! - the same key with different content is a `Conflict`, never silently overwritten.
//!
//! Input is validated here even though the extractor validated it: this is recon-engine's
//! boundary, and the database CHECKs are the last line behind it.

use chrono::{DateTime, Datelike, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;

/// What `POST /payables` accepts.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewPayable {
    pub supplier_gstin: String,
    pub supplier_name: String,
    pub invoice_no: String,
    pub invoice_date: NaiveDate,
    pub financial_year: String,
    pub total_paise: i64,
    /// The taxable value (before GST). Optional, so a payable queued by an older extractor
    /// still delivers; without it the TDS rule can't match the payable (§7.10).
    #[serde(default)]
    pub taxable_paise: Option<i64>,
    pub source_invoice_id: i64,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct Payable {
    pub id: i64,
    pub supplier_gstin: String,
    pub supplier_name: String,
    pub invoice_no: String,
    pub invoice_date: NaiveDate,
    pub financial_year: String,
    pub total_paise: i64,
    pub taxable_paise: Option<i64>,
    pub source_invoice_id: i64,
    pub received_at: DateTime<Utc>,
}

#[derive(Debug)]
pub enum Received {
    Created(Payable),
    Duplicate(Payable),
    /// The existing payable, and the fields that differ from the request.
    Conflict(Payable, Vec<&'static str>),
}

const CHARSET: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";

/// The GSTN mod-36 check character over the first 14 characters (same algorithm as the
/// extractor's `gst/gstin.py`; tested here against published GSTINs).
pub fn gstin_check_char(first14: &str) -> Option<char> {
    if first14.len() != 14 {
        return None;
    }
    let mut total = 0u32;
    for (i, b) in first14.bytes().enumerate() {
        let value = CHARSET.iter().position(|&c| c == b)? as u32;
        let product = value * if i % 2 == 0 { 1 } else { 2 };
        total += product / 36 + product % 36;
    }
    Some(CHARSET[((36 - total % 36) % 36) as usize] as char)
}

fn gstin_ok(g: &str) -> bool {
    let b = g.as_bytes();
    b.len() == 15
        && b[..2].iter().all(u8::is_ascii_digit)
        && b[2..7].iter().all(u8::is_ascii_uppercase)
        && b[7..11].iter().all(u8::is_ascii_digit)
        && b[11].is_ascii_uppercase()
        && (b[12].is_ascii_uppercase() || (b'1'..=b'9').contains(&b[12]))
        && b[13] == b'Z'
        && gstin_check_char(&g[..14]) == Some(b[14] as char)
}

/// Indian financial year (April to March) as "2026-27".
pub fn financial_year(d: NaiveDate) -> String {
    let start = if d.month() >= 4 {
        d.year()
    } else {
        d.year() - 1
    };
    format!("{start}-{:02}", (start + 1) % 100)
}

/// Every problem with the request, so the sender gets them all at once.
pub fn validate(p: &NewPayable) -> Result<(), Vec<String>> {
    let mut problems = Vec::new();
    if !gstin_ok(&p.supplier_gstin) {
        problems.push(format!(
            "supplier_gstin {:?} is not a valid GSTIN (format or check character)",
            p.supplier_gstin
        ));
    }
    let name = p.supplier_name.trim();
    if name.is_empty() || name.chars().count() > 200 {
        problems.push("supplier_name must be 1-200 characters".into());
    }
    let no = &p.invoice_no;
    if no.is_empty()
        || no.len() > 16
        || !no
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'-' || b == b'/')
    {
        problems.push(format!(
            "invoice_no {no:?} must be 1-16 characters of A-Z, 0-9, '-' and '/' (normalised)"
        ));
    }
    if p.financial_year != financial_year(p.invoice_date) {
        problems.push(format!(
            "financial_year {:?} does not match invoice_date {} (expected {:?})",
            p.financial_year,
            p.invoice_date,
            financial_year(p.invoice_date)
        ));
    }
    if p.total_paise < 0 {
        problems.push("total_paise must be >= 0".into());
    }
    if let Some(t) = p.taxable_paise
        && p.total_paise >= 0 // a bad total is already reported
        && !(0..=p.total_paise).contains(&t)
    {
        problems.push("taxable_paise must be between 0 and total_paise".into());
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems)
    }
}

fn differences(existing: &Payable, new: &NewPayable) -> Vec<&'static str> {
    let mut d = Vec::new();
    if existing.supplier_name != new.supplier_name.trim() {
        d.push("supplier_name");
    }
    if existing.invoice_date != new.invoice_date {
        d.push("invoice_date");
    }
    if existing.total_paise != new.total_paise {
        d.push("total_paise");
    }
    if existing.taxable_paise != new.taxable_paise {
        d.push("taxable_paise");
    }
    if existing.source_invoice_id != new.source_invoice_id {
        d.push("source_invoice_id");
    }
    d
}

/// Insert, or recognise a repeat. `ON CONFLICT DO NOTHING` makes two concurrent deliveries
/// of the same bill safe: one inserts, the other reads the winner.
pub async fn receive(pool: &PgPool, p: &NewPayable) -> Result<Received, sqlx::Error> {
    let inserted: Option<Payable> = sqlx::query_as(concat!(
        "INSERT INTO payables (supplier_gstin, supplier_name, invoice_no, invoice_date, ",
        "financial_year, total_paise, taxable_paise, source_invoice_id) ",
        "VALUES ($1, $2, $3, $4, $5, $6, $7, $8) ",
        "ON CONFLICT ON CONSTRAINT payables_bill_key DO NOTHING ",
        "RETURNING id, supplier_gstin, supplier_name, invoice_no, invoice_date, ",
        "financial_year, total_paise, taxable_paise, source_invoice_id, received_at"
    ))
    .bind(&p.supplier_gstin)
    .bind(p.supplier_name.trim())
    .bind(&p.invoice_no)
    .bind(p.invoice_date)
    .bind(&p.financial_year)
    .bind(p.total_paise)
    .bind(p.taxable_paise)
    .bind(p.source_invoice_id)
    .fetch_optional(pool)
    .await?;
    if let Some(payable) = inserted {
        return Ok(Received::Created(payable));
    }
    let existing: Payable = sqlx::query_as(concat!(
        "SELECT id, supplier_gstin, supplier_name, invoice_no, invoice_date, ",
        "financial_year, total_paise, taxable_paise, source_invoice_id, received_at FROM payables ",
        "WHERE supplier_gstin = $1 AND financial_year = $2 AND invoice_no = $3"
    ))
    .bind(&p.supplier_gstin)
    .bind(&p.financial_year)
    .bind(&p.invoice_no)
    .fetch_one(pool)
    .await?;
    let diff = differences(&existing, p);
    Ok(if diff.is_empty() {
        Received::Duplicate(existing)
    } else {
        Received::Conflict(existing, diff)
    })
}

#[derive(Debug, Serialize)]
pub struct PayablePage {
    pub payables: Vec<Payable>,
    pub next_after_id: Option<i64>,
}

/// Keyset page in id order, optionally for one supplier.
pub async fn list(
    pool: &PgPool,
    supplier_gstin: Option<&str>,
    after_id: i64,
    limit: i64,
) -> Result<PayablePage, sqlx::Error> {
    let payables: Vec<Payable> = sqlx::query_as(concat!(
        "SELECT id, supplier_gstin, supplier_name, invoice_no, invoice_date, ",
        "financial_year, total_paise, taxable_paise, source_invoice_id, received_at FROM payables ",
        "WHERE id > $1 AND ($2::text IS NULL OR supplier_gstin = $2) ",
        "ORDER BY id LIMIT $3"
    ))
    .bind(after_id)
    .bind(supplier_gstin)
    .bind(limit)
    .fetch_all(pool)
    .await?;
    let next_after_id = if payables.len() as i64 == limit {
        payables.last().map(|p| p.id)
    } else {
        None
    };
    Ok(PayablePage {
        payables,
        next_after_id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid() -> NewPayable {
        NewPayable {
            supplier_gstin: "27AAPFU0939F1ZV".into(),
            supplier_name: "Shree Ganesh Packaging Pvt Ltd".into(),
            invoice_no: "INV/26-27/0042".into(),
            invoice_date: NaiveDate::from_ymd_opt(2026, 10, 17).unwrap(),
            financial_year: "2026-27".into(),
            total_paise: 12_372_100,
            taxable_paise: Some(10_484_830),
            source_invoice_id: 7,
        }
    }

    #[test]
    fn check_character_matches_published_gstins() {
        for g in [
            "27AAPFU0939F1ZV",
            "29AAGCB7383J1Z4",
            "33AAACH7409R1Z8",
            "27AAACR5055K1Z7",
            "24AAACC1206D1ZM",
        ] {
            assert_eq!(gstin_check_char(&g[..14]), g.chars().last(), "{g}");
            assert!(gstin_ok(g), "{g}");
        }
        assert!(!gstin_ok("27AAPFU0939F1ZW")); // wrong check character
        assert!(!gstin_ok("27aapfu0939f1zv")); // must already be normalised
        assert!(!gstin_ok("27AAPFU0939F0ZV")); // entity number 0
        assert_eq!(gstin_check_char("27AAPFU0939F1"), None);
    }

    #[test]
    fn financial_year_runs_april_to_march() {
        let d = |y, m, day| NaiveDate::from_ymd_opt(y, m, day).unwrap();
        assert_eq!(financial_year(d(2027, 3, 31)), "2026-27");
        assert_eq!(financial_year(d(2027, 4, 1)), "2027-28");
        assert_eq!(financial_year(d(2099, 12, 31)), "2099-00");
    }

    #[test]
    fn validation_reports_every_problem() {
        assert!(validate(&valid()).is_ok());
        let bad = NewPayable {
            supplier_gstin: "27AAPFU0939F1ZW".into(),
            supplier_name: " ".into(),
            invoice_no: "inv 42".into(),
            financial_year: "2025-26".into(),
            total_paise: -1,
            ..valid()
        };
        assert_eq!(validate(&bad).unwrap_err().len(), 5);
        let long = NewPayable {
            invoice_no: "A".repeat(17),
            ..valid()
        };
        assert_eq!(validate(&long).unwrap_err().len(), 1);
        let over = NewPayable {
            taxable_paise: Some(12_372_101),
            ..valid()
        };
        assert_eq!(validate(&over).unwrap_err().len(), 1);
        let unknown = NewPayable {
            taxable_paise: None,
            ..valid()
        };
        assert!(validate(&unknown).is_ok());
    }
}
