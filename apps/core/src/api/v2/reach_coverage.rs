//! Tripwire tests for the AI decision table (roadmap Phase 2b, PR-A).
//!
//! The table in `finance/copilot/reach/decisions.rs` must name every mounted
//! command exactly once, so a command added to the registry cannot become
//! reachable by a model without a deliberate decision. This module lives under
//! `api/v2` only because the generated `ops` module is private.

use std::collections::BTreeSet;

use super::{activity, autonomy, inbox, needs_you, ops, payroll, suite, tax};
use crate::finance::commands::authority;
use crate::finance::copilot::act_gate::{excluded_reason, is_floor_operation};
use crate::finance::copilot::reach::{decision_for, Decision, DECISIONS};

fn universe() -> BTreeSet<&'static str> {
    ops::OPS
        .iter()
        .chain(ops::INTERNAL.iter())
        .chain(suite::OPS.iter())
        .chain(suite::INTERNAL.iter())
        .chain(tax::OPS.iter())
        .chain(payroll::OPS.iter())
        .chain(activity::OPS.iter())
        .chain(needs_you::OPS.iter())
        .chain(autonomy::OPS.iter())
        .chain(inbox::OPS.iter())
        .copied()
        .collect()
}

#[test]
fn every_mounted_command_has_exactly_one_decision() {
    let universe = universe();
    let table: Vec<&str> = DECISIONS.iter().map(|r| r.op).collect();
    let distinct: BTreeSet<&str> = table.iter().copied().collect();
    assert_eq!(table.len(), distinct.len(), "duplicate rows in DECISIONS");
    let missing: Vec<&&str> = universe
        .iter()
        .filter(|o| !distinct.contains(**o))
        .collect();
    assert!(
        missing.is_empty(),
        "commands with no AI decision (add a row to reach/decisions.rs): {missing:?}"
    );
    let stale: Vec<&&str> = distinct
        .iter()
        .filter(|o| !universe.contains(**o))
        .collect();
    assert!(
        stale.is_empty(),
        "rows for commands that no longer exist: {stale:?}"
    );
}

#[test]
fn table_is_sorted_and_every_row_has_a_reason() {
    assert!(
        DECISIONS.windows(2).all(|w| w[0].op < w[1].op),
        "DECISIONS must be sorted by op with no duplicates"
    );
    for r in DECISIONS {
        assert!(!r.reason.trim().is_empty(), "{} has no reason", r.op);
        assert!(r.reason.len() <= 120, "{} reason is too long", r.op);
    }
}

#[test]
fn internal_ops_are_never_model_surface() {
    for op in ops::INTERNAL.iter().chain(suite::INTERNAL) {
        let d = decision_for(op).expect("row").decision;
        assert!(
            matches!(d, Decision::NotForModel | Decision::Exclude),
            "internal op {op} is {d:?}"
        );
    }
}

#[test]
fn excluded_and_floor_rules_agree_with_the_gate() {
    for r in DECISIONS {
        if excluded_reason(r.op).is_some() {
            assert!(
                matches!(r.decision, Decision::Exclude | Decision::NotForModel),
                "{} is excluded by the gate but is {:?} in the table",
                r.op,
                r.decision
            );
        }
        if is_floor_operation(r.op) {
            assert_eq!(r.decision, Decision::Floor, "{} must be FLOOR", r.op);
        }
        if r.decision == Decision::Floor {
            assert!(
                is_floor_operation(r.op),
                "{} is FLOOR in the table but the gate does not enforce the floor on it",
                r.op
            );
        }
    }
}

