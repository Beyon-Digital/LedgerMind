//! Reading the GSTR-2B file a person downloads from the portal
//! (`india-gst-returns` requirements 3.1 to 3.3).
//!
//! `serde_json` reads a fractional number as a binary float, so every number is
//! put in quotes first and stays the text the file has. Only the field names of
//! the published format are read; a row without one of its amounts refuses the
//! whole file, because a missing amount is not zero.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::values::{money_text, Head, Heads};

/// The pack key of the format this reads.
pub const FILE_KEY: &str = "gstr2b-json";
/// The version of the published format this reads.
pub const SCHEMA_VERSION: &str = "v4.3";
/// The largest file, in bytes.
pub const MAX_BYTES: usize = 10 * 1024 * 1024;
pub const MAX_ROWS: usize = 20_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RowKind {
    Invoice,
    /// A supplier's debit note: more to pay, like an invoice.
    DebitNote,
    /// A supplier's credit note: takes credit back.
    CreditNote,
}

/// One document a supplier reported.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Row {
    pub ctin: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supplier: Option<String>,
    pub number: String,
    pub date: NaiveDate,
    pub kind: RowKind,
    #[serde(with = "money_text")]
    pub taxable: Decimal,
    pub tax: Heads,
    #[serde(with = "money_text")]
    pub cess: Decimal,
    /// The portal says the credit can be taken.
    pub available: bool,
    pub reverse_charge: bool,
    /// The portal's reason when it cannot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Statement {
    pub gstin: String,
    /// `YYYY-MM`.
    pub period: String,
    pub rows: Vec<Row>,
    /// Tables with rows that are not read here.
    pub unsupported_tables: Vec<String>,
}

impl Statement {
    pub fn complete(&self) -> bool {
        self.unsupported_tables.is_empty()
    }
}

/// Why a file was refused, as a reason code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused(pub String);

fn refused<T>(reason: impl Into<String>) -> Result<T, Refused> {
    Err(Refused(reason.into()))
}

/// Put every number of a JSON text in quotes, digit for digit.
pub fn quote_numbers(text: &str) -> Result<String, Refused> {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len() + text.len() / 4);
    let (mut i, mut from) = (0, 0);
    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                i += 1;
                while i < bytes.len() && bytes[i] != b'"' {
                    i += if bytes[i] == b'\\' { 2 } else { 1 };
                }
                i += 1;
            }
            b'-' | b'0'..=b'9' => {
                let end = i + number_length(&bytes[i..]);
                if end == i {
                    return refused("gstr2b_not_json");
                }
                out.push_str(&text[from..i]);
                out.push('"');
                out.push_str(&text[i..end]);
                out.push('"');
                i = end;
                from = end;
            }
            _ => i += 1,
        }
    }
    out.push_str(text.get(from..).unwrap_or_default());
    Ok(out)
}

/// The length of the JSON number `b` begins with, or 0 when it is malformed.
fn number_length(b: &[u8]) -> usize {
    let digits = |from: usize| {
        b.get(from..)
            .unwrap_or_default()
            .iter()
            .take_while(|c| c.is_ascii_digit())
            .count()
    };
    let mut i = usize::from(b.first() == Some(&b'-'));
    let whole = digits(i);
    if whole == 0 || (whole > 1 && b[i] == b'0') {
        return 0;
    }
    i += whole;
    if b.get(i) == Some(&b'.') {
        let fraction = digits(i + 1);
        if fraction == 0 {
            return 0;
        }
        i += 1 + fraction;
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        let signed = usize::from(matches!(b.get(i + 1), Some(b'+' | b'-')));
        let power = digits(i + 1 + signed);
        if power == 0 {
            return 0;
        }
        i += 1 + signed + power;
    }
    i
}

/// An amount: not negative, at most 24 digits before the point and four after.
fn amount(row: &Value, name: &str) -> Result<Decimal, Refused> {
    let Some(text) = row.get(name).and_then(Value::as_str) else {
        return refused(format!("gstr2b_fields_unknown:{name}"));
    };
    let (whole, fraction) = text.split_once('.').unwrap_or((text, "0"));
    let digits =
        |s: &str, max: usize| (1..=max).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(whole, 24) || !digits(fraction, 4) {
        return refused(format!("gstr2b_amount_invalid:{name}"));
    }
    text.parse()
        .map_err(|_| Refused(format!("gstr2b_amount_invalid:{name}")))
}

