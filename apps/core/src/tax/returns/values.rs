//! The values a return is made of. Every amount is an exact decimal that
//! travels as text: in a stored payload money has four places and a rate or a
//! quantity has as many as it needs.

use std::ops::{Add, AddAssign, Neg, Sub};

use rust_decimal::{Decimal, RoundingStrategy};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Money as `render::format_money` writes it.
pub mod money_text {
    use rust_decimal::Decimal;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &Decimal, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&crate::render::format_money(v))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Decimal, D::Error> {
        let text = String::deserialize(d)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

/// A rate or a quantity: the shortest text of its exact value.
pub mod plain_text {
    use rust_decimal::Decimal;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &Decimal, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&v.normalize().to_string())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Decimal, D::Error> {
        let text = String::deserialize(d)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

/// Two places, half away from zero: how a return states money.
pub fn paise(v: Decimal) -> Decimal {
    let rounded = v.round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero);
    // A zero keeps no sign.
    if rounded.is_zero() {
        Decimal::ZERO
    } else {
        rounded
    }
}

/// A head of tax. Cess is not one: the pack has no cess component.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Head {
    Igst,
    Cgst,
    Sgst,
}

impl Head {
    pub const ALL: [Head; 3] = [Head::Igst, Head::Cgst, Head::Sgst];

    pub fn as_str(&self) -> &'static str {
        match self {
            Head::Igst => "igst",
            Head::Cgst => "cgst",
            Head::Sgst => "sgst",
        }
    }

    /// The head a tax component is, by the name its line-tax row carries.
    pub fn of_component(name: &str) -> Option<Head> {
        match name {
            "IGST" => Some(Head::Igst),
            "CGST" => Some(Head::Cgst),
            "SGST" | "UTGST" => Some(Head::Sgst),
            _ => None,
        }
    }
}

/// An amount per head.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Heads {
    #[serde(with = "money_text")]
    pub igst: Decimal,
    #[serde(with = "money_text")]
    pub cgst: Decimal,
    #[serde(with = "money_text")]
    pub sgst: Decimal,
}

impl Heads {
    pub fn get(&self, head: Head) -> Decimal {
        match head {
            Head::Igst => self.igst,
            Head::Cgst => self.cgst,
            Head::Sgst => self.sgst,
        }
    }

    pub fn set(&mut self, head: Head, v: Decimal) {
        match head {
            Head::Igst => self.igst = v,
            Head::Cgst => self.cgst = v,
            Head::Sgst => self.sgst = v,
        }
    }

    pub fn total(&self) -> Decimal {
        self.igst + self.cgst + self.sgst
    }

    pub fn is_zero(&self) -> bool {
        self.igst.is_zero() && self.cgst.is_zero() && self.sgst.is_zero()
    }

    /// `f` applied to each head.
    pub fn map(&self, f: impl Fn(Decimal) -> Decimal) -> Heads {
        Heads {
            igst: f(self.igst),
            cgst: f(self.cgst),
            sgst: f(self.sgst),
        }
    }

    /// `f` applied to each head of two amounts.
    pub fn zip(&self, other: &Heads, f: impl Fn(Decimal, Decimal) -> Decimal) -> Heads {
        Heads {
            igst: f(self.igst, other.igst),
            cgst: f(self.cgst, other.cgst),
            sgst: f(self.sgst, other.sgst),
        }
    }

    pub fn smaller(&self, other: &Heads) -> Heads {
        self.zip(other, Decimal::min)
    }

    pub fn larger(&self, other: &Heads) -> Heads {
        self.zip(other, Decimal::max)
    }

    /// Negative heads become zero.
    pub fn floored(&self) -> Heads {
        self.map(|v| v.max(Decimal::ZERO))
    }

    pub fn has_negative(&self) -> bool {
        Head::ALL.iter().any(|h| self.get(*h) < Decimal::ZERO)
    }
}

impl Add for Heads {
    type Output = Heads;
    fn add(self, o: Heads) -> Heads {
        self.zip(&o, |a, b| a + b)
    }
}

impl AddAssign for Heads {
    fn add_assign(&mut self, o: Heads) {
        *self = *self + o;
    }
}

