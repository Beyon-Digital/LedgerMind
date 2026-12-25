//! Property tests for the MT940 and CAMT.053 parsers (spec
//! `.kiro/specs/bank-statement-formats/`, properties 1 to 4).
//!
//! Kept out of `parsers/`, which a container test `#[path]`-includes and whose
//! crate has no `proptest`.

use proptest::prelude::*;
use rust_decimal::Decimal;

use super::parsers::{camt053, mt940, ParseReport};

fn config() -> ProptestConfig {
    ProptestConfig {
        cases: 256,
        failure_persistence: None,
        ..ProptestConfig::default()
    }
}

fn dec(text: &str) -> Decimal {
    text.parse().expect("decimal text")
}

/// Cents as `1234,56` (MT940) or `1234.56` (CAMT).
fn text(cents: i64, mark: char) -> String {
    format!("{}{mark}{:02}", cents / 100, cents % 100)
}

fn has(report: &ParseReport, prefix: &str) -> bool {
    report.assumptions.iter().any(|a| a.starts_with(prefix))
}

/// Text that looks enough like a statement to get past the first checks.
fn nearly_mt940() -> impl Strategy<Value = Vec<u8>> {
    let piece = prop_oneof![
        Just(":20:X\n".to_string()),
        Just(":25:ACC\n".to_string()),
        Just(":60F:C240101EUR10,00\n".to_string()),
        Just(":62F:C240102EUR10,00\n".to_string()),
        Just("-}\n{4:\n".to_string()),
        "[ -~é?/]{0,40}".prop_map(|s| format!(":61:{s}\n")),
        "(240[0-9]{3}){0,1}[0-9CDR,]{0,20}[ -~ü]{0,20}".prop_map(|s| format!(":61:{s}\n")),
        "[ -~ß?/]{0,60}".prop_map(|s| format!(":86:{s}\n")),
        "[0-9]{3}(\\?[0-9]{2}[a-zé?]{0,8}){0,5}".prop_map(|s| format!(":86:{s}\n")),
        "(/(EREF|REMI|NAME|CNTP)/[a-zé/]{0,12}){0,4}".prop_map(|s| format!(":86:{s}\n")),
        "[ -~]{0,30}\n",
    ];
    prop::collection::vec(piece, 0..14).prop_map(|v| v.concat().into_bytes())
}

fn nearly_camt() -> impl Strategy<Value = Vec<u8>> {
    let piece = prop_oneof![
        Just("<Stmt>".to_string()),
        Just("</Stmt>".to_string()),
        Just("<Ntry>".to_string()),
        Just("</Ntry>".to_string()),
        Just("<NtryDtls><TxDtls/><TxDtls/></NtryDtls>".to_string()),
        Just("<CdtDbtInd>CRDT</CdtDbtInd>".to_string()),
        "[0-9.,eE+-]{0,32}".prop_map(|s| format!("<Amt Ccy=\"EUR\">{s}</Amt>")),
        "[ -;=?-~é&]{0,20}".prop_map(|s| format!("<BookgDt><Dt>{s}</Dt></BookgDt>")),
        "[ -~é]{0,20}",
    ];
    prop::collection::vec(piece, 0..14).prop_map(|v| {
        format!(
            "<Document xmlns=\"urn:iso:std:iso:20022:tech:xsd:camt.053.001.02\">\
             <BkToCstmrStmt><Stmt><Ntry>{}</Ntry></Stmt></BkToCstmrStmt></Document>",
            v.concat()
        )
        .into_bytes()
    })
}