#[test]
fn only_the_reviewed_commands_are_offered() {
    let offered: BTreeSet<&str> = DECISIONS
        .iter()
        .filter(|r| r.decision.offered_today())
        .map(|r| r.op)
        .collect();
    let expected: BTreeSet<&str> = [
        "agent.memory.record",
        "banking.account.open",
        "banking.line.categorize",
        "commercial.catalog.classify",
        "commercial.catalog.upsert",
        "commercial.document.issue",
        "commercial.party.update",
        "payables.bill.post",
        "payments.unapplied.apply",
        "purchases.expense.record",
        "commercial.document.draft",
        "close.readiness.evaluate",
        "commercial.party.create",
        "expenses.claim.register",
        "expenses.claim.submit",
        "payables.bill.register",
        "payables.bill.submit",
        "payables.open_item.hold",
        "procurement.po.create",
        "procurement.po.submit",
        "procurement.requisition.create",
        "procurement.requisition.submit",
        "receivables.open_item.dispute",
        "receivables.open_item.promise",
        "recon.candidates.generate",
        "sales.order.create",
        "sales.order.invoice",
        "tax.return.prepare",
    ]
    .into_iter()
    .collect();
    assert_eq!(
        offered, expected,
        "the offered set changed: review the design first"
    );
}

/// Offered commands that are not financial and so carry no static capability.
/// Exactly one: a private note, held for a person on every call.
const NON_FINANCIAL_OFFERS: &[&str] = &["agent.memory.record"];

#[test]
fn the_non_financial_offer_list_is_exactly_the_memory_note() {
    assert_eq!(NON_FINANCIAL_OFFERS, &["agent.memory.record"]);
    let row = DECISIONS
        .iter()
        .find(|r| r.op == "agent.memory.record")
        .expect("row");
    assert_eq!(row.decision, Decision::Offer);
}

#[test]
fn offered_and_planned_ops_pass_the_authority_lints() {
    let mut violations = Vec::new();
    for r in DECISIONS {
        if !matches!(r.decision, Decision::Offer | Decision::Planned) {
            continue;
        }
        let Some(policy) = authority::policy_for(r.op) else {
            violations.push(format!(
                "{} is {:?} but has no authority policy",
                r.op, r.decision
            ));
            continue;
        };
        if policy
            .capabilities
            .iter()
            .any(|c| matches!(*c, "entity:manage" | "policy:manage"))
        {
            violations.push(format!("{} needs an administrative capability", r.op));
        }
        if policy.approval_bound {
            violations.push(format!(
                "{} verifies its own approval (approval-bound)",
                r.op
            ));
        }
        if r.decision == Decision::Offer
            && policy.capabilities.is_empty()
            && !NON_FINANCIAL_OFFERS.contains(&r.op)
        {
            violations.push(format!("{} is offered but has no static capability", r.op));
        }
    }
    assert!(
        violations.is_empty(),
        "these ops cannot be OFFER or PLANNED (make them ALWAYS or EXCLUDE in reach/decisions.rs): {violations:#?}"
    );
}

#[test]
fn decision_ops_never_use_a_name_that_signals_authority() {
    for r in DECISIONS {
        if !matches!(r.decision, Decision::Offer | Decision::Planned) {
            continue;
        }
        let name = r.op;
        let bad_suffix = [
            ".decide",
            ".decide_tolerance",
            ".approve",
            ".review",
            ".attest",
        ]
        .iter()
        .any(|s| name.ends_with(s));
        let bad_infix = [".policy.", ".secret", ".store"]
            .iter()
            .any(|s| name.contains(s));
        assert!(
            !bad_suffix && !bad_infix,
            "{name} looks like a decision, approval, policy or secret op and cannot be {:?}",
            r.decision
        );
    }
}

/// The catalog file records every decision so a change to the table shows up as
/// a reviewable diff. Regenerate with `LEDGERMIND_UPDATE_REACH_CATALOG=1`.
#[test]
fn catalog_matches_the_table() {
    let rendered: String = DECISIONS
        .iter()
        .map(|r| format!("{}\t{}\n", r.op, r.decision.as_str()))
        .collect();
    if std::env::var("LEDGERMIND_UPDATE_REACH_CATALOG").is_ok() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src/finance/copilot/reach/catalog.txt"
        );
        std::fs::write(path, &rendered).expect("write catalog");
        return;
    }
    let committed = include_str!("../../finance/copilot/reach/catalog.txt");
    assert_eq!(
        rendered, committed,
        "reach catalog is out of date; rerun with LEDGERMIND_UPDATE_REACH_CATALOG=1 and review the diff"
    );
}

