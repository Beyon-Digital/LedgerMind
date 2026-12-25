//! Properties 3 and 4 of `.kiro/specs/payment-runs/design.md`.

use chrono::{DateTime, NaiveDate};
use proptest::prelude::*;
use rust_decimal::Decimal;
use uuid::Uuid;

use super::schema::Schema;
use super::*;
use crate::finance::banking::xml;

fn config() -> ProptestConfig {
    ProptestConfig {
        cases: 256,
        failure_persistence: None,
        ..ProptestConfig::default()
    }
}

/// An IBAN with the right check number for a German-shaped account.
fn iban(account: u64) -> String {
    let body = format!("{account:018}");
    let rest = format!("{body}131400")
        .bytes()
        .fold(0u32, |r, b| (r * 10 + u32::from(b - b'0')) % 97);
    format!("DE{:02}{body}", 98 - rest)
}

fn name() -> impl Strategy<Value = String> {
    prop_oneof![
        "[A-Za-z][A-Za-z0-9 &/.'-]{0,90}",
        "[A-Z][a-zéüßñøł ,<>\"=+@]{0,40}",
    ]
}

/// A valid file of either kind: rupees between Indian accounts, or euros
/// between IBANs.
fn file() -> impl Strategy<Value = PayFile> {
    let line = (
        1u128..u128::MAX,
        1i64..9_000_000_000,
        name(),
        0u64..999_999_999_999,
        "[A-Z]{4}0[A-Z0-9]{6}",
        "[ -~é]{0,160}",
    );
    (
        any::<bool>(),
        prop::collection::btree_map(1u128..u128::MAX, line, 1..12),
        name(),
        0i64..4_000_000_000,
        0i64..20_000,
        any::<u128>(),
    )
        .prop_map(|(rupees, lines, payer, created, day, run)| {
            let currency = if rupees { "INR" } else { "EUR" };
            let account = |n: u64, ifsc: &str| Account {
                number: if rupees { format!("{n:012}") } else { iban(n) },
                routing: rupees.then(|| ifsc.to_string()),
            };
            PayFile {
                message_id: message_id(Uuid::from_u128(run)),
                created_at: DateTime::from_timestamp(created, 0).unwrap(),
                payer_name: payer,
                payer: account(4411, "ICIC0000001"),
                currency: currency.into(),
                pay_date: NaiveDate::from_ymd_opt(2000, 1, 1).unwrap()
                    + chrono::Days::new(day as u64),
                lines: lines
                    .into_iter()
                    .map(|(id, (_, cents, payee_name, number, ifsc, remittance))| {
                        let line_id = Uuid::from_u128(id);
                        let amount = Decimal::new(cents, 2);
                        PayLine {
                            line_id,
                            reference: reference(line_id),
                            method: Method::for_amount(currency, amount),
                            payee_name,
                            payee: account(number, &ifsc),
                            amount,
                            remittance,
                        }
                    })
                    .collect(),
            }
        })
}

/// What a bank reads back for one payment.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Read {
    reference: String,
    name: String,
    account: String,
    routing: Option<String>,
    method: String,
    amount: Decimal,
}

fn expected(file: &PayFile) -> Vec<Read> {
    let mut out: Vec<Read> = file
        .lines
        .iter()
        .map(|l| Read {
            reference: l.reference.clone(),
            name: text::latin(&l.payee_name, 70),
            account: l.payee.number.clone(),
            routing: l.payee.routing.clone(),
            method: l.method.as_str().into(),
            amount: l.amount,
        })
        .collect();
    out.sort();
    out
}

