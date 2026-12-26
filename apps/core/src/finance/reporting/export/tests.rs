//! Property 18 of the suite-docs-email-reports spec, and the fixtures the web's
//! own tables are held to as well.

use proptest::prelude::*;

use super::*;

/// Read back what [`ReportTable::to_csv`] wrote, by the rules of RFC 4180.
fn parse_csv(text: &str) -> Vec<Vec<String>> {
    let (mut lines, mut line, mut cell) = (Vec::new(), Vec::new(), String::new());
    let mut chars = text.chars().peekable();
    let mut quoted = false;
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                cell.push('"');
            }
            '"' => quoted = !quoted,
            ',' if !quoted => line.push(std::mem::take(&mut cell)),
            '\r' if !quoted => {
                assert_eq!(chars.next(), Some('\n'));
                line.push(std::mem::take(&mut cell));
                lines.push(std::mem::take(&mut line));
            }
            c => cell.push(c),
        }
    }
    assert!(!quoted && cell.is_empty() && line.is_empty(), "unfinished");
    lines
}

fn cell() -> impl Strategy<Value = String> {
    prop_oneof![
        3 => "-?[0-9]{1,18}\\.[0-9]{4}",
        2 => "[=+@\t\r-][ -~]{0,12}",
        3 => "[ -~\n\"é₹,]{0,16}",
    ]
}

fn table() -> impl Strategy<Value = ReportTable> {
    (1usize..7).prop_flat_map(|width| {
        let rows = prop::collection::vec(prop::collection::vec(cell(), width), 0..12);
        let labels = prop::collection::vec("[A-Z][a-z ]{0,9}", width);
        (labels, rows).prop_map(|(labels, rows)| ReportTable {
            columns: labels
                .into_iter()
                .map(|label| Column {
                    label,
                    money: false,
                    right: false,
                })
                .collect(),
            rows: rows
                .into_iter()
                .map(|cells| Row {
                    kind: RowKind::Line,
                    cells,
                })
                .collect(),
        })
    })
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, ..ProptestConfig::default() })]

    /// Property 18: a byte-order mark, then the headings and every row, each
    /// field quoted with its quotes doubled, text that starts like a formula
    /// prefixed with `'`, no plain amount altered, and CRLF after every line.
    ///
    /// Validates: Requirements 10.1
    #[test]
    fn property_18_the_csv_says_exactly_what_the_table_says(table in table()) {
        let csv = table.to_csv();
        let body = csv.strip_prefix('\u{feff}').expect("one byte-order mark");
        let marks = body.starts_with('\u{feff}');
        prop_assert!(!marks && body.ends_with("\r\n"));
        let mut lines = parse_csv(body).into_iter();
        let labels: Vec<String> = table.columns.iter().map(|c| c.label.clone()).collect();
        prop_assert_eq!(lines.next(), Some(labels));
        for row in &table.rows {
            let expected: Vec<String> = row
                .cells
                .iter()
                .map(|cell| {
                    let amount = !cell.is_empty()
                        && cell.parse::<rust_decimal::Decimal>().is_ok()
                        && !cell.starts_with('+')
                        && !cell.contains('_')
                        && !cell.starts_with('.')
                        && !cell.starts_with("-.")
                        && !cell.ends_with('.');
                    let formula = cell.starts_with(['=', '+', '-', '@', '\t', '\r']);
                    if formula && !amount {
                        format!("'{cell}")
                    } else {
                        cell.clone()
                    }
                })
                .collect();
            prop_assert_eq!(lines.next(), Some(expected));
        }
        prop_assert_eq!(lines.next(), None);
        // Every field is quoted, so the first and last characters of a line are.
        prop_assert!(body.starts_with('"') && body.ends_with("\"\r\n"));
    }
}

/// The tables and the CSV equal what the web's own code made of the same reads:
/// `expected` in each fixture was written by `model.ts` and `csv.ts`.
#[test]
fn the_tables_are_the_ones_on_screen() {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/report_tables");
    let mut seen = 0;
    for entry in std::fs::read_dir(folder).expect("fixtures") {
        let path = entry.expect("entry").path();
        let text = std::fs::read_to_string(&path).expect("fixture");
        let fixture: Value = serde_json::from_str(&text).expect("json");
        let report = Report::parse(field(&fixture, "report")).expect("a known report");
        let parties = serde_json::from_value(fixture["party_names"].clone()).expect("names");
        let table = report.table(list(&fixture, "pages"), &parties);
        let shown = table.as_ref().map(|t| serde_json::to_value(t).unwrap());
        assert_eq!(
            shown.unwrap_or(Value::Null),
            fixture["expected"]["table"],
            "{}",
            path.display()
        );
        let csv = table.map(|t| t.to_csv());
        assert_eq!(
            csv.as_deref().and_then(|c| c.strip_prefix('\u{feff}')),
            fixture["expected"]["csv"].as_str(),
            "{}",
            path.display()
        );
        seen += 1;
    }
    assert!(seen >= Report::ALL.len(), "{seen} fixtures");
}

#[test]
fn files_are_named_after_the_report_and_its_dates() {
    assert_eq!(
        file_name("Profit and loss", None, "2026-04-01_to_2026-04-30", "csv"),
        "profit-and-loss_2026-04-01_to_2026-04-30.csv"
    );
    assert_eq!(
        file_name(
            "Customer statement",
            Some("Açme & Co."),
            "as-at_2026-04-30",
            "pdf"
        ),
        "customer-statement_a-me-co_as-at_2026-04-30.pdf"
    );
}
