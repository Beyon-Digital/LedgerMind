//! The JSON wire path of a draft's tax fields (`tax_choice`, `tax_reason`,
//! `tax_date`, `place_of_supply`; requirements 3.1, 3.7, 3.9): what the
//! decoders accept, what they refuse and with which field, and that a request
//! that states none of them decodes to an empty intent.

use serde_json::{json, Value};

use super::specs::{
    decode_correctspec_v, decode_draftlinespec_v, decode_draftspec_v, decode_updatedraftspec_v,
};
use super::wire::ApiErr;
use crate::finance::commercial::documents::types::{
    ReverseChargeSpec, TaxChoiceSpec, TaxInputsSpec, WithholdingSpec,
};
use crate::tax::gst::ItcEligibility;

const ID: &str = "11111111-1111-4111-8111-111111111111";

fn line(extra: Value) -> Value {
    let mut line = json!({
        "description": "Work",
        "quantity": "1",
        "unit_price": "10.00",
    });
    for (k, v) in extra.as_object().expect("object").iter() {
        line[k] = v.clone();
    }
    line
}

fn draft(extra: Value, lines: Vec<Value>) -> Value {
    let mut draft = json!({
        "kind": "INVOICE",
        "party_id": ID,
        "book_id": ID,
        "currency": "INR",
        "memo": "m",
        "source_channel": "API",
        "lines": lines,
    });
    for (k, v) in extra.as_object().expect("object").iter() {
        draft[k] = v.clone();
    }
    draft
}

fn refused<T>(result: Result<T, ApiErr>) -> (String, Option<String>) {
    match result {
        Ok(_) => panic!("expected the decoder to refuse"),
        Err(e) => (e.reason, e.field),
    }
}

#[test]
fn a_request_stating_no_tax_field_decodes_to_an_empty_intent() {
    let spec = decode_draftspec_v(&draft(json!({}), vec![line(json!({}))]))
        .unwrap_or_else(|e| panic!("refused: {}", e.reason));
    assert_eq!(spec.tax.tax_date, None);
    assert!(spec.tax.place_of_supply.is_none());
    let l = &spec.lines[0];
    assert_eq!(l.tax.choice, None);
    assert_eq!(l.tax.reason, None);
    assert!(l.tax.carry.is_none(), "a carry never comes from the wire");

    // Explicit nulls are the same as absence.
    let spec = decode_draftspec_v(&draft(
        json!({"tax_date": null, "place_of_supply": null}),
        vec![line(json!({"tax_choice": null, "tax_reason": null}))],
    ))
    .unwrap_or_else(|e| panic!("refused: {}", e.reason));
    assert_eq!(spec.tax.tax_date, None);
    assert!(spec.tax.place_of_supply.is_none());
    assert_eq!(spec.lines[0].tax.choice, None);
}

#[test]
fn stated_tax_fields_reach_the_spec() {
    let spec = decode_draftspec_v(&draft(
        json!({
            "tax_date": "2026-06-15",
            "place_of_supply": {"value": "27", "reason": "Delivered to the Pune site"},
        }),
        vec![line(
            json!({"tax_choice": "NO_TAX", "tax_reason": "Export under bond"}),
        )],
    ))
    .unwrap_or_else(|e| panic!("refused: {}", e.reason));
    assert_eq!(
        spec.tax.tax_date.expect("date").to_db_string(),
        "2026-06-15"
    );
    let place = spec.tax.place_of_supply.expect("place");
    assert_eq!(place.value, "27");
    assert_eq!(place.reason.as_deref(), Some("Delivered to the Pune site"));
    assert_eq!(spec.lines[0].tax.choice, Some(TaxChoiceSpec::NoTax));
    assert_eq!(
        spec.lines[0].tax.reason.as_deref(),
        Some("Export under bond")
    );

    // A place of supply may omit its reason; the draft decides whether that
    // is enough.
    let spec = decode_draftspec_v(&draft(
        json!({"place_of_supply": {"value": "export"}}),
        vec![line(json!({}))],
    ))
    .unwrap_or_else(|e| panic!("refused: {}", e.reason));
    assert_eq!(spec.tax.place_of_supply.expect("place").reason, None);
}

#[test]
fn an_update_and_a_correction_decode_the_same_fields() {
    let update = decode_updatedraftspec_v(&json!({
        "header_id": ID,
        "expected_version": 3,
        "tax_date": "2026-06-15",
        "place_of_supply": {"value": "auto"},
        "lines": [line(json!({"tax_choice": "NO_TAX", "tax_reason": "why"}))],
    }))
    .unwrap_or_else(|e| panic!("refused: {}", e.reason));
    assert!(update.tax.tax_date.is_some());
    assert_eq!(update.tax.place_of_supply.expect("place").value, "auto");
    let lines = update.lines.expect("lines");
    assert_eq!(lines[0].tax.choice, Some(TaxChoiceSpec::NoTax));

    let correct = decode_correctspec_v(&json!({
        "accounting_date": "2026-06-20",
        "lines": [line(json!({"tax_choice": "NO_TAX", "tax_reason": "why"}))],
    }))
    .unwrap_or_else(|e| panic!("refused: {}", e.reason));
    let lines = correct.lines.expect("lines");
    assert_eq!(lines[0].tax.choice, Some(TaxChoiceSpec::NoTax));
    assert_eq!(lines[0].tax.reason.as_deref(), Some("why"));
}

