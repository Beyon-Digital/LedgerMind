//! Bank payment files (spec `.kiro/specs/payment-runs/`, File formats).
//!
//! Pure: a file is a function of [`PayFile`] alone. No database, no clock and
//! no network, so a download can rebuild the exact bytes an export recorded.

use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use uuid::Uuid;

pub mod neft_csv;
pub mod pain001;
pub mod payee;
pub mod text;

#[cfg(test)]
mod props;
#[cfg(test)]
mod schema;

/// Bumped when the bytes for the same input change. An exported run pins it, so
/// an older version's writer has to stay for as long as its files are fetched.
pub const WRITER_VERSION: i32 = 1;

/// The layouts a run can be exported in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// ISO 20022 `pain.001.001.03`.
    Pain001,
    /// Bulk upload for Indian NEFT and RTGS.
    NeftRtgsCsv,
}

impl Format {
    pub const ALL: [Format; 2] = [Format::Pain001, Format::NeftRtgsCsv];

    pub fn as_str(self) -> &'static str {
        match self {
            Format::Pain001 => "PAIN_001_001_03",
            Format::NeftRtgsCsv => "IN_NEFT_RTGS_CSV",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|f| f.as_str() == s)
    }

    pub fn extension(self) -> &'static str {
        match self {
            Format::Pain001 => "xml",
            Format::NeftRtgsCsv => "csv",
        }
    }

    pub fn content_type(self) -> &'static str {
        match self {
            Format::Pain001 => "application/xml; charset=utf-8",
            Format::NeftRtgsCsv => "text/csv; charset=utf-8",
        }
    }
}

/// How the bank moves one payment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Method {
    Neft,
    Rtgs,
    /// Outside India: the file does not choose the rail.
    Transfer,
}

impl Method {
    pub fn as_str(self) -> &'static str {
        match self {
            Method::Neft => "NEFT",
            Method::Rtgs => "RTGS",
            Method::Transfer => "TRANSFER",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        [Method::Neft, Method::Rtgs, Method::Transfer]
            .into_iter()
            .find(|m| m.as_str() == s)
    }

    /// RTGS takes rupee payments from 2,00,000.00; NEFT takes the rest.
    pub fn for_amount(currency: &str, amount: Decimal) -> Self {
        if currency != "INR" {
            Method::Transfer
        } else if amount >= Decimal::from(200_000) {
            Method::Rtgs
        } else {
            Method::Neft
        }
    }
}

/// An account as the vault holds it. Never printed.
#[derive(Clone, PartialEq, Eq)]
pub struct Account {
    pub number: String,
    pub routing: Option<String>,
}

impl std::fmt::Debug for Account {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Account([redacted])")
    }
}

/// One payment.
#[derive(Debug, Clone)]
pub struct PayLine {
    pub line_id: Uuid,
    /// Sent to the bank as the end-to-end reference.
    pub reference: String,
    pub method: Method,
    pub payee_name: String,
    pub payee: Account,
    pub amount: Decimal,
    /// The bills it pays.
    pub remittance: String,
}

/// Everything a file is made of.
#[derive(Debug, Clone)]
pub struct PayFile {
    pub message_id: String,
    pub created_at: DateTime<Utc>,
    pub payer_name: String,
    pub payer: Account,
    pub currency: String,
    pub pay_date: NaiveDate,
    pub lines: Vec<PayLine>,
}

impl PayFile {
    /// Lines in the order every writer uses, whatever order they arrive in.
    fn sorted(&self) -> Vec<&PayLine> {
        let mut lines: Vec<&PayLine> = self.lines.iter().collect();
        lines.sort_by_key(|l| l.line_id);
        lines
    }
}

/// The end-to-end reference of a run line: short enough for every rail, and
/// found again in the statement line the bank books for it.
pub fn reference(line_id: Uuid) -> String {
    let hex = line_id.simple().to_string().to_uppercase();
    format!("LM{}", &hex[..16])
}

/// The message id of a run's file.
pub fn message_id(run_id: Uuid) -> String {
    let hex = run_id.simple().to_string().to_uppercase();
    format!("LM{}", &hex[..30])
}

/// Build the file, or say why it cannot be built.
pub fn build(format: Format, file: &PayFile) -> Result<Vec<u8>, String> {
    if file.lines.is_empty() {
        return Err("no_payments".into());
    }
    match format {
        Format::Pain001 => pain001::write(file),
        Format::NeftRtgsCsv => neft_csv::write(file),
    }
}

#[cfg(test)]
pub(super) fn sample() -> PayFile {
    let line = |n: u128, cents: i64, name: &str| {
        let line_id = Uuid::from_u128(n << 64);
        let amount = Decimal::new(cents, 2);
        PayLine {
            line_id,
            reference: reference(line_id),
            method: Method::for_amount("INR", amount),
            payee_name: name.into(),
            payee: Account {
                number: format!("5010000{n:06}"),
                routing: Some("HDFC0001234".into()),
            },
            amount,
            remittance: format!("BIL-{n}"),
        }
    };
    PayFile {
        message_id: message_id(Uuid::from_u128(0xabc << 100)),
        created_at: DateTime::from_timestamp(1_766_650_000, 0).unwrap(),
        payer_name: "Aster Studio Pvt Ltd".into(),
        payer: Account {
            number: "00112233445566".into(),
            routing: Some("ICIC0000001".into()),
        },
        currency: "INR".into(),
        pay_date: NaiveDate::from_ymd_opt(2026, 1, 5).unwrap(),
        lines: vec![
            line(2, 25_000_000, "Harbour Properties"),
            line(1, 1_250_050, "Supply Co"),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rtgs_starts_at_two_lakh_rupees() {
        let at = |s: &str| Method::for_amount("INR", s.parse().unwrap());
        assert_eq!(at("199999.99"), Method::Neft);
        assert_eq!(at("200000"), Method::Rtgs);
        assert_eq!(
            Method::for_amount("EUR", Decimal::from(900_000)),
            Method::Transfer
        );
    }

    #[test]
    fn identifiers_fit_and_account_numbers_never_print() {
        assert_eq!(reference(Uuid::from_u128(1 << 64)).len(), 18);
        assert_eq!(message_id(Uuid::nil()).len(), 32);
        let printed = format!("{:?}", sample());
        assert!(!printed.contains("00112233445566") && !printed.contains("5010000"));
        assert_eq!(Format::parse("PAIN_001_001_03"), Some(Format::Pain001));
        assert_eq!(Format::parse("MT103"), None);
        let mut empty = sample();
        empty.lines.clear();
        assert!(Format::ALL.iter().all(|f| build(*f, &empty).is_err()));
    }
}
