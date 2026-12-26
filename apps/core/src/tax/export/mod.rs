//! Files for the Indian e-invoice and e-way bill portals (`india-tax-depth`
//! requirements 12 and 13), built from what a document froze when it issued.
//!
//! Nothing here calls a portal, records an acknowledgement or changes a
//! document. A person downloads the file and uploads it themselves. The same
//! document always gives the same bytes: every value comes from the issued
//! snapshot, its tax rows and its GST facts, never from today's records.
//!
//! The e-invoice is checked in tests against the rules of the portal's own
//! schema workbook, kept as `tests/fixtures/einvoice-inv01-rules.json` with where
//! and when it was read. The bulk e-way bill schema could not be read, so that
//! file follows this spec only: its names, codes and version
//! ([`ewaybill::SCHEMA_VERSION`]) are to be checked before anybody uploads one.

pub mod einvoice;
pub mod ewaybill;
pub mod json_writer;
pub mod load;

use rust_decimal::{Decimal, RoundingStrategy};
use serde::Serialize;

use crate::finance::commercial::documents::types::DocumentKind;
use crate::finance::commercial::master_data::validate::{gstin_parts, state_name};
use crate::tax::gst_details::is_pincode;

/// Something that stops a document from being exported, in words. `line` is the
/// document line it is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Issue {
    pub code: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<i32>,
    pub message: String,
}

impl Issue {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Issue {
            code,
            line: None,
            message: message.into(),
        }
    }

    fn on_line(code: &'static str, line: i32, message: impl Into<String>) -> Self {
        Issue {
            code,
            line: Some(line),
            message: message.into(),
        }
    }
}

/// One side of the document, as it was when the document issued.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Party {
    pub gstin: Option<String>,
    pub legal_name: String,
    pub trade_name: Option<String>,
    pub address1: Option<String>,
    pub address2: Option<String>,
    pub place: Option<String>,
    pub pincode: Option<String>,
    /// Two-digit state code.
    pub state_code: Option<String>,
    pub phone: Option<String>,
    pub email: Option<String>,
}

/// One line with its frozen amounts, at the ledger's four places.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub ordinal: i32,
    pub description: String,
    pub is_service: Option<bool>,
    pub hsn_sac: Option<String>,
    pub uqc: Option<String>,
    pub quantity: Decimal,
    pub unit_price: Decimal,
    /// Quantity times price, before discounts.
    pub extended: Decimal,
    /// Whether the price included the tax.
    pub inclusive: bool,
    /// The taxable value.
    pub net: Decimal,
    pub cgst: Decimal,
    pub sgst: Decimal,
    pub igst: Decimal,
    pub cgst_rate: Decimal,
    pub sgst_rate: Decimal,
    pub igst_rate: Decimal,
}

/// An issued document with everything an export reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    pub kind: DocumentKind,
    pub number: String,
    /// `YYYY-MM-DD`.
    pub date: String,
    /// `B2B`, `B2C`, `SEZWP`, `SEZWOP`, `EXPWP`, `EXPWOP` or `DEXP`.
    pub supply_type: String,
    pub title: String,
    pub place_of_supply: Option<String>,
    pub reverse_charge: bool,
    /// The workspace, whichever side of the document it is on.
    pub own: Party,
    pub counterparty: Party,
    pub lines: Vec<Line>,
    /// Income tax collected with the invoice.
    pub collected: Decimal,
    /// The ledger's own gross, without the collection.
    pub gross_total: Decimal,
    /// Whether the amounts are in rupees.
    pub in_rupees: bool,
    /// The number and date of the document a note corrects.
    pub original: Option<(String, String)>,
    /// The consignment value the registration's pack says must be exceeded for
    /// an e-way bill to be needed; `None` when it states none.
    pub ewaybill_threshold: Option<Decimal>,
}

/// Two places, half away from zero: how the portals round money.
pub fn round2(v: Decimal) -> Decimal {
    v.round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero)
}

fn round3(v: Decimal) -> Decimal {
    v.round_dp_with_strategy(3, RoundingStrategy::MidpointAwayFromZero)
}

/// `YYYY-MM-DD` as the portals write a date, `DD/MM/YYYY`.
pub fn portal_date(date: &str) -> Option<String> {
    let parsed = chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").ok()?;
    Some(parsed.format("%d/%m/%Y").to_string())
}

