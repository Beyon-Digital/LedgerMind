//! A prepared return as the files a person uploads or copies
//! (`india-gst-returns` requirement 5).
//!
//! A file is a pure function of the stored version: the same version always
//! gives the same bytes. Amounts are rounded to the two places the portal
//! takes, every change is listed, and money is decimal text from the ledger to
//! the file. A file is whole or it is not given at all. Nothing here sends
//! anything anywhere.

pub mod gstr1;
pub mod gstr3b;
pub mod offline;

use rust_decimal::Decimal;
use serde::Serialize;
use serde_json::json;

use super::prepare::Payload;
use super::review::{digest_of, Decisions};
use super::values::{paise, plain_text};
use super::{ReturnForm, TaxPeriod};
use crate::finance::commands::CommandError;
use crate::tax::export::json_writer::J;

/// The published format each form is written in, by pack key and version.
pub fn format_of(form: ReturnForm) -> (&'static str, &'static str) {
    match form {
        ReturnForm::Gstr1 => ("gstr1-portal-json", "v4.1"),
        ReturnForm::Gstr3b => ("gstr3b-portal-json", "v7.0"),
    }
}

/// The largest value of an amount in both formats.
const LARGEST: Decimal = Decimal::from_parts(1_316_134_911, 2_328, 0, false, 2);

/// A value the file states with fewer places than the books have.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Rounded {
    pub table: &'static str,
    /// The document number or the row's own key.
    pub row: String,
    pub field: &'static str,
    #[serde(with = "plain_text")]
    pub exact: Decimal,
    #[serde(with = "plain_text")]
    pub rounded: Decimal,
}

/// Why no file can be made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Refusal {
    pub reference: String,
    pub reason: String,
}

/// A file while it is written: what was rounded, and what stops it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Sheet {
    pub rounding: Vec<Rounded>,
    /// What rounding adds to the money the file states; quantities apart.
    pub difference: Decimal,
    pub refused: Vec<Refusal>,
}

impl Sheet {
    fn refuse(&mut self, reference: &str, reason: &str) {
        let refusal = Refusal {
            reference: reference.to_string(),
            reason: reason.to_string(),
        };
        if !self.refused.contains(&refusal) {
            self.refused.push(refusal);
        }
    }

    fn note(
        &mut self,
        table: &'static str,
        row: &str,
        field: &'static str,
        exact: Decimal,
        rounded: Decimal,
    ) {
        if rounded != exact {
            self.rounding.push(Rounded {
                table,
                row: row.to_string(),
                field,
                exact,
                rounded,
            });
        }
        if rounded.abs() > LARGEST {
            self.refuse(row, "An amount is larger than the portal accepts.");
        }
    }

    /// Money, half up to two places.
    fn money(
        &mut self,
        table: &'static str,
        row: &str,
        field: &'static str,
        exact: Decimal,
    ) -> Decimal {
        self.stated(table, row, field, exact, paise(exact))
    }

    /// Money the file states as `value`, such as a total of rounded rows.
    fn stated(
        &mut self,
        table: &'static str,
        row: &str,
        field: &'static str,
        exact: Decimal,
        value: Decimal,
    ) -> Decimal {
        self.note(table, row, field, exact, value);
        self.difference += value - exact;
        value
    }

    fn quantity(&mut self, table: &'static str, row: &str, exact: Decimal) -> Decimal {
        let rounded = paise(exact);
        self.note(table, row, "qty", exact, rounded);
        rounded
    }

    /// Money where the format takes no negative amount.
    fn unsigned(
        &mut self,
        table: &'static str,
        row: &str,
        field: &'static str,
        exact: Decimal,
    ) -> Decimal {
        if exact < Decimal::ZERO {
            self.refuse(
                row,
                "The file cannot hold a negative amount here. Enter it on the portal.",
            );
        }
        self.money(table, row, field, exact)
    }

