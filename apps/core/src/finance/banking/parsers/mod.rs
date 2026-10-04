//! Staged statement parsers (handoff §12.1) — the parse stage that turns
//! a raw source file into normalized staged rows. Three pinned adapters:
//! `csv` v1 (explicit `CsvMapping` — delimiter, formats, columns, sign
//! convention all caller-declared, never guessed), `ofx` v1 (OFX 1.x
//! SGML — covers QFX), `ofx` v2 (OFX 2.x XML).
//!
//! Every adapter returns a `ParseReport` of the same normalized row
//! shape plus its `assumptions` (declared interpretation choices made
//! visible — e.g. timezone, sign-conflict resolutions, unmapped source
//! columns) and `unmapped_fields` (columns/fields the mapping left
//! unbound). Rows the adapter cannot normalize come back as
//! `parse_error`-carrying malformed entries — never skipped, never
//! dropped: the malformed data stays visible on the import record.

use serde_json::json;

use super::error::BankingError;

pub mod csv;
pub mod ofx;

/// One normalized staged row — `amount` is the absolute decimal text
/// (direction carries the sign); `booking_date`/`value_date` are ISO
/// `YYYY-MM-DD`. Fields the adapter could not normalize are `None` and
/// `parse_error` carries the reason — the row is still staged.
#[derive(Debug, Clone)]
pub struct ParsedRow {
    /// 1-based position inside the source (after any header row) — the
    /// row's stable identity inside this import.
    pub row_index: i64,
    /// Provider transaction id when the source carries one (CSV mapped
    /// column / OFX `FITID`) — provider-ref rows dedupe ACROSS files.
    pub provider_ref: Option<String>,
    pub booking_date: Option<String>,
    pub value_date: Option<String>,
    /// Absolute decimal text (no sign), e.g. "125.50".
    pub amount: Option<String>,
    pub currency: Option<String>,
    /// `"DEBIT"` | `"CREDIT"`.
    pub direction: Option<String>,
    pub description: Option<String>,
    pub reference: Option<String>,
    pub payee: Option<String>,
    /// Parser-kept source detail (line text / field dump) — bounded.
    pub raw: serde_json::Value,
    /// Present iff this row is malformed — the visible reason.
    pub parse_error: Option<String>,
}

impl ParsedRow {
    /// A completely blank starting point for row `row_index`.
    pub fn empty(row_index: i64) -> ParsedRow {
        ParsedRow {
            row_index,
            provider_ref: None,
            booking_date: None,
            value_date: None,
            amount: None,
            currency: None,
            direction: None,
            description: None,
            reference: None,
            payee: None,
            raw: json!({}),
            parse_error: None,
        }
    }
}

/// What an adapter hands the import: normalized rows + every assumption
/// the parse made + every source column/field left unmapped.
#[derive(Debug, Clone)]
pub struct ParseReport {
    pub rows: Vec<ParsedRow>,
    pub assumptions: Vec<String>,
    pub unmapped_fields: Vec<String>,
}

/// The registered adapter table — the ONLY parsers an import may pin.
/// Adding an adapter is a code change + a contract note, never runtime
/// discovery.
pub fn is_registered(name: &str, version: i32) -> bool {
    matches!((name, version), ("csv", 1) | ("ofx", 1) | ("ofx", 2))
}

/// Dispatch to a pinned adapter. `mapping` is the caller-declared
/// template (CSV requires it; OFX ignores it).
pub fn parse(
    name: &str,
    version: i32,
    content: &[u8],
    mapping: &serde_json::Value,
) -> Result<ParseReport, BankingError> {
    match (name, version) {
        ("csv", 1) => csv::parse(content, mapping),
        ("ofx", 1) => ofx::parse_sgml(content),
        ("ofx", 2) => ofx::parse_xml(content),
        _ => Err(BankingError::forbidden(format!(
            "unknown_parser:{name}:{version}"
        ))),
    }
}