impl Sub for Heads {
    type Output = Heads;
    fn sub(self, o: Heads) -> Heads {
        self.zip(&o, |a, b| a - b)
    }
}

impl Neg for Heads {
    type Output = Heads;
    fn neg(self) -> Heads {
        self.map(|v| -v)
    }
}

impl std::iter::Sum for Heads {
    fn sum<I: Iterator<Item = Heads>>(iter: I) -> Heads {
        iter.fold(Heads::default(), Add::add)
    }
}

/// The document kinds a return is built from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DocKind {
    Invoice,
    CreditNote,
    Bill,
    DebitNote,
}

impl DocKind {
    pub const OUTWARD: [DocKind; 2] = [DocKind::Invoice, DocKind::CreditNote];
    pub const INWARD: [DocKind; 2] = [DocKind::Bill, DocKind::DebitNote];

    pub fn as_str(&self) -> &'static str {
        match self {
            DocKind::Invoice => "INVOICE",
            DocKind::CreditNote => "CREDIT_NOTE",
            DocKind::Bill => "BILL",
            DocKind::DebitNote => "DEBIT_NOTE",
        }
    }

    pub fn parse(s: &str) -> Option<DocKind> {
        [
            DocKind::Invoice,
            DocKind::CreditNote,
            DocKind::Bill,
            DocKind::DebitNote,
        ]
        .into_iter()
        .find(|k| k.as_str() == s)
    }

    pub fn is_outward(&self) -> bool {
        Self::OUTWARD.contains(self)
    }

    /// A note takes back part of an earlier document.
    pub fn is_note(&self) -> bool {
        matches!(self, DocKind::CreditNote | DocKind::DebitNote)
    }

    pub fn sign(&self) -> Decimal {
        if self.is_note() {
            -Decimal::ONE
        } else {
            Decimal::ONE
        }
    }
}

/// Why a supply carries no tax, or that it does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Nature {
    Taxable,
    NilRated,
    Exempt,
    NonGst,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize, Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Severity {
    /// The return cannot be exported until it is dealt with.
    Blocking,
    Warning,
}

/// Something a person should know about a return, found by rule.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Exception {
    pub severity: Severity,
    pub code: String,
    /// The document it is about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header_id: Option<Uuid>,
    /// The document number, or the statement row, in words a person knows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    pub message: String,
}

impl Exception {
    pub fn new(severity: Severity, code: &str, message: impl Into<String>) -> Self {
        Exception {
            severity,
            code: code.into(),
            header_id: None,
            reference: None,
            message: message.into(),
        }
    }

    pub fn blocking(code: &str, message: impl Into<String>) -> Self {
        Self::new(Severity::Blocking, code, message)
    }

    pub fn warning(code: &str, message: impl Into<String>) -> Self {
        Self::new(Severity::Warning, code, message)
    }

    pub fn about(mut self, header_id: Uuid, reference: &str) -> Self {
        self.header_id = Some(header_id);
        self.reference = Some(reference.to_string());
        self
    }

    pub fn at(mut self, reference: impl Into<String>) -> Self {
        self.reference = Some(reference.into());
        self
    }

    pub fn is_blocking(&self) -> bool {
        self.severity == Severity::Blocking
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heads_travel_as_exact_text() {
        let heads = Heads {
            igst: Decimal::new(180_001, 4),
            cgst: Decimal::ZERO,
            sgst: Decimal::new(-5, 1),
        };
        let json = serde_json::to_value(heads).unwrap();
        assert_eq!(json["igst"], "18.0001");
        assert_eq!(json["sgst"], "-0.5000");
        assert_eq!(serde_json::from_value::<Heads>(json).unwrap(), heads);
        assert!(heads.has_negative() && !heads.floored().has_negative());
        assert_eq!(heads - heads, Heads::default());
        assert_eq!([heads, -heads].into_iter().sum::<Heads>(), Heads::default());
    }

    #[test]
    fn a_half_paisa_rounds_away_from_zero() {
        assert_eq!(paise(Decimal::new(10_050, 4)), Decimal::new(101, 2));
        assert_eq!(paise(Decimal::new(-10_050, 4)), Decimal::new(-101, 2));
        assert_eq!(paise(Decimal::new(10_049, 4)), Decimal::new(100, 2));
    }
}
