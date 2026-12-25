//! The reach tools (spec `design-2b.md` section 8): chat tools, no money
//! movement. The three drafting and dispute tools follow the workspace policy;
//! every other one is `Review::Always` and so always needs a person, including
//! the everyday actions that post to the books (ADR-0011, 8 December 2026).

pub mod apply;
pub mod bank;
pub mod classify;
pub mod common;
pub mod dispute;
pub mod draft;
pub mod edits;
pub mod entries;
pub mod everyday;
pub mod expenses_payables;
pub mod issuing;
pub mod memory_remember;
pub mod orders_flow;
pub mod party;
pub mod procurement;
pub mod review_flow;
pub mod sales;
pub mod submissions;
pub mod tax_return;

pub use apply::PAYMENTS_APPLY;
pub use bank::BANK_OPEN_ACCOUNT;
pub use classify::ITEMS_CLASSIFY;
pub use dispute::AR_DISPUTE_ITEM;
pub use draft::{AP_DRAFT_BILL, AR_DRAFT_INVOICE};
pub use edits::{CATALOG_UPDATE_ITEM, PARTY_UPDATE};
pub use entries::{BANK_CATEGORIZE_LINE, PURCHASES_RECORD_EXPENSE};
pub use expenses_payables::{EXPENSES_REGISTER_CLAIM, PAYABLES_REGISTER_BILL};
pub use issuing::{AR_ISSUE_INVOICE, PAYABLES_POST_BILL};
pub use memory_remember::MEMORY_REMEMBER;
pub use orders_flow::{
    PROCUREMENT_SUBMIT_ORDER, PROCUREMENT_SUBMIT_REQUISITION, SALES_INVOICE_ORDER,
};
pub use party::PARTY_CREATE;
pub use procurement::{PROCUREMENT_CREATE_ORDER, PROCUREMENT_CREATE_REQUISITION};
pub use review_flow::{CLOSE_CHECK_READINESS, PAYABLES_HOLD_PAYMENT, RECON_FIND_MATCHES};
pub use sales::SALES_CREATE_ORDER;
pub use submissions::{AR_RECORD_PROMISE, EXPENSES_SUBMIT_CLAIM, PAYABLES_SUBMIT_BILL};
pub use tax_return::TAX_PREPARE_RETURN;

#[cfg(test)]
mod tests {
    use super::super::gate::{check, ReachBinding};
    use super::super::grants::GRANTS;
    use super::super::registry::all_tools;
    use super::super::tool::{ReachTool, Review, Undo};
    use super::*;
    use crate::copilot::conversations::types::RunMode;
    use proptest::prelude::*;
    use serde_json::json;

    fn invoice_args(qty: &str, price: &str) -> serde_json::Value {
        json!({
            "party_id": "6F9619FF-8B86-D011-B42D-00C04FC964FF",
            "currency": "inr",
            "memo": "  consulting  ",
            "lines": [{"description": "Consulting", "quantity": qty, "unit_price": price, "tax_code": "GST18"}]
        })
    }

    #[test]
    fn every_registered_tool_is_offered_to_some_granted_profile() {
        for tool in all_tools() {
            let reachable = GRANTS.iter().any(|g| {
                ReachBinding::from_run(Some(g.profile_id), RunMode::Act)
                    .map(|b| check(&b, *tool).is_ok())
                    .unwrap_or(false)
            });
            assert!(
                reachable,
                "{} is registered but no profile can use it",
                tool.name()
            );
        }
    }

    /// The undo words and the undo command come from one declaration: a tool
    /// names a compensator exactly when its `Undo` says a person can undo it, and
    /// the compensator is a mapped command other than the write itself.
    #[test]
    fn a_person_undo_names_its_compensator_and_only_then() {
        for tool in all_tools() {
            let person = matches!(tool.undo(), Undo::Person(_));
            assert_eq!(
                person,
                tool.compensator().is_some(),
                "{}: Undo and compensator disagree",
                tool.name()
            );
            if let Some(op) = tool.compensator() {
                assert!(
                    crate::finance::commands::authority::policy_for(op).is_some(),
                    "{}: compensator {op} is not a mapped command",
                    tool.name()
                );
                assert_ne!(op, tool.op(), "{}", tool.name());
            }
        }
    }