#[test]
fn tax_inputs_say_set_remove_or_nothing_and_refuse_an_unknown_key() {
    let decode = |extra: Value| decode_draftspec_v(&draft(extra, vec![line(json!({}))]));
    let inputs = |extra: Value| {
        decode(extra)
            .unwrap_or_else(|e| panic!("refused: {}", e.reason))
            .tax
            .inputs
    };
    assert_eq!(inputs(json!({})), TaxInputsSpec::default());
    assert_eq!(
        inputs(json!({"tax_inputs": {}})),
        TaxInputsSpec::default(),
        "an empty object states nothing"
    );
    assert_eq!(
        inputs(json!({"tax_inputs": null})),
        TaxInputsSpec::cleared()
    );
    assert_eq!(
        inputs(json!({"tax_inputs": {"reverse_charge": null}})).reverse_charge,
        Some(None)
    );
    assert_eq!(
        inputs(json!({"tax_inputs": {"reverse_charge": {"value": true, "reason": "why"}}}))
            .reverse_charge,
        Some(Some(ReverseChargeSpec {
            value: true,
            reason: Some("why".into()),
        }))
    );

    assert_eq!(
        inputs(json!({"tax_inputs": {"withholding": {"section": "S1", "catch_up_base": "9"}}}))
            .withholding,
        Some(Some(WithholdingSpec::Section {
            section: "S1".into(),
            catch_up_base: Some("9".into()),
        }))
    );
    assert_eq!(
        inputs(json!({"tax_inputs": {"withholding": {"none_reason": "why"}}})).withholding,
        Some(Some(WithholdingSpec::None {
            reason: Some("why".into()),
        }))
    );

    assert_eq!(
        inputs(json!({"tax_inputs": {"collection": {"section": "C1"}}})).collection,
        Some(Some("C1".to_string()))
    );

    for bad in [
        json!([]),
        json!("yes"),
        json!({"reverse_charges": null}),
        json!({"reverse_charge": true}),
        json!({"reverse_charge": {"reason": "no value"}}),
        json!({"reverse_charge": {"value": "true"}}),
        json!({"reverse_charge": {"value": true, "rate": "5"}}),
        json!({"withholding": {"section": "S1", "rate": "0"}}),
        json!({"withholding": {"section": "S1", "none_reason": "both"}}),
        json!({"withholding": {"section": "S1", "catch_up_base": 100}}),
        json!({"withholding": {}}),
        json!({"collection": "C1"}),
        json!({"collection": {"section": "C1", "rate": "0"}}),
    ] {
        let (_, field) = refused(decode(json!({"tax_inputs": bad})));
        assert_eq!(field.as_deref(), Some("tax_inputs"));
    }
}

#[test]
fn an_itc_override_states_an_outcome_and_a_reason() {
    let decode = |stated: Value| decode_draftlinespec_v(&line(json!({"itc_override": stated})));
    let spec = decode(json!({"outcome": "ELIGIBLE", "reason": "why"}))
        .unwrap_or_else(|e| panic!("refused: {}", e.reason));
    let stated = spec.tax.itc_override.expect("override");
    assert_eq!(stated.outcome, ItcEligibility::Eligible);
    assert_eq!(stated.reason.as_deref(), Some("why"));
    let none = decode(Value::Null).unwrap_or_else(|e| panic!("refused: {}", e.reason));
    assert!(none.tax.itc_override.is_none());
    for bad in [
        json!("ELIGIBLE"),
        json!({"outcome": "UNREVIEWED"}),
        json!({"outcome": "eligible"}),
        json!({"reason": "no outcome"}),
        json!({"outcome": "ELIGIBLE", "blocked": false}),
    ] {
        let (_, field) = refused(decode(bad));
        assert_eq!(field.as_deref(), Some("itc_override"));
    }
}

#[test]
fn a_malformed_tax_field_is_refused_naming_the_field() {
    // Only the upper-case token is a choice.
    for bad in [json!("no_tax"), json!("NONE"), json!("")] {
        let (reason, field) = refused(decode_draftlinespec_v(&line(json!({"tax_choice": bad}))));
        assert_eq!(reason, "expected_no_tax");
        assert_eq!(field.as_deref(), Some("tax_choice"));
    }
    let (_, field) = refused(decode_draftlinespec_v(&line(json!({"tax_choice": 5}))));
    assert_eq!(field.as_deref(), Some("tax_choice"));
    let (_, field) = refused(decode_draftlinespec_v(&line(json!({"tax_reason": 5}))));
    assert_eq!(field.as_deref(), Some("tax_reason"));

    let place = |p: Value| draft(json!({"place_of_supply": p}), vec![line(json!({}))]);
    for bad in [json!("27"), json!({"reason": "r"}), json!({"value": 27})] {
        let (_, field) = refused(decode_draftspec_v(&place(bad)));
        assert_eq!(field.as_deref(), Some("place_of_supply"));
    }
    let (_, field) = refused(decode_draftspec_v(&draft(
        json!({"tax_date": "15-06-2026"}),
        vec![line(json!({}))],
    )));
    assert_eq!(field.as_deref(), Some("tax_date"));
    let (_, field) = refused(decode_draftspec_v(&draft(
        json!({"tax_date": 20260615}),
        vec![line(json!({}))],
    )));
    assert_eq!(field.as_deref(), Some("tax_date"));
}