fn word<'v>(row: &'v Value, name: &str) -> Result<&'v str, Refused> {
    match row.get(name).and_then(Value::as_str).map(str::trim) {
        Some(s) if !s.is_empty() && s.len() <= 100 => Ok(s),
        _ => refused(format!("gstr2b_fields_unknown:{name}")),
    }
}

fn yes_no(row: &Value, name: &str) -> Result<bool, Refused> {
    match word(row, name)? {
        "Y" => Ok(true),
        "N" => Ok(false),
        _ => refused(format!("gstr2b_fields_unknown:{name}")),
    }
}

/// The names the two tables use for the same things.
struct Table {
    name: &'static str,
    list: &'static str,
    number: &'static str,
}

const TABLES: [Table; 2] = [
    Table {
        name: "b2b",
        list: "inv",
        number: "inum",
    },
    Table {
        name: "cdnr",
        list: "nt",
        number: "ntnum",
    },
];

fn row(table: &Table, supplier: &Value, r: &Value) -> Result<Row, Refused> {
    let kind = if table.name == "b2b" {
        RowKind::Invoice
    } else {
        match word(r, "typ")? {
            "C" => RowKind::CreditNote,
            "D" => RowKind::DebitNote,
            _ => return refused("gstr2b_fields_unknown:typ"),
        }
    };
    let mut tax = Heads::default();
    for head in Head::ALL {
        tax.set(head, amount(r, head.as_str())?);
    }
    let date = NaiveDate::parse_from_str(word(r, "dt")?, "%d-%m-%Y")
        .map_err(|_| Refused("gstr2b_date_invalid".into()))?;
    let text = |v: &Value, name: &str| {
        v.get(name)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.chars().take(200).collect::<String>())
    };
    Ok(Row {
        ctin: word(supplier, "ctin")?.to_string(),
        supplier: text(supplier, "trdnm"),
        number: word(r, table.number)?.to_string(),
        date,
        kind,
        taxable: amount(r, "txval")?,
        tax,
        cess: amount(r, "cess")?,
        // `T` and `N` both mean not now.
        available: word(r, "itcavl")? == "Y",
        // The format lets a note leave this out; an invoice always has it.
        reverse_charge: if kind == RowKind::Invoice || r.get("rev").is_some() {
            yes_no(r, "rev")?
        } else {
            false
        },
        reason: text(r, "rsn"),
    })
}

fn is_empty(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::Array(a) => a.is_empty(),
        Value::Object(o) => o.values().all(is_empty),
        _ => false,
    }
}