    /// A write the activity log cannot undo says so in its own words, and only
    /// a write a person always approves may be one.
    #[test]
    fn a_manual_undo_is_only_for_a_write_a_person_always_approves() {
        for tool in all_tools() {
            if let Undo::Manual(sentence) = tool.undo() {
                assert_eq!(tool.review(), Review::Always, "{}", tool.name());
                assert!(!sentence.trim().is_empty(), "{}", tool.name());
            }
        }
    }

    /// The everyday actions are chat tools of the general profile alone: no
    /// desk profile, and so no triggered run, is ever offered one.
    #[test]
    fn everyday_actions_always_need_a_person_and_stay_in_chat() {
        let names: Vec<&str> = all_tools()
            .iter()
            .filter(|t| t.groups().contains(&"everyday"))
            .map(|t| {
                assert_eq!(t.review(), Review::Always, "{}", t.name());
                assert_eq!(t.groups(), ["everyday"], "{}", t.name());
                for g in GRANTS {
                    assert_eq!(
                        g.groups.contains(&"everyday"),
                        g.profile_id == "agent.copilot"
                    );
                }
                for cap in t.caps_all() {
                    assert!(!matches!(*cap, "entity:manage" | "policy:manage"));
                }
                t.name()
            })
            .collect();
        assert_eq!(
            names,
            [
                "ar.issue_invoice",
                "payables.post_bill",
                "purchases.record_expense",
                "bank.categorize_line",
                "payments.apply_to_open_items",
                "party.update_details",
                "catalog.update_item",
            ]
        );
    }

    #[test]
    fn schemas_are_closed_objects_and_names_are_unique() {
        let mut names = std::collections::BTreeSet::new();
        for tool in all_tools() {
            assert!(names.insert(tool.name()), "duplicate {}", tool.name());
            let schema = tool.schema();
            assert_eq!(schema["type"], "object", "{}", tool.name());
            assert_eq!(schema["additionalProperties"], false, "{}", tool.name());
            assert!(
                tool.description().len() <= 240,
                "{} description too long",
                tool.name()
            );
            assert!(!tool.groups().is_empty());
        }
    }

    #[test]
    fn draft_payloads_are_canonical_and_pinned() {
        let n = AR_DRAFT_INVOICE
            .normalise(&invoice_args("2.00000000", "1000.5"))
            .unwrap();
        assert_eq!(n["kind"], "INVOICE");
        assert_eq!(n["currency"], "INR");
        assert_eq!(n["memo"], "consulting");
        assert_eq!(n["party_id"], "6f9619ff-8b86-d011-b42d-00c04fc964ff");
        assert_eq!(n["lines"][0]["quantity"], "2");
        assert_eq!(n["lines"][0]["unit_price"], "1000.5");
        // A normalised payload normalises to itself.
        assert_eq!(AR_DRAFT_INVOICE.normalise(&n).unwrap(), n);
        // The other side's pin is refused.
        let mut wrong = n.clone();
        wrong["kind"] = json!("BILL");
        assert!(AR_DRAFT_INVOICE.normalise(&wrong).is_err());
        let mut credit = n.clone();
        credit["kind"] = json!("CREDIT_NOTE");
        assert!(AR_DRAFT_INVOICE.normalise(&credit).is_err());
        assert_eq!(
            AP_DRAFT_BILL.normalise(&invoice_args("1", "5")).unwrap()["kind"],
            "BILL"
        );
    }