    /// Text a spreadsheet would not run as a formula (requirement 5.6).
    fn text<'t>(&mut self, reference: &str, value: &'t str) -> &'t str {
        if value.is_empty() {
            self.refuse(reference, "A value the file needs is missing.");
        }
        if value.starts_with(['=', '+', '-', '@', '\t', '\r']) {
            self.refuse(
                reference,
                "This begins with a character a spreadsheet reads as a formula.",
            );
        }
        value
    }

    /// The digest a person accepts the rounding by.
    pub fn rounding_digest(&self) -> String {
        digest_of(&json!(self.rounding))
    }

    /// Whether a person accepted exactly this rounding, or there is none.
    pub fn is_accepted(&self, form: ReturnForm, decisions: &Decisions) -> bool {
        self.rounding.is_empty()
            || decisions.rounding_accepted.get(&form) == Some(&self.rounding_digest())
    }
}

/// Two places, as the file writes money.
fn two(v: Decimal) -> J {
    J::dec(v, 2)
}

/// A rate, with the digits it needs.
fn rate(v: Decimal) -> J {
    J::Num(v.normalize().to_string())
}

fn period_of(p: &Payload) -> Result<TaxPeriod, CommandError> {
    TaxPeriod::parse(&p.period_start, i64::from(p.period_months))
}