fn read_xml(bytes: &[u8]) -> (Vec<Read>, usize, Decimal) {
    let doc = xml::parse(bytes).expect("well formed");
    let body = doc.root.child("CstmrCdtTrfInitn").unwrap();
    let mut out = Vec::new();
    for block in body.all("PmtInf") {
        let local = block.text_at(&["PmtTpInf", "LclInstrm", "Prtry"]);
        let before = out.len();
        for tx in block.all("CdtTrfTxInf") {
            let text = |path: &[&str]| tx.text_at(path).map(str::to_string);
            let agent = ["CdtrAgt", "FinInstnId", "ClrSysMmbId", "MmbId"];
            out.push(Read {
                reference: text(&["PmtId", "EndToEndId"]).unwrap(),
                name: text(&["Cdtr", "Nm"]).unwrap(),
                account: text(&["CdtrAcct", "Id", "IBAN"])
                    .or_else(|| text(&["CdtrAcct", "Id", "Othr", "Id"]))
                    .unwrap(),
                routing: text(&agent),
                method: local.unwrap_or("TRANSFER").to_string(),
                amount: text(&["Amt", "InstdAmt"]).unwrap().parse().unwrap(),
            });
        }
        let sum: Decimal = out[before..].iter().map(|r| r.amount).sum();
        let stated: Decimal = block.text_at(&["CtrlSum"]).unwrap().parse().unwrap();
        assert_eq!(stated, sum);
    }
    out.sort();
    let header = body.child("GrpHdr").unwrap();
    let number = |n: &str| header.text_at(&[n]).unwrap();
    (
        out,
        number("NbOfTxs").parse().unwrap(),
        number("CtrlSum").parse().unwrap(),
    )
}

fn read_csv(bytes: &[u8]) -> Vec<Read> {
    let text = std::str::from_utf8(bytes).unwrap();
    let mut rows = text.split_terminator("\r\n").map(|row| {
        row[1..row.len() - 1]
            .split("\",\"")
            .map(str::to_string)
            .collect::<Vec<_>>()
    });
    assert_eq!(rows.next().unwrap(), neft_csv::HEADER);
    let mut out: Vec<Read> = rows
        .map(|r| Read {
            method: r[0].clone(),
            name: r[1].trim_start().to_string(),
            account: r[2].clone(),
            routing: Some(r[3].clone()),
            amount: r[4].parse().unwrap(),
            reference: r[7].clone(),
        })
        .collect();
    out.sort();
    out
}

proptest! {
    #![proptest_config(config())]

    /// Property 3: a file is exact and reproducible. Reading it back gives the
    /// lines' payee, account, routing code, method, reference and amount; the
    /// count and total equal the exact sums; building it again, from the lines
    /// in another order, gives the same bytes.
    ///
    /// Validates: Requirements 2.3, 2.4, 2.7
    #[test]
    fn property_3_a_file_is_exact_and_reproducible(
        file in file(),
        turn in any::<prop::sample::Index>(),
    ) {
        let total: Decimal = file.lines.iter().map(|l| l.amount).sum();
        let mut reordered = file.clone();
        let at = turn.index(reordered.lines.len());
        reordered.lines.rotate_left(at);

        let bytes = build(Format::Pain001, &file).expect("a valid file");
        let (read, count, sum) = read_xml(&bytes);
        prop_assert_eq!(read, expected(&file));
        prop_assert_eq!(count, file.lines.len());
        prop_assert_eq!(sum, total);
        prop_assert_eq!(&build(Format::Pain001, &reordered).unwrap(), &bytes);

        let sheet = build(Format::NeftRtgsCsv, &file);
        prop_assert_eq!(sheet.is_ok(), file.currency == "INR");
        if let Ok(sheet) = sheet {
            let read = read_csv(&sheet);
            prop_assert_eq!(read.iter().map(|r| r.amount).sum::<Decimal>(), total);
            prop_assert_eq!(read, expected(&file));
            prop_assert_eq!(build(Format::NeftRtgsCsv, &reordered).unwrap(), sheet);
        }
    }

    /// Property 4: every generated `pain.001` satisfies the message schema.
    ///
    /// Validates: Requirements 2.3
    #[test]
    fn property_4_every_pain_001_satisfies_the_schema(file in file()) {
        let bytes = build(Format::Pain001, &file).expect("a valid file");
        prop_assert_eq!(Schema::load().check(&bytes), Ok(()));
    }
}
