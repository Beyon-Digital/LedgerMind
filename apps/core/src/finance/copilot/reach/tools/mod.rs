//! The reach tools (spec `design-2b.md` section 8): chat-only, non-posting, no
//! money movement. Each needs a person's click under both shipped presets; ALLOW
//! only matters for a policy set the owner writes, except `memory.remember`,
//! which is `Review::Always` and so always needs a person.

pub mod common;
pub mod dispute;
pub mod draft;
pub mod memory_remember;

pub use dispute::AR_DISPUTE_ITEM;
pub use draft::{AP_DRAFT_BILL, AR_DRAFT_INVOICE};
pub use memory_remember::MEMORY_REMEMBER;

#[cfg(test)]
mod tests {
    use super::super::gate::{check, ReachBinding};
    use super::super::grants::GRANTS;
    use super::super::registry::all_tools;
    use super::super::tool::{ReachTool, Undo};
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