/// A document number a portal accepts: 1 to 16 letters, digits, `/` and `-`.
fn is_document_number(s: &str) -> bool {
    (1..=16).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-'))
}

fn valid_gstin(party: &Party) -> Option<&str> {
    party.gstin.as_deref().filter(|g| gstin_parts(g).is_some())
}

/// Check one side's name, address, PIN code and state. `who` begins each
/// message.
fn check_address(who: &str, code: &'static str, party: &Party, issues: &mut Vec<Issue>) {
    let mut missing = |what: &str| {
        issues.push(Issue::new(code, format!("{who} {what}.")));
    };
    let blank = |v: &Option<String>| v.as_deref().is_none_or(|v| v.trim().is_empty());
    if party.legal_name.trim().is_empty() {
        missing("has no legal name");
    }
    if blank(&party.address1) {
        missing("has no address");
    }
    if blank(&party.place) {
        missing("has no city or place");
    }
    if !party.pincode.as_deref().is_some_and(is_pincode) {
        missing("has no valid PIN code");
    }
    if !party
        .state_code
        .as_deref()
        .is_some_and(|c| state_name(c).is_some())
    {
        missing("has no state that GST knows");
    }
}

/// What both exports need of the document itself.
fn check_document(doc: &Document, issues: &mut Vec<Issue>) {
    if !is_document_number(&doc.number) {
        issues.push(Issue::new(
            "document_number",
            format!(
                "The document number {} must be 1 to 16 letters, digits, / or -.",
                doc.number
            ),
        ));
    }
    if portal_date(&doc.date).is_none() {
        issues.push(Issue::new("document_date", "The document has no date."));
    }
    if !doc.in_rupees {
        issues.push(Issue::new(
            "foreign_currency",
            "The document is not in rupees. Exporting a foreign-currency document is not supported.",
        ));
    }
}

/// Text no longer than a field allows, without line breaks.
fn clipped(s: &str, max: usize) -> String {
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(max)
        .collect::<String>()
        .trim()
        .to_string()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A complete intra-state invoice of one good and one service.
    pub(crate) fn invoice() -> Document {
        let line = |ordinal, is_service, hsn: &str, uqc: Option<&str>| Line {
            ordinal,
            description: format!("Line {ordinal}"),
            is_service: Some(is_service),
            hsn_sac: Some(hsn.into()),
            uqc: uqc.map(str::to_string),
            quantity: Decimal::from(2),
            unit_price: Decimal::from(500),
            extended: Decimal::from(1000),
            inclusive: false,
            net: Decimal::from(1000),
            cgst: Decimal::from(90),
            sgst: Decimal::from(90),
            igst: Decimal::ZERO,
            cgst_rate: Decimal::from(9),
            sgst_rate: Decimal::from(9),
            igst_rate: Decimal::ZERO,
        };
        let party = |gstin: &str, name: &str| Party {
            gstin: Some(gstin.into()),
            legal_name: name.into(),
            trade_name: None,
            address1: Some("12 Market Road".into()),
            address2: None,
            place: Some("Mumbai".into()),
            pincode: Some("400001".into()),
            state_code: Some("27".into()),
            phone: None,
            email: None,
        };
        Document {
            kind: DocumentKind::Invoice,
            number: "INV/2026-1".into(),
            date: "2026-06-15".into(),
            supply_type: "B2B".into(),
            title: "TAX_INVOICE".into(),
            place_of_supply: Some("27".into()),
            reverse_charge: false,
            own: party("27AAPFU0939F1ZV", "Asha Traders"),
            counterparty: party("27AAPFU0939F1ZV", "Mumbai Traders"),
            lines: vec![
                line(1, false, "8471", Some("NOS")),
                line(2, true, "998314", None),
            ],
            collected: Decimal::ZERO,
            gross_total: Decimal::from(2360),
            in_rupees: true,
            original: None,
            ewaybill_threshold: None,
        }
    }

    #[test]
    fn a_portal_date_is_day_first() {
        assert_eq!(portal_date("2026-06-05").as_deref(), Some("05/06/2026"));
        assert_eq!(portal_date("2026-13-05"), None);
    }

    #[test]
    fn text_is_clipped_and_kept_on_one_line() {
        assert_eq!(clipped(" two\nlines ", 100), "two lines");
        assert_eq!(clipped("abcdef", 3), "abc");
    }
}