/// The grant is task-local, so a domain service behind an offered command must
/// not move its write onto another task (the spawned task would run with no
/// grant). The decision table's OFFER rows are mapped to their service sources
/// here; a new OFFER without a mapped source fails this test until someone
/// adds it and confirms the scan.
#[test]
fn offered_services_never_spawn_tasks() {
    let sources: &[(&str, &str)] = &[
        (
            "commercial.document.draft",
            include_str!("../../finance/commercial/documents/service.rs"),
        ),
        (
            "receivables.open_item.dispute",
            include_str!("../../finance/receivables/service.rs"),
        ),
        (
            "agent.memory.record",
            include_str!("../../finance/copilot/grounding/memory.rs"),
        ),
        (
            "commercial.party.create",
            include_str!("../../finance/commercial/master_data/service.rs"),
        ),
        (
            "commercial.party.create",
            include_str!("../../finance/commercial/master_data/parties.rs"),
        ),
        (
            "banking.account.open",
            include_str!("../../finance/banking/service.rs"),
        ),
        (
            "banking.account.open",
            include_str!("../../finance/banking/accounts.rs"),
        ),
        (
            "sales.order.create",
            include_str!("../../finance/sales/service.rs"),
        ),
        (
            "sales.order.create",
            include_str!("../../finance/sales/orders.rs"),
        ),
        (
            "sales.order.create",
            include_str!("../../finance/sales/rows.rs"),
        ),
        (
            "sales.order.create",
            include_str!("../../finance/sales/digest.rs"),
        ),
        (
            "procurement.requisition.create",
            include_str!("../../finance/procurement/service.rs"),
        ),
        (
            "procurement.requisition.create",
            include_str!("../../finance/procurement/requisitions.rs"),
        ),
        (
            "procurement.requisition.create",
            include_str!("../../finance/procurement/rows.rs"),
        ),
        (
            "procurement.po.create",
            include_str!("../../finance/procurement/service.rs"),
        ),
        (
            "procurement.po.create",
            include_str!("../../finance/procurement/orders.rs"),
        ),
        (
            "procurement.po.create",
            include_str!("../../finance/procurement/rows.rs"),
        ),
        (
            "expenses.claim.register",
            include_str!("../../finance/expenses/service.rs"),
        ),
        (
            "expenses.claim.register",
            include_str!("../../finance/expenses/claims.rs"),
        ),
        (
            "payables.bill.register",
            include_str!("../../finance/payables/service.rs"),
        ),
        (
            "payables.bill.register",
            include_str!("../../finance/payables/bills.rs"),
        ),
        (
            "payables.bill.submit",
            include_str!("../../finance/payables/service.rs"),
        ),
        (
            "payables.bill.submit",
            include_str!("../../finance/payables/bills.rs"),
        ),
        (
            "expenses.claim.submit",
            include_str!("../../finance/expenses/service.rs"),
        ),
        (
            "expenses.claim.submit",
            include_str!("../../finance/expenses/claims.rs"),
        ),
        (
            "receivables.open_item.promise",
            include_str!("../../finance/receivables/service.rs"),
        ),
        (
            "receivables.open_item.promise",
            include_str!("../../finance/receivables/lifecycle.rs"),
        ),
        (
            "procurement.po.submit",
            include_str!("../../finance/procurement/service.rs"),
        ),
        (
            "procurement.po.submit",
            include_str!("../../finance/procurement/orders.rs"),
        ),
        (
            "procurement.po.submit",
            include_str!("../../finance/procurement/rows.rs"),
        ),
        (
            "procurement.requisition.submit",
            include_str!("../../finance/procurement/service.rs"),
        ),
        (
            "procurement.requisition.submit",
            include_str!("../../finance/procurement/requisitions.rs"),
        ),
        (
            "procurement.requisition.submit",
            include_str!("../../finance/procurement/rows.rs"),
        ),
        (
            "sales.order.invoice",
            include_str!("../../finance/sales/service.rs"),
        ),
        (
            "sales.order.invoice",
            include_str!("../../finance/sales/invoicing.rs"),
        ),
        (
            "sales.order.invoice",
            include_str!("../../finance/sales/orders.rs"),
        ),
        (
            "sales.order.invoice",
            include_str!("../../finance/sales/rows.rs"),
        ),
        (
            "sales.order.invoice",
            include_str!("../../finance/sales/digest.rs"),
        ),
        (
            "sales.order.invoice",
            include_str!("../../finance/commercial/documents/drafts.rs"),
        ),
        (
            "recon.candidates.generate",
            include_str!("../../finance/reconciliation/service/api.rs"),
        ),
        (
            "recon.candidates.generate",
            include_str!("../../finance/reconciliation/service/matches.rs"),
        ),
        (
            "recon.candidates.generate",
            include_str!("../../finance/reconciliation/service/sessions.rs"),
        ),
        (
            "recon.candidates.generate",
            include_str!("../../finance/reconciliation/service/rows.rs"),
        ),
        (
            "recon.candidates.generate",
            include_str!("../../finance/reconciliation/service/subjects.rs"),
        ),
        (
            "recon.candidates.generate",
            include_str!("../../finance/reconciliation/engine/generate.rs"),
        ),
        (
            "close.readiness.evaluate",
            include_str!("../../finance/close/service.rs"),
        ),
        (
            "close.readiness.evaluate",
            include_str!("../../finance/close/runs.rs"),
        ),
        (
            "close.readiness.evaluate",
            include_str!("../../finance/close/readiness.rs"),
        ),
        (
            "close.readiness.evaluate",
            include_str!("../../finance/close/checks.rs"),
        ),
        (
            "close.readiness.evaluate",
            include_str!("../../finance/close/rows.rs"),
        ),
        (
            "payables.open_item.hold",
            include_str!("../../finance/payables/service.rs"),
        ),
        (
            "payables.open_item.hold",
            include_str!("../../finance/payables/lifecycle.rs"),
        ),
        (
            "payables.open_item.hold",
            include_str!("../../finance/payables/rows.rs"),
        ),
        (
            "payables.open_item.hold",
            include_str!("../../finance/workflow/workitem.rs"),
        ),
        (
            "commercial.document.issue",
            include_str!("../../finance/commercial/documents/service.rs"),
        ),
        (
            "commercial.document.issue",
            include_str!("../../finance/commercial/documents/issue.rs"),
        ),
        (
            "commercial.document.issue",
            include_str!("../../finance/commercial/documents/issue_tax.rs"),
        ),
        (
            "commercial.document.issue",
            include_str!("../../finance/commercial/documents/posting.rs"),
        ),
        (
            "commercial.document.issue",
            include_str!("../../finance/commercial/documents/rows.rs"),
        ),
        (
            "payables.bill.post",
            include_str!("../../finance/payables/service.rs"),
        ),
        (
            "payables.bill.post",
            include_str!("../../finance/payables/bills.rs"),
        ),
        (
            "payables.bill.post",
            include_str!("../../finance/payables/materialize.rs"),
        ),
        (
            "payables.bill.post",
            include_str!("../../finance/commercial/documents/issue.rs"),
        ),
        (
            "purchases.expense.record",
            include_str!("../../finance/quick_entry.rs"),
        ),
        (
            "banking.line.categorize",
            include_str!("../../finance/quick_entry.rs"),
        ),
        (
            "banking.line.categorize",
            include_str!("../../finance/payment_runs/confirm.rs"),
        ),
        (
            "banking.line.categorize",
            include_str!("../../finance/reconciliation/service/categorized.rs"),
        ),
        (
            "banking.line.categorize",
            include_str!("../../finance/reconciliation/service/sessions.rs"),
        ),
        (
            "banking.line.categorize",
            include_str!("../../finance/reconciliation/service/rows.rs"),
        ),
        (
            "payments.unapplied.apply",
            include_str!("../../finance/settlements/service.rs"),
        ),
        (
            "payments.unapplied.apply",
            include_str!("../../finance/settlements/payments.rs"),
        ),
        (
            "payments.unapplied.apply",
            include_str!("../../finance/receivables/allocations.rs"),
        ),
        (
            "payments.unapplied.apply",
            include_str!("../../finance/payables/allocations.rs"),
        ),
        (
            "commercial.party.update",
            include_str!("../../finance/commercial/master_data/service.rs"),
        ),
        (
            "commercial.party.update",
            include_str!("../../finance/commercial/master_data/parties.rs"),
        ),
        (
            "commercial.catalog.upsert",
            include_str!("../../finance/commercial/master_data/service.rs"),
        ),
        (
            "commercial.catalog.upsert",
            include_str!("../../finance/commercial/master_data/catalog.rs"),
        ),
        (
            "commercial.catalog.classify",
            include_str!("../../finance/commercial/master_data/service.rs"),
        ),
        (
            "commercial.catalog.classify",
            include_str!("../../finance/commercial/master_data/classification.rs"),
        ),
        (
            "tax.return.prepare",
            include_str!("../../tax/returns/prepare.rs"),
        ),
        (
            "tax.return.prepare",
            include_str!("../../tax/returns/books.rs"),
        ),
        (
            "tax.return.prepare",
            include_str!("../../tax/returns/statement.rs"),
        ),
    ];
    for r in DECISIONS.iter().filter(|r| r.decision == Decision::Offer) {
        // One op may name several source files (a service and the module it calls).
        let files: Vec<&str> = sources
            .iter()
            .filter(|(op, _)| *op == r.op)
            .map(|(_, src)| *src)
            .collect();
        assert!(
            !files.is_empty(),
            "{} is OFFER but has no service source registered in offered_services_never_spawn_tasks",
            r.op
        );
        for src in files {
            for banned in ["tokio::spawn", "spawn_blocking", "JoinSet", "block_on("] {
                assert!(
                    !src.contains(banned),
                    "the service behind {} uses {banned}; the act grant is task-local and would be lost",
                    r.op
                );
            }
        }
    }
}

