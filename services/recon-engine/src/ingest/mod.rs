//! CSV parsing and validation for the three input files.
//!
//! Each parser turns raw bytes into `Parsed<T>`: the valid, normalised rows plus one
//! `RowError` per rejected row. A bad row never stops the import; only a wrong header
//! (meaning the wrong kind of file was uploaded) rejects the whole file.

pub mod bank;
mod fields;
pub mod orders;
pub mod settlements;

use std::fmt;
use std::str::FromStr;

use csv::{ReaderBuilder, StringRecord};
use serde::{Deserialize, Serialize};

pub use fields::Fields;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImportKind {
    Orders,
    Settlements,
    Bank,
}

impl ImportKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Orders => "orders",
            Self::Settlements => "settlements",
            Self::Bank => "bank",
        }
    }

    /// Second key of the per-kind import advisory lock (`importer.rs`, decision 25).
    pub fn lock_key(self) -> i32 {
        match self {
            Self::Orders => 1,
            Self::Settlements => 2,
            Self::Bank => 3,
        }
    }
}

impl fmt::Display for ImportKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ImportKind {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "orders" => Ok(Self::Orders),
            "settlements" => Ok(Self::Settlements),
            "bank" => Ok(Self::Bank),
            other => Err(format!(
                "unknown kind {other:?}: expected orders, settlements or bank"
            )),
        }
    }
}

/// A rejected row, with enough context for a person to find and fix it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RowError {
    /// 1-based line in the file (line 1 is the header).
    pub line_no: u32,
    pub raw_line: String,
    pub reason: String,
}

#[derive(Debug)]
pub struct Parsed<T> {
    pub rows: Vec<T>,
    pub errors: Vec<RowError>,
}

impl<T> Parsed<T> {
    /// Data rows seen in the file (valid + rejected).
    pub fn total(&self) -> usize {
        self.rows.len() + self.errors.len()
    }
}

/// Problems that reject the whole file.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FileError {
    #[error("file is empty")]
    Empty,
    #[error("unexpected header for a {kind} file: expected {expected:?}, found {found:?}")]
    BadHeader {
        kind: ImportKind,
        expected: Vec<String>,
        found: Vec<String>,
    },
    #[error("could not read the header line: {0}")]
    Unreadable(String),
}

/// Shared driver: check the header, then hand each data row to `parse_row`.
pub(crate) fn parse_csv<T>(
    bytes: &[u8],
    kind: ImportKind,
    header: &[&str],
    mut parse_row: impl FnMut(&Fields<'_>) -> Result<T, String>,
) -> Result<Parsed<T>, FileError> {
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Err(FileError::Empty);
    }
    // flexible(true): a row with the wrong number of columns comes back as a record we
    // can report clearly, rather than as a csv error.
    let mut reader = ReaderBuilder::new()
        .has_headers(true)
        .flexible(true)
        .from_reader(bytes);

    let found: Vec<String> = reader
        .headers()
        .map_err(|e| FileError::Unreadable(e.to_string()))?
        .iter()
        // Excel-exported CSVs often start with a UTF-8 byte order mark.
        .map(|h| h.trim().trim_start_matches('\u{feff}').to_ascii_lowercase())
        .collect();
    if found != header {
        return Err(FileError::BadHeader {
            kind,
            expected: header.iter().map(|h| (*h).to_owned()).collect(),
            found,
        });
    }

    let mut parsed = Parsed {
        rows: Vec::new(),
        errors: Vec::new(),
    };
    let mut record = StringRecord::new();
    loop {
        let position = reader.position().clone();
        match reader.read_record(&mut record) {
            Ok(false) => break,
            Ok(true) => {
                let pos = record.position().unwrap_or(&position);
                let line_no = u32::try_from(pos.line()).unwrap_or(u32::MAX);
                let result = if record.len() != header.len() {
                    Err(format!(
                        "expected {} columns, found {}",
                        header.len(),
                        record.len()
                    ))
                } else if record.iter().any(|field| field.contains('\0')) {
                    // Postgres text cannot store NUL; without this check one such row
                    // would fail the whole import at insert time.
                    Err("row contains a NUL byte".to_owned())
                } else {
                    parse_row(&Fields::new(&record, header))
                };
                match result {
                    Ok(row) => parsed.rows.push(row),
                    Err(reason) => parsed.errors.push(RowError {
                        line_no,
                        raw_line: raw_line(bytes, pos.byte()),
                        reason,
                    }),
                }
            }
            // E.g. invalid UTF-8 in a field: report the row and keep going.
            Err(e) => {
                let pos = e.position().unwrap_or(&position);
                parsed.errors.push(RowError {
                    line_no: u32::try_from(pos.line()).unwrap_or(u32::MAX),
                    raw_line: raw_line(bytes, pos.byte()),
                    reason: e.to_string(),
                });
            }
        }
    }
    Ok(parsed)
}

/// The text of the line starting at `byte` (lossy for invalid UTF-8, NUL bytes replaced so
/// it can be stored). Our formats have no quoted multi-line fields, so a record is exactly
/// one line.
fn raw_line(bytes: &[u8], byte: u64) -> String {
    let start = usize::try_from(byte)
        .unwrap_or(bytes.len())
        .min(bytes.len());
    let rest = &bytes[start..];
    let end = rest.iter().position(|&b| b == b'\n').unwrap_or(rest.len());
    String::from_utf8_lossy(&rest[..end])
        .trim_end_matches('\r')
        .replace('\0', "\u{fffd}")
}
