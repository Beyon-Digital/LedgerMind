//! The command payload a draft is digested from (requirement 3.1): the tax
//! fields join it only when stated, so the idempotency digest of every request
//! that does not use them is the one it had before this phase.

use serde_json::json;
use uuid::Uuid;

use super::*;
use crate::finance::context::AccountingDate;

fn line() -> DraftLineSpec {
    DraftLineSpec {
        catalog_item_id: None,
        description: "Work".into(),
        quantity: "1".into(),
        unit_price: "10.00".into(),
        uom_code: None,
        discount_percent: None,
        tax_code: Some("GST18".into()),
        tax_mode: None,
        account_id: None,
        dimension_set_id: None,
        source_line_ref: None,
        tax: LineTaxIntent::default(),
    }
}

fn spec() -> DraftSpec {
    DraftSpec {
        kind: DocumentKind::Invoice,
        party_id: Uuid::nil(),
        book_id: Uuid::nil(),
        series_id: None,
        currency: "INR".into(),
        payment_terms_id: None,
        due_date: None,
        original_header_id: None,
        independent_credit_reason: None,
        doc_discount_percent: None,
        doc_discount_amount: None,
        memo: "m".into(),
        source_channel: "API".into(),
        lines: vec![line()],
        tax: HeaderTaxIntent::default(),
    }
}

/// The payload exactly as it was built before the tax fields existed.
fn pre_phase_payload() -> serde_json::Value {
    json!({
        "document_kind": "INVOICE",
        "party_id": Uuid::nil().to_string(),
        "book_id": Uuid::nil().to_string(),
        "series_id": null,
        "currency": "INR",
        "payment_terms_id": null,
        "due_date": null,
        "original_header_id": null,
        "independent_credit_reason": null,
        "doc_discount_percent": null,
        "doc_discount_amount": null,
        "memo": "m",
        "source_channel": "API",
        "lines": [{
            "catalog_item_id": null,
            "description": "Work",
            "quantity": "1",
            "unit_price": "10.00",
            "uom_code": null,
            "discount_percent": null,
            "tax_code": "GST18",
            "tax_mode": null,
            "account_id": null,
            "dimension_set_id": null,
            "source_line_ref": null,
        }],
    })
}

#[test]
fn a_draft_stating_no_tax_field_keeps_its_pre_phase_payload() {
    assert_eq!(draft_payload(&spec()), pre_phase_payload());

    // A carry is internal and never joins the payload.
    let mut carried = spec();
    carried.lines[0].tax.carry = Some(super::super::determine::TaxCarry::Source {
        label: "Kept from quote Q-1 line 1".into(),
    });
    assert_eq!(draft_payload(&carried), pre_phase_payload());
}

#[test]
fn stated_tax_fields_join_the_payload_under_their_own_keys() {
    let mut stated = spec();
    stated.tax.tax_date = Some(AccountingDate::parse("2026-06-15").expect("date"));
    stated.tax.place_of_supply = Some(PosOverrideSpec {
        value: "27".into(),
        reason: Some("Delivered to Pune".into()),
    });
    stated.lines[0].tax.choice = Some(TaxChoiceSpec::NoTax);
    stated.lines[0].tax.reason = Some("Export under bond".into());

    let payload = draft_payload(&stated);
    assert_eq!(payload["tax_date"], "2026-06-15");
    assert_eq!(
        payload["place_of_supply"],
        json!({"value": "27", "reason": "Delivered to Pune"})
    );
    assert_eq!(payload["lines"][0]["tax_choice"], "NO_TAX");
    assert_eq!(payload["lines"][0]["tax_reason"], "Export under bond");
    assert_ne!(payload, pre_phase_payload());

    // Stating one of them leaves the other keys out.
    let mut only_date = spec();
    only_date.tax.tax_date = Some(AccountingDate::parse("2026-06-15").expect("date"));
    let payload = draft_payload(&only_date);
    assert!(payload.get("place_of_supply").is_none());
    assert!(payload.get("tax_inputs").is_none());

    let mut reverse = spec();
    reverse.tax.inputs.reverse_charge = Some(Some(ReverseChargeSpec {
        value: true,
        reason: Some("Notified service from an agent".into()),
    }));
    assert_eq!(
        draft_payload(&reverse)["tax_inputs"],
        json!({"reverse_charge": {"value": true, "reason": "Notified service from an agent"}})
    );
    assert!(payload["lines"][0].get("tax_choice").is_none());
    assert!(payload["lines"][0].get("tax_reason").is_none());
}

#[test]
fn a_line_intent_adds_only_what_it_states() {
    let mut entry = json!({"description": "Work"});
    insert_line_tax_intent(&mut entry, &LineTaxIntent::default());
    assert_eq!(entry, json!({"description": "Work"}));

    insert_line_tax_intent(
        &mut entry,
        &LineTaxIntent {
            choice: Some(TaxChoiceSpec::NoTax),
            reason: None,
            carry: None,
            itc_override: None,
            hsn_sac: None,
            supplier_invoice: None,
        },
    );
    assert_eq!(entry["tax_choice"], "NO_TAX");
    assert!(entry.get("tax_reason").is_none());
}
