use std::fs;
use std::path::Path;

use finops_core::{MONETARY_SCALE, Monetary};
use serde_json::Value;

#[test]
fn render_matches_every_captured_legacy_format_money_case() {
    let corpus: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../apps/api/corpus/format-money.json"
    )))
    .expect("captured money corpus must be valid JSON");

    assert_eq!(corpus["numeric_contract"], "NUMERIC(28,4)");
    let cases = corpus["cases"]
        .as_array()
        .expect("money corpus cases must be an array");
    assert!(!cases.is_empty(), "money corpus must contain cases");

    for case in cases {
        let input = case["input"].as_str().expect("case input must be text");
        let expected = case["output"].as_str().expect("case output must be text");
        let money = Monetary::try_from_str(input).expect("captured input must parse");

        assert_eq!(money.as_decimal().scale(), MONETARY_SCALE, "input={input}");
        assert_eq!(money.render(), expected, "input={input}");
    }
}

#[test]
fn monetary_module_declares_no_binary_float_types() {
    let source_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/money.rs");
    let source = fs::read_to_string(&source_path).expect("money module must be readable");
    let identifiers: Vec<&str> = source
        .split(|character: char| !(character.is_ascii_alphanumeric() || character == '_'))
        .filter(|token| !token.is_empty())
        .collect();

    for forbidden in [["f", "32"].concat(), ["f", "64"].concat()] {
        assert!(
            !identifiers
                .iter()
                .any(|identifier| **identifier == forbidden),
            "{} must not declare the forbidden type {forbidden}",
            source_path.display()
        );
    }
}