    #[test]
    fn draft_refuses_unsafe_or_out_of_scope_fields() {
        for (key, value) in [
            ("account_id", json!("6f9619ff-8b86-d011-b42d-00c04fc964ff")),
            ("series_id", json!("6f9619ff-8b86-d011-b42d-00c04fc964ff")),
            ("doc_discount_amount", json!("10")),
            ("source_channel", json!("WEB")),
        ] {
            let mut args = invoice_args("1", "5");
            args[key] = value;
            assert!(AR_DRAFT_INVOICE.normalise(&args).is_err(), "{key} accepted");
        }
        let mut line_key = invoice_args("1", "5");
        line_key["lines"][0]["account_id"] = json!("x");
        assert!(AR_DRAFT_INVOICE.normalise(&line_key).is_err());
        for (q, p) in [("0", "5"), ("1", "-1"), ("1.123456789", "1"), ("1", "abc")] {
            assert!(
                AR_DRAFT_INVOICE.normalise(&invoice_args(q, p)).is_err(),
                "{q}/{p}"
            );
        }
        let too_many = json!({
            "party_id": "6f9619ff-8b86-d011-b42d-00c04fc964ff",
            "currency": "INR",
            "lines": (0..21).map(|_| json!({"description": "x", "quantity": "1", "unit_price": "1"})).collect::<Vec<_>>()
        });
        assert!(AR_DRAFT_INVOICE.normalise(&too_many).is_err());
    }

    /// The tax fields a model may add to a line (requirement 3.8): an item id
    /// canonicalised to lower case, a reason trimmed to 1 to 500 characters (a
    /// blank one is the same as none), both kept through a second pass; an item
    /// that is not an id and a reason that is too long or hides control
    /// characters are refused.
    #[test]
    fn draft_lines_take_an_item_and_a_tax_reason_and_nothing_else_about_tax() {
        let mut args = invoice_args("1", "5");
        args["lines"][0]["catalog_item_id"] = json!("6F9619FF-8B86-D011-B42D-00C04FC964FF");
        args["lines"][0]["tax_reason"] = json!("  customer was quoted 5%  ");
        let n = AR_DRAFT_INVOICE.normalise(&args).unwrap();
        assert_eq!(
            n["lines"][0]["catalog_item_id"],
            "6f9619ff-8b86-d011-b42d-00c04fc964ff"
        );
        assert_eq!(n["lines"][0]["tax_reason"], "customer was quoted 5%");
        assert_eq!(AR_DRAFT_INVOICE.normalise(&n).unwrap(), n);
        assert_eq!(AP_DRAFT_BILL.normalise(&args).unwrap()["kind"], "BILL");

        let mut blank = args.clone();
        blank["lines"][0]["tax_reason"] = json!("   ");
        assert!(AR_DRAFT_INVOICE.normalise(&blank).unwrap()["lines"][0]
            .get("tax_reason")
            .is_none());

        for (key, value) in [
            ("catalog_item_id", json!("not-an-id")),
            ("catalog_item_id", json!(7)),
            ("tax_reason", json!("x".repeat(501))),
            ("tax_reason", json!("line one\nline two")),
            ("tax_reason", json!(5)),
            ("tax_choice", json!("NO_TAX")),
            ("place_of_supply", json!("27")),
            ("tax_date", json!("2026-11-20")),
        ] {
            let mut bad = args.clone();
            bad["lines"][0][key] = value;
            assert!(AR_DRAFT_INVOICE.normalise(&bad).is_err(), "{key} accepted");
        }
        let mut long_enough = args.clone();
        long_enough["lines"][0]["tax_reason"] = json!("x".repeat(500));
        assert!(AR_DRAFT_INVOICE.normalise(&long_enough).is_ok());

        let spec = AR_DRAFT_INVOICE.schema();
        let line = &spec["properties"]["lines"]["items"]["properties"];
        assert_eq!(line["tax_reason"]["maxLength"], 500);
        assert!(line.get("catalog_item_id").is_some());
        assert_eq!(
            AR_DRAFT_INVOICE.fact_keys(),
            ["party_known", "tax_override", "tax_item_chosen"]
        );
    }