/// Read a GSTR-2B file for the registration `gstin` and the month `period`
/// (`YYYY-MM`). Anything that does not fit refuses the whole file.
pub fn parse(bytes: &[u8], gstin: &str, period: &str) -> Result<Statement, Refused> {
    if bytes.len() > MAX_BYTES {
        return refused("gstr2b_file_too_large");
    }
    let text = std::str::from_utf8(bytes).map_err(|_| Refused("gstr2b_not_json".into()))?;
    let quoted = quote_numbers(text.trim_start_matches('\u{feff}'))?;
    let root: Value =
        serde_json::from_str(&quoted).map_err(|_| Refused("gstr2b_not_json".into()))?;
    let data = root.get("data").unwrap_or(&root);
    if word(data, "gstin")? != gstin {
        return refused("gstr2b_other_gstin");
    }
    let month = word(data, "rtnprd")?;
    let (year, number) = period.split_once('-').unwrap_or_default();
    if month != format!("{number}{year}") {
        return refused("gstr2b_other_period");
    }
    let Some(tables) = data.get("docdata").and_then(Value::as_object) else {
        return refused("gstr2b_fields_unknown:docdata");
    };
    let mut rows = Vec::new();
    for table in &TABLES {
        let Some(suppliers) = tables.get(table.name).filter(|v| !v.is_null()) else {
            continue;
        };
        let Some(suppliers) = suppliers.as_array() else {
            return refused(format!("gstr2b_fields_unknown:{}", table.name));
        };
        for supplier in suppliers {
            let Some(list) = supplier.get(table.list).and_then(Value::as_array) else {
                return refused(format!("gstr2b_fields_unknown:{}", table.list));
            };
            for r in list {
                rows.push(row(table, supplier, r)?);
                if rows.len() > MAX_ROWS {
                    return refused("gstr2b_too_many_rows");
                }
            }
        }
    }
    let unsupported: BTreeMap<&String, &Value> = tables
        .iter()
        .filter(|(name, v)| !TABLES.iter().any(|t| t.name == name.as_str()) && !is_empty(v))
        .collect();
    Ok(Statement {
        gstin: gstin.to_string(),
        period: period.to_string(),
        rows,
        unsupported_tables: unsupported.into_keys().cloned().collect(),
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::tax::returns::testkit::{OTHER_GSTIN, OWN_GSTIN};
    use proptest::prelude::*;

    /// A file in the published shape with one row per given amount, written
    /// the way the portal writes numbers.
    pub(crate) fn file(rows: &[(String, [String; 5])]) -> String {
        let list: Vec<String> = rows
            .iter()
            .map(|(number, [txval, igst, cgst, sgst, cess])| {
                format!(
                    "{{\"inum\":\"{number}\",\"typ\":\"R\",\"dt\":\"15-09-2026\",\"val\":1,\
                     \"txval\":{txval},\"igst\":{igst},\"cgst\":{cgst},\"sgst\":{sgst},\
                     \"cess\":{cess},\"pos\":\"27\",\"rev\":\"N\",\"itcavl\":\"Y\"}}"
                )
            })
            .collect();
        format!(
            "{{\"chksum\":\"x\",\"data\":{{\"gstin\":\"{OWN_GSTIN}\",\"rtnprd\":\"092026\",\
             \"docdata\":{{\"b2b\":[{{\"ctin\":\"{OTHER_GSTIN}\",\"trdnm\":\"Asha 7-1\",\
             \"inv\":[{}]}}],\"isd\":[]}}}}}}",
            list.join(",")
        )
    }

    fn read(text: &str) -> Result<Statement, Refused> {
        parse(text.as_bytes(), OWN_GSTIN, "2026-09")
    }

    fn one(amounts: [&str; 5]) -> String {
        file(&[("S/1".into(), amounts.map(str::to_string))])
    }

    #[test]
    fn a_note_and_its_flags_are_read_and_other_tables_are_named() {
        let good = one(["100.05", "18.01", "0", "0", "0"]);
        let statement = read(&good).expect("read");
        assert!(statement.complete());
        assert_eq!(statement.rows[0].number, "S/1");
        assert_eq!(statement.rows[0].supplier.as_deref(), Some("Asha 7-1"));
        assert_eq!(statement.rows[0].date.to_string(), "2026-09-15");
        assert!(statement.rows[0].available && !statement.rows[0].reverse_charge);

        let note = format!(
            "\"cdnr\":[{{\"ctin\":\"{OTHER_GSTIN}\",\"nt\":[{{\"ntnum\":\"C1\",\"typ\":\"C\",\
             \"dt\":\"16-09-2026\",\"val\":11.8,\"txval\":10,\"igst\":1.8,\"cgst\":0,\"sgst\":0,\
             \"cess\":0,\"itcavl\":\"N\",\"rsn\":\"P\"}}]}}],\"impg\":[{{\"txval\":5}}],\"isd\":[]"
        );
        let with_note = good.replace("\"isd\":[]", &note);
        let statement = read(&with_note).expect("read");
        assert_eq!(statement.unsupported_tables, ["impg"]);
        assert!(!statement.complete());
        assert_eq!(statement.rows[1].kind, RowKind::CreditNote);
        assert_eq!(statement.rows[1].reason.as_deref(), Some("P"));
        assert!(!statement.rows[1].available);
    }

    #[test]
    fn a_file_that_does_not_fit_is_refused_with_its_reason() {
        let good = one(["100", "18", "0", "0", "0"]);
        let reason = |text: &str| read(text).expect_err("refused").0;
        for (change, want) in [
            (("\"igst\":18,", ""), "gstr2b_fields_unknown:igst"),
            (("\"cess\":0,", ""), "gstr2b_fields_unknown:cess"),
            (("\"rev\":\"N\",", ""), "gstr2b_fields_unknown:rev"),
            (
                ("\"rev\":\"N\"", "\"rev\":\"?\""),
                "gstr2b_fields_unknown:rev",
            ),
            (
                ("\"igst\":18", "\"igst\":-18"),
                "gstr2b_amount_invalid:igst",
            ),
            (
                ("\"igst\":18", "\"igst\":1.8e1"),
                "gstr2b_amount_invalid:igst",
            ),
            (
                ("\"igst\":18", "\"igst\":18.00001"),
                "gstr2b_amount_invalid:igst",
            ),
            (("\"igst\":18", "\"igst\":018"), "gstr2b_not_json"),
            (("15-09-2026", "2026-09-15"), "gstr2b_date_invalid"),
            (("092026", "102026"), "gstr2b_other_period"),
            (("\"docdata\"", "\"docs\""), "gstr2b_fields_unknown:docdata"),
        ] {
            assert_eq!(reason(&good.replace(change.0, change.1)), want);
        }
        assert_eq!(
            parse(good.as_bytes(), OTHER_GSTIN, "2026-09")
                .expect_err("refused")
                .0,
            "gstr2b_other_gstin"
        );
        assert_eq!(reason("{"), "gstr2b_not_json");
        assert_eq!(
            parse(&vec![b' '; MAX_BYTES + 1], OWN_GSTIN, "2026-09")
                .expect_err("refused")
                .0,
            "gstr2b_file_too_large"
        );
    }

    #[test]
    fn numbers_inside_text_are_left_alone() {
        let text = r#"{"a":"1\"2","b":[-0.50,10],"c":"\\"}"#;
        assert_eq!(
            quote_numbers(text).expect("quoted"),
            r#"{"a":"1\"2","b":["-0.50","10"],"c":"\\"}"#
        );
        for bad in ["01", "1.", "-", "1e", "[.5]"] {
            let read = quote_numbers(bad).map(|q| serde_json::from_str::<Value>(&q).is_ok());
            assert!(matches!(read, Err(_) | Ok(false)), "{bad}");
        }
    }

    /// A number as a file may write it: up to 24 digits, then up to four.
    fn lexeme() -> impl Strategy<Value = String> {
        ("(0|[1-9][0-9]{0,23})", prop::option::of("[0-9]{1,4}")).prop_map(|(whole, fraction)| {
            match fraction {
                Some(f) => format!("{whole}.{f}"),
                None => whole,
            }
        })
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        /// Property 5: GSTR-2B parsing is exact and fails closed. Whatever
        /// decimal text a file holds comes back as the same digits, also where
        /// a binary float would change them; a fifth decimal place, a negative
        /// amount, an exponent and a missing amount each refuse the file.
        /// Validates: Requirements 3.1, 3.2, 3.3.
        #[test]
        fn p5_parsing_is_exact_and_fails_closed(
            rows in prop::collection::vec([lexeme(), lexeme(), lexeme(), lexeme(), lexeme()], 1..5),
            at in 0usize..5,
        ) {
            let named: Vec<(String, [String; 5])> = rows
                .iter()
                .enumerate()
                .map(|(i, r)| (format!("S/{i}"), r.clone()))
                .collect();
            let text = file(&named);
            let quoted = quote_numbers(&text).unwrap();
            for lexemes in &rows {
                for l in lexemes {
                    prop_assert!(quoted.contains(&format!("\"{l}\"")), "{l}");
                }
            }
            let statement = read(&text).unwrap();
            prop_assert_eq!(statement.rows.len(), rows.len());
            for (row, [txval, igst, cgst, sgst, cess]) in statement.rows.iter().zip(&rows) {
                for (value, lexeme) in [
                    (row.taxable, txval),
                    (row.tax.igst, igst),
                    (row.tax.cgst, cgst),
                    (row.tax.sgst, sgst),
                    (row.cess, cess),
                ] {
                    prop_assert_eq!(value.to_string(), lexeme.as_str());
                }
            }
            // It is kept and read back the same way.
            let stored = serde_json::to_value(&statement).unwrap().to_string();
            let back: Statement =
                serde_json::from_value(serde_json::from_str(&stored).unwrap()).unwrap();
            prop_assert_eq!(&back, &statement);

            let spoils: [fn(&str) -> String; 3] = [
                |l| format!("-{l}"),
                |l| format!("{l}e0"),
                |l| match l.split_once('.') {
                    Some((w, f)) => format!("{w}.{f}00001"),
                    None => format!("{l}.00001"),
                },
            ];
            for spoil in spoils {
                let mut bad = named.clone();
                bad[0].1[at] = spoil(&bad[0].1[at]);
                let reason = read(&file(&bad)).unwrap_err().0;
                prop_assert!(reason.starts_with("gstr2b_amount_invalid:"), "{}", reason);
            }
        }
    }
}
