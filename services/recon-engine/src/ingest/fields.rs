//! Typed access to the fields of one CSV record. Every getter returns an error message that
//! names the column, so a rejected row explains itself.

use chrono::{DateTime, FixedOffset, NaiveDate, Utc};
use csv::StringRecord;

use crate::money::parse_rupees;

/// India Standard Time: a fixed UTC+05:30 with no daylight saving, so a fixed offset is exact.
pub fn ist() -> FixedOffset {
    FixedOffset::east_opt(5 * 3600 + 30 * 60).expect("valid offset")
}

pub struct Fields<'a> {
    record: &'a StringRecord,
    header: &'a [&'a str],
}

impl<'a> Fields<'a> {
    pub(crate) fn new(record: &'a StringRecord, header: &'a [&'a str]) -> Self {
        Self { record, header }
    }

    fn name(&self, i: usize) -> &str {
        self.header[i]
    }

    /// Trimmed text; may be empty.
    pub fn text(&self, i: usize) -> &str {
        self.record.get(i).unwrap_or("").trim()
    }

    pub fn required(&self, i: usize) -> Result<String, String> {
        match self.text(i) {
            "" => Err(format!("{}: is required", self.name(i))),
            s => Ok(s.to_owned()),
        }
    }

    /// Empty text becomes `None` (blank UTRs and bank references are normal).
    pub fn optional(&self, i: usize) -> Option<String> {
        Some(self.text(i))
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    }

    pub fn money(&self, i: usize) -> Result<i64, String> {
        parse_rupees(self.text(i)).map_err(|e| format!("{}: {e}", self.name(i)))
    }

    /// Money that may be blank (bank debit/credit columns): blank means zero.
    pub fn money_or_zero(&self, i: usize) -> Result<i64, String> {
        if self.text(i).is_empty() {
            Ok(0)
        } else {
            self.money(i)
        }
    }

    /// ISO calendar date, `YYYY-MM-DD`.
    pub fn iso_date(&self, i: usize) -> Result<NaiveDate, String> {
        NaiveDate::parse_from_str(self.text(i), "%Y-%m-%d").map_err(|e| {
            format!(
                "{}: {:?} is not a valid YYYY-MM-DD date ({e})",
                self.name(i),
                self.text(i)
            )
        })
    }

    /// Indian statement date, `DD/MM/YYYY`.
    pub fn dmy_date(&self, i: usize) -> Result<NaiveDate, String> {
        NaiveDate::parse_from_str(self.text(i), "%d/%m/%Y").map_err(|e| {
            format!(
                "{}: {:?} is not a valid DD/MM/YYYY date ({e})",
                self.name(i),
                self.text(i)
            )
        })
    }

    /// RFC 3339 timestamp with an explicit UTC offset, returned in UTC. A timestamp without
    /// an offset is rejected: guessing the time zone would silently shift business days.
    pub fn timestamp(&self, i: usize) -> Result<DateTime<Utc>, String> {
        DateTime::parse_from_rfc3339(self.text(i))
            .map(|t| t.with_timezone(&Utc))
            .map_err(|e| {
                format!(
                    "{}: {:?} is not an ISO-8601 timestamp with offset ({e})",
                    self.name(i),
                    self.text(i)
                )
            })
    }

    pub fn one_of(&self, i: usize, allowed: &[&str]) -> Result<String, String> {
        let value = self.text(i);
        if allowed.contains(&value) {
            Ok(value.to_owned())
        } else {
            Err(format!(
                "{}: {value:?} is not one of {}",
                self.name(i),
                allowed.join(", ")
            ))
        }
    }
}