    // Property 10: Overrides are a person's, with a reason (the model half; the
    // reason and the freeze are `documents::input_credit` and the database case
    // `tax_that_is_not_a_credit_becomes_cost`). Whatever a model sends, no draft
    // tool lets through a tax input that only a person may state.
    // Validates: Requirements 4.7, 5.4, 5.5, 8.7
    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        #[test]
        fn p10_a_model_can_never_state_a_persons_tax_input(
            key in prop::sample::select(vec![
                "tax_inputs", "itc_override", "reverse_charge", "catch_up_base",
                "certificate_number", "collection", "withholding", "tax_choice",
            ]),
            shape in 0usize..4,
            on_line in proptest::bool::ANY,
            reason in "[a-z ]{0,30}",
        ) {
            let value = match shape {
                0 => json!({"value": true, "reason": reason}),
                1 => json!({"outcome": "ELIGIBLE", "reason": reason}),
                2 => json!({"reverse_charge": {"value": true, "reason": reason}}),
                _ => json!(reason),
            };
            let mut args = invoice_args("1", "100");
            if on_line {
                args["lines"][0][key] = value;
            } else {
                args[key] = value;
            }
            for tool in [&AR_DRAFT_INVOICE, &AP_DRAFT_BILL] {
                prop_assert!(tool.normalise(&args).is_err(), "{} took {key}", tool.name());
            }
            // The one tax input a model may name is a bill's section, and only
            // its name survives.
            let mut named = invoice_args("1", "100");
            named["withholding_section"] = json!(" S1 ");
            prop_assert!(AR_DRAFT_INVOICE.normalise(&named).is_err());
            let bill = AP_DRAFT_BILL.normalise(&named).unwrap();
            prop_assert_eq!(&bill["withholding_section"], &json!("S1"));
            prop_assert_eq!(&AP_DRAFT_BILL.normalise(&bill).unwrap(), &bill);
            named["withholding_section"] = json!({"section": "S1", "catch_up_base": "5"});
            prop_assert!(AP_DRAFT_BILL.normalise(&named).is_err());
        }
    }

    #[test]
    fn dispute_payloads_are_canonical() {
        let n = AR_DISPUTE_ITEM
            .normalise(&json!({"open_item_id": "6F9619FF-8B86-D011-B42D-00C04FC964FF", "reason": " wrong qty "}))
            .unwrap();
        assert_eq!(n["reason"], "wrong qty");
        assert_eq!(AR_DISPUTE_ITEM.normalise(&n).unwrap(), n);
        assert!(AR_DISPUTE_ITEM
            .normalise(&json!({"open_item_id": "x", "reason": "r"}))
            .is_err());
        assert!(AR_DISPUTE_ITEM
            .normalise(
                &json!({"open_item_id": "6f9619ff-8b86-d011-b42d-00c04fc964ff", "reason": ""})
            )
            .is_err());
        assert!(
            AR_DISPUTE_ITEM.observe(&n).is_some(),
            "dispute must observe the item version"
        );
    }

    // Property 7: for every registered tool, normalisation is idempotent over
    // generated draft arguments (key order, decimal spelling and case vary).
    // Validates: Requirements 2.1, 2.3
    proptest! {
        #![proptest_config(ProptestConfig::with_cases(200))]

        #[test]
        fn draft_normalisation_is_a_fixed_point(
            q in 1u32..100_000,
            qz in 0usize..5,
            p in 0u32..1_000_000,
            pz in 0usize..5,
            lower in proptest::bool::ANY,
        ) {
            let qty = format!("{q}.{}", "0".repeat(qz + 1));
            let price = format!("{p}.{}", "0".repeat(pz + 1));
            let mut args = invoice_args(&qty, &price);
            if lower { args["currency"] = json!("Inr"); }
            for tool in [&AR_DRAFT_INVOICE, &AP_DRAFT_BILL] {
                let once = tool.normalise(&args).unwrap();
                let twice = tool.normalise(&once).unwrap();
                prop_assert_eq!(&once, &twice);
                prop_assert_eq!(once["lines"][0]["quantity"].as_str().unwrap(), q.to_string());
            }
        }
    }
}