/// The commands India tax depth adds (`.kiro/specs/india-tax-depth/`).
const PHASE_5D_COMMANDS: &[&str] = &[
    "commercial.catalog.classify",
    "commercial.uom.set_gst_uqc",
    "tax.registration.save_details",
    "tax.registration.set_scheme",
    "tax.withholding.party_profile.save",
];

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig::with_cases(256))]

    /// Property 25: Reach coverage and governance. Every command this spec adds
    /// has exactly one decision row; the configuration ones are `Exclude` and no
    /// tool runs them; classifying is reachable only through `items.classify`,
    /// only from an Act run of a profile with the `items` group, and always
    /// needs a person; and no registered copilot tool, which REST and MCP can
    /// call, names one of them.
    /// Validates: Requirements 3.5, 14.1, 14.2, 14.3.
    #[test]
    fn p25_every_new_command_is_decided_once_and_governed(
        op in proptest::sample::select(PHASE_5D_COMMANDS.to_vec()),
        grant in proptest::sample::select(
            crate::finance::copilot::reach::grants::GRANTS.to_vec()
        ),
        act in proptest::bool::ANY,
    ) {
        use crate::copilot::conversations::types::RunMode;
        use crate::finance::copilot::reach::gate::{check, ReachBinding};
        use crate::finance::copilot::reach::registry::{all_tools, review_for_op};
        use crate::finance::copilot::reach::tool::Review;

        let rows: Vec<_> = DECISIONS.iter().filter(|r| r.op == op).collect();
        proptest::prop_assert_eq!(rows.len(), 1, "{} has {} rows", op, rows.len());
        let tools: Vec<_> = all_tools().iter().filter(|t| t.op() == op).collect();
        if op == "commercial.catalog.classify" {
            proptest::prop_assert_eq!(rows[0].decision, Decision::Offer);
            proptest::prop_assert_eq!(tools.len(), 1);
            proptest::prop_assert_eq!(tools[0].name(), "items.classify");
            proptest::prop_assert_eq!(review_for_op(op), Review::Always);
            let mode = if act { RunMode::Act } else { RunMode::Ask };
            let offered = ReachBinding::from_run(Some(grant.profile_id), mode)
                .is_some_and(|b| check(&b, *tools[0]).is_ok());
            proptest::prop_assert_eq!(offered, act && grant.groups.contains(&"items"));
        } else {
            proptest::prop_assert_eq!(rows[0].decision, Decision::Exclude);
            proptest::prop_assert!(tools.is_empty(), "a tool runs {}", op);
        }
        for spec in crate::copilot::tools::tool_specs() {
            proptest::prop_assert!(spec.name != op && spec.name != "items.classify");
        }
    }
}