/// The portal file of a version, and its rounding. The text is there only when
/// nothing refuses it.
pub fn portal_json(p: &Payload) -> Result<(Sheet, Option<String>), CommandError> {
    let (sheet, file) = match p.form {
        ReturnForm::Gstr1 => gstr1::write(p)?,
        ReturnForm::Gstr3b => gstr3b::write(p)?,
    };
    let text = sheet.refused.is_empty().then(|| file.write());
    Ok((sheet, text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tax::returns::gstr2b::quote_numbers;
    use crate::tax::returns::prepare::build;
    use crate::tax::returns::testkit::{doc, doc_gen, docs, inputs, DocGen, LineGen};
    use proptest::prelude::*;
    use serde_json::Value;

    /// Every number of a file with the key it stands under, as its text.
    fn numbers(text: &str) -> Vec<(String, String)> {
        fn walk(key: &str, v: &Value, out: &mut Vec<(String, String)>) {
            match v {
                Value::Array(a) => a.iter().for_each(|v| walk(key, v, out)),
                Value::Object(o) => o.iter().for_each(|(k, v)| walk(k, v, out)),
                Value::String(s) => out.push((key.to_string(), s.clone())),
                _ => {}
            }
        }
        let read: Value = serde_json::from_str(&quote_numbers(text).unwrap()).unwrap();
        let mut out = Vec::new();
        walk("", &read, &mut out);
        out
    }

    fn payload(form: ReturnForm, list: &[DocGen]) -> Payload {
        let october = TaxPeriod::parse("2026-10", 1).unwrap();
        build(&inputs(form, october, &docs(list))).unwrap()
    }

    #[test]
    fn the_largest_amount_is_the_schemas() {
        assert_eq!(LARGEST.to_string(), "99999999999.99");
    }

    #[test]
    fn a_formula_is_refused_and_never_rewritten() {
        let mut sheet = Sheet::default();
        assert_eq!(sheet.text("A", "INV-1"), "INV-1");
        assert!(sheet.refused.is_empty());
        for bad in ["=1", "+1", "-1", "@a", "\ta", "\ra", ""] {
            let mut sheet = Sheet::default();
            assert_eq!(sheet.text("A", bad), bad);
            assert_eq!(sheet.refused.len(), 1, "{bad:?}");
        }
        let mut d = doc(1, &sample());
        d.number = "-7".into();
        let october = TaxPeriod::parse("2026-10", 1).unwrap();
        let p = build(&inputs(ReturnForm::Gstr1, october, &[d])).unwrap();
        let (sheet, text) = portal_json(&p).unwrap();
        assert!(text.is_none() && !sheet.refused.is_empty());
    }

    /// A sale of 100.00 at 18% to a customer in the same state.
    fn sample() -> DocGen {
        DocGen {
            kind: 0,
            void: false,
            issued: 40,
            booked: 40,
            registered: true,
            interstate: false,
            reverse_charge: false,
            foreign: false,
            linked: true,
            lines: vec![LineGen {
                net: 1_000_000,
                slab: 2,
                category: None,
                credit: None,
                coded: true,
            }],
        }
    }

    #[test]
    fn these_modules_never_name_a_binary_float() {
        let banned = [["f", "64"].concat(), ["f", "32"].concat()];
        for source in [
            include_str!("mod.rs"),
            include_str!("gstr1.rs"),
            include_str!("gstr3b.rs"),
            include_str!("offline.rs"),
        ] {
            assert!(banned.iter().all(|b| !source.contains(b.as_str())));
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        /// Property 11: Export is pure, float-free and rounding is accounted
        /// for. A version gives the same bytes every time; every amount in the
        /// file is text with two places; the schedule holds every value that
        /// changed, rounded half up; and the file's taxable value is the
        /// return's own plus exactly what the schedule says rounding added.
        /// Validates: Requirements 5.3, 5.4, 5.5, 5.6, 5.7.
        #[test]
        fn p11_export_is_pure_and_rounding_is_accounted_for(
            list in prop::collection::vec(doc_gen(), 0..10),
        ) {
            for form in ReturnForm::ALL {
                let p = payload(form, &list);
                let (sheet, text) = portal_json(&p).unwrap();
                prop_assert_eq!(&(sheet.clone(), text.clone()), &portal_json(&p).unwrap());
                prop_assert_eq!(text.is_some(), sheet.refused.is_empty());
                let mut added = Decimal::ZERO;
                for r in &sheet.rounding {
                    prop_assert_ne!(r.exact, r.rounded);
                    if r.table != "4(C)" {
                        prop_assert_eq!(r.rounded, paise(r.exact));
                    }
                    if r.field != "qty" {
                        added += r.rounded - r.exact;
                    }
                }
                prop_assert_eq!(added, sheet.difference);
                let Some(text) = text else { continue };
                let read = numbers(&text);
                const MONEY: [&str; 11] = [
                    "val", "txval", "iamt", "camt", "samt", "csamt", "nil_amt", "expt_amt",
                    "ngsup_amt", "inter", "intra",
                ];
                for (key, lexeme) in &read {
                    if MONEY.contains(&key.as_str()) {
                        let places = lexeme.split_once('.').map(|(_, f)| f.len());
                        prop_assert_eq!(places, Some(2), "{}: {}", key, lexeme);
                    }
                }
                if form == ReturnForm::Gstr3b {
                    continue;
                }
                // The tables apart from the HSN summary state every supply once.
                let tree: Value = serde_json::from_str(&quote_numbers(&text).unwrap()).unwrap();
                let mut stated = Decimal::ZERO;
                for (table, sign) in [
                    ("b2b", 1), ("b2cl", 1), ("b2cs", 1), ("exp", 1), ("nil", 1),
                    ("cdnr", -1), ("cdnur", -1),
                ] {
                    for (key, lexeme) in numbers(&tree[table].to_string()) {
                        let value = ["txval", "nil_amt", "expt_amt", "ngsup_amt"];
                        if value.contains(&key.as_str()) {
                            stated += lexeme.parse::<Decimal>().unwrap() * Decimal::from(sign);
                        }
                    }
                }
                let exact: Decimal = p.sections.iter().map(|s| s.taxable).sum();
                let by_rounding: Decimal = sheet
                    .rounding
                    .iter()
                    .filter(|r| r.table != "hsn")
                    .filter(|r| !matches!(r.field, "val" | "iamt" | "camt" | "samt"))
                    .map(|r| {
                        let added = r.rounded - r.exact;
                        if r.table.starts_with("cdn") { -added } else { added }
                    })
                    .sum();
                prop_assert_eq!(stated, exact + by_rounding);
                let hsn: Decimal = numbers(&tree["hsn"].to_string())
                    .iter()
                    .filter(|(key, _)| key == "txval")
                    .map(|(_, lexeme)| lexeme.parse::<Decimal>().unwrap())
                    .sum();
                let in_hsn: Decimal = sheet
                    .rounding
                    .iter()
                    .filter(|r| r.table == "hsn" && r.field == "txval")
                    .map(|r| r.rounded - r.exact)
                    .sum();
                prop_assert_eq!(hsn, exact + in_hsn);
            }
        }
    }
}
