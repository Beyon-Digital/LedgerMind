//! Property 22 of the suite-docs-email-reports spec.

use proptest::prelude::*;

use super::super::tests::read;
use super::*;
use crate::finance::reporting::export::Column as HeadColumn;

fn about(generated: &str) -> Heading {
    Heading {
        workspace: "Aster Studio".into(),
        title: "Profit and loss".into(),
        subject: None,
        when: "1 Apr 2026 to 30 Apr 2026".into(),
        basis: "By accounting date".into(),
        generated: format!("Generated {generated}"),
    }
}

/// Up to nine columns of short words and amounts.
fn table() -> impl Strategy<Value = ReportTable> {
    let kind = prop::sample::select(vec![RowKind::Section, RowKind::Line, RowKind::Total]);
    prop::collection::vec(any::<bool>(), 1..9).prop_flat_map(move |money| {
        let cells: Vec<BoxedStrategy<String>> = money
            .iter()
            .map(|money| match money {
                true => "-?[0-9]{1,9}\\.[0-9]{4}".boxed(),
                false => "[A-Za-z]{0,6}".boxed(),
            })
            .collect();
        let rows = prop::collection::vec((kind.clone(), cells), 0..90);
        rows.prop_map(move |rows| ReportTable {
            columns: money
                .iter()
                .map(|money| HeadColumn {
                    label: "Head".into(),
                    money: *money,
                    right: *money,
                })
                .collect(),
            rows: rows
                .into_iter()
                .map(|(kind, cells)| Row { kind, cells })
                .collect(),
        })
    })
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 100, ..ProptestConfig::default() })]

    /// Property 22: the same table and time give the same bytes, every cell is on
    /// the page exactly as given, and another time changes only the line that
    /// says it.
    ///
    /// Validates: Requirements 10.2
    #[test]
    fn property_22_same_report_same_bytes(table in table()) {
        let first = report(&about("25 Dec 2026, 10:15 UTC"), &table).unwrap();
        prop_assert_eq!(&first, &report(&about("25 Dec 2026, 10:15 UTC"), &table).unwrap());
        let text = read(&first);
        let shown: std::collections::HashSet<&str> = text.lines().collect();
        for cell in table.rows.iter().flat_map(|r| &r.cells).filter(|c| !c.is_empty()) {
            prop_assert!(shown.contains(cell.as_str()), "{} is not in\n{}", cell, text);
        }
        let later = read(&report(&about("26 Dec 2026, 09:00 UTC"), &table).unwrap());
        prop_assert_eq!(text.lines().count(), later.lines().count());
        let changed: Vec<&str> = text
            .lines()
            .zip(later.lines())
            .filter(|(a, b)| a != b)
            .map(|(a, _)| a)
            .collect();
        prop_assert_eq!(changed, vec!["Generated 25 Dec 2026, 10:15 UTC"]);
    }
}

/// Writes one of each width to `DOCUMENTS_OUT_SAMPLES`, to be looked at.
#[test]
fn samples() {
    let Ok(folder) = std::env::var("DOCUMENTS_OUT_SAMPLES") else {
        return;
    };
    let fixtures = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/report_tables");
    for name in ["income_statement", "ar_aging", "control_tie_out"] {
        let text = std::fs::read_to_string(format!("{fixtures}/{name}.json")).unwrap();
        let fixture: serde_json::Value = serde_json::from_str(&text).unwrap();
        let kind = crate::finance::reporting::export::Report::parse(name).unwrap();
        let names = serde_json::from_value(fixture["party_names"].clone()).unwrap();
        let table = kind
            .table(fixture["pages"].as_array().unwrap(), &names)
            .unwrap();
        let bytes = report(&about("25 Dec 2026, 10:15 UTC"), &table).unwrap();
        std::fs::write(format!("{folder}/{name}.pdf"), bytes).unwrap();
    }
}