/// The commands GST returns add (`.kiro/specs/india-gst-returns/`), with the
/// decision and the capability of each.
const GST_RETURN_COMMANDS: &[(&str, Decision, &str)] = &[
    (
        "tax.filing.preferences.save",
        Decision::Exclude,
        "entity:manage",
    ),
    ("tax.return.prepare", Decision::Offer, "report:export"),
    ("tax.return.review", Decision::Exclude, "entity:manage"),
    ("tax.gst.gstr2b.import", Decision::Always, "entity:manage"),
    ("tax.return.mark_filed", Decision::Floor, "entity:manage"),
    ("tax.return.settle", Decision::Exclude, "journal:post"),
    (
        "tax.registration.set_default",
        Decision::Exclude,
        "entity:manage",
    ),
    (
        "tax.registration.assign_series",
        Decision::Exclude,
        "entity:manage",
    ),
    (
        "tax.return.settlement.reverse",
        Decision::Exclude,
        "journal:post",
    ),
];

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig::with_cases(256))]

    /// Property 19: Every new command is covered and gated. Each has one
    /// authority row and one reach decision; the only one a tool runs is the
    /// preparation, whose tool only the return operator's profile holds; and
    /// only marking a return filed is a floor operation. (That each refuses a caller
    /// without `tax:write`, and a settlement one who holds only one of its two
    /// capabilities, is proven on the database.)
    /// Validates: Requirements 7.2, 8.6, 12.1, 12.2.
    #[test]
    fn p19_every_return_command_is_covered_and_gated(
        (op, decision, capability) in proptest::sample::select(GST_RETURN_COMMANDS.to_vec()),
    ) {
        use crate::finance::commands::authority::policy_for;
        use crate::finance::copilot::act_gate::is_floor_operation;
        use crate::finance::copilot::reach::registry::all_tools;

        let rows: Vec<_> = DECISIONS.iter().filter(|r| r.op == op).collect();
        proptest::prop_assert_eq!(rows.len(), 1, "{} has {} rows", op, rows.len());
        proptest::prop_assert_eq!(rows[0].decision, decision);
        let policy = policy_for(op).expect("an authority row");
        proptest::prop_assert_eq!(policy.capabilities.to_vec(), vec![capability]);
        proptest::prop_assert!(super::tax::OPS.contains(&op), "{} is not mounted", op);
        let tools: Vec<_> = all_tools().iter().filter(|t| t.op() == op).collect();
        proptest::prop_assert_eq!(tools.len(), usize::from(decision == Decision::Offer));
        for tool in tools {
            for grant in crate::finance::copilot::reach::grants::GRANTS {
                let holds = tool.groups().iter().any(|g| grant.groups.contains(g));
                proptest::prop_assert_eq!(holds, grant.profile_id == "agent.tax_preparer");
            }
        }
        proptest::prop_assert_eq!(is_floor_operation(op), decision == Decision::Floor);
        for spec in crate::copilot::tools::tool_specs() {
            proptest::prop_assert!(spec.name != op);
        }
    }
}