proptest! {
    #![proptest_config(config())]

    /// Property 1: the parsers never panic, whatever bytes they are given.
    ///
    /// Validates: Requirements 4.5
    #[test]
    fn property_1_the_parsers_never_panic(
        raw in prop::collection::vec(any::<u8>(), 0..400),
        swift in nearly_mt940(),
        iso in nearly_camt(),
        cut in any::<prop::sample::Index>(),
    ) {
        for bytes in [&raw, &swift, &iso] {
            let cut = &bytes[..cut.index(bytes.len() + 1)];
            for content in [bytes.as_slice(), cut] {
                let _ = mt940::parse(content);
                let _ = camt053::parse(content);
            }
        }
    }

    /// Property 2: MT940 amounts are exact and the mark gives the direction.
    /// Property 3: the balance report says reconciled exactly when the closing
    /// balance is the opening balance plus money in less money out.
    ///
    /// Validates: Requirements 2.3, 2.4, 4.1, 4.2
    #[test]
    fn property_2_and_3_mt940_amounts_are_exact_and_the_balance_report_is_right(
        opening in -5_000_000_00i64..5_000_000_00,
        lines in prop::collection::vec((1i64..9_000_000_00, 0usize..4), 0..12),
        drift in prop_oneof![3 => Just(0i64), 1 => -500i64..500],
    ) {
        const MARKS: [(&str, bool); 4] = [("C", true), ("D", false), ("RC", false), ("RD", true)];
        let balance = |cents: i64| {
            let side = if cents < 0 { 'D' } else { 'C' };
            format!("{side}240102EUR{}", text(cents.abs(), ','))
        };
        let sum: i64 = lines
            .iter()
            .map(|(cents, mark)| if MARKS[*mark].1 { *cents } else { -*cents })
            .sum();
        let mut file = format!(":20:T\n:25:A\n:28C:1\n:60F:{}\n", balance(opening));
        for (i, (cents, mark)) in lines.iter().enumerate() {
            file.push_str(&format!(
                ":61:2401020102{}{}NTRFREF{i}//B{i}\n:86:line {i}\n",
                MARKS[*mark].0,
                text(*cents, ',')
            ));
        }
        file.push_str(&format!(":62F:{}\n", balance(opening + sum + drift)));

        let report = mt940::parse(file.as_bytes()).expect("parses");
        prop_assert_eq!(report.rows.len(), lines.len());
        for (row, (cents, mark)) in report.rows.iter().zip(&lines) {
            prop_assert!(row.parse_error.is_none());
            prop_assert_eq!(dec(row.amount.as_deref().unwrap()), Decimal::new(*cents, 2));
            let expected = if MARKS[*mark].1 { "CREDIT" } else { "DEBIT" };
            prop_assert_eq!(row.direction.as_deref(), Some(expected));
        }
        prop_assert_eq!(has(&report, "balance_reconciled:statement1"), drift == 0);
        prop_assert_eq!(has(&report, "balance_mismatch:statement1"), drift != 0);
    }

    /// Property 4: a CAMT batch splits exactly when every transaction has an
    /// amount and they sum to the entry; either way the rows sum to the entry.
    ///
    /// Validates: Requirements 3.3, 4.1
    #[test]
    fn property_4_a_batch_splits_only_when_it_sums(
        parts in prop::collection::vec((1i64..1_000_000_00, prop::bool::weighted(0.95)), 2..8),
        drift in prop_oneof![2 => Just(0i64), 1 => 1i64..500],
    ) {
        let total: i64 = parts.iter().map(|(c, _)| c).sum::<i64>() + drift;
        let details: String = parts
            .iter()
            .map(|(cents, stated)| {
                let amount = if *stated {
                    format!(
                        "<AmtDtls><TxAmt><Amt Ccy=\"EUR\">{}</Amt></TxAmt></AmtDtls>",
                        text(*cents, '.')
                    )
                } else {
                    String::new()
                };
                format!("<TxDtls>{amount}</TxDtls>")
            })
            .collect();
        let xml = format!(
            "<Document xmlns=\"urn:iso:std:iso:20022:tech:xsd:camt.053.001.04\"><BkToCstmrStmt><Stmt>\
             <Ntry><Amt Ccy=\"EUR\">{}</Amt><CdtDbtInd>DBIT</CdtDbtInd><Sts>BOOK</Sts>\
             <BookgDt><Dt>2024-01-02</Dt></BookgDt><AcctSvcrRef>E1</AcctSvcrRef>\
             <NtryDtls>{details}</NtryDtls></Ntry></Stmt></BkToCstmrStmt></Document>",
            text(total, '.')
        );
        let report = camt053::parse(xml.as_bytes()).expect("parses");
        let splits = drift == 0 && parts.iter().all(|(_, stated)| *stated);
        prop_assert_eq!(report.rows.len(), if splits { parts.len() } else { 1 });
        prop_assert_eq!(has(&report, "batch_kept_whole:row1"), !splits);
        let sum: Decimal = report.rows.iter().map(|r| dec(r.amount.as_deref().unwrap())).sum();
        prop_assert_eq!(sum, Decimal::new(total, 2));
        let mut references: Vec<_> = report.rows.iter().map(|r| r.provider_ref.clone()).collect();
        references.sort();
        references.dedup();
        prop_assert_eq!(references.len(), report.rows.len());
    }
}
