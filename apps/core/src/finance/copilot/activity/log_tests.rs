//! Unit proofs for the AI activity log: Property 20 (ungated tools listed, the
//! pure half; the catalogue half is in `copilot/tools.rs`), the outcome
//! classifier, and the wire codes. The database properties (18 and 19) are in
//! `tests/ai_first_surface_db.rs`.

use chrono::{Duration, TimeZone, Utc};
use proptest::prelude::*;
use uuid::Uuid;

use super::{
    classify_approval, classify_decision, tool_read_scope, tool_visible, tool_words,
    ungated_tool_list, ApprovalFacts, Outcome, Position, RANK_APPROVAL, RANK_DECISION, RANK_TOOL,
};
use crate::copilot::tools::{tool_specs, UNGATED_MUTATION_TOOLS};
use crate::finance::authorization::{
    Principal, RequestChannel, ResolvedExecutionContext, ResolvedRoute,
};
use crate::finance::copilot::act_gate;

fn context(scopes: &[&str]) -> ResolvedExecutionContext {
    ResolvedExecutionContext::new(
        Principal::User(Uuid::from_u128(1)),
        Uuid::from_u128(1),
        Uuid::from_u128(2),
        Uuid::from_u128(3),
        Uuid::from_u128(4),
        "COMPANY_OWNER".to_string(),
        scopes.iter().map(|s| s.to_string()).collect(),
        Vec::new(),
        None,
        ResolvedRoute::PoolSchema("tenant_x".into()),
        None,
        None,
        1,
        RequestChannel::Rest,
    )
}

const SCOPES: &[&str] = &[
    "ledger:read",
    "ledger:write",
    "tax:read",
    "tax:write",
    "media:read",
    "media:write",
    "copilot:write",
];

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 256,
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    /// Property 20: ungated tools listed. For generated audit rows (the name of
    /// any tool in the catalogue, or any other string) and generated members,
    /// a row appears as "changed without review" exactly when it names a tool in
    /// `UNGATED_MUTATION_TOOLS` and the member holds that tool's read scope; the
    /// read scope is the read side of the scope the tool is invoked with.
    /// Validates: Requirements 6.6.
    #[test]
    fn p20_ungated_tool_rows_are_listed_to_members_with_the_tools_scope(
        pick in 0usize..64,
        stray in "[a-z_]{0,20}",
        use_stray in any::<bool>(),
        held in prop::collection::vec(0usize..SCOPES.len(), 0..=SCOPES.len()),
    ) {
        let specs = tool_specs();
        let name: String = if use_stray {
            stray
        } else {
            specs[pick % specs.len()].name.to_string()
        };
        let scopes: Vec<&str> = held.iter().map(|i| SCOPES[*i]).collect();
        let ctx = context(&scopes);
        let listed = UNGATED_MUTATION_TOOLS.contains(&name.as_str());
        let expected = listed
            && crate::copilot::tools::required_scope(&name).is_some_and(|required| {
                let domain = required.split(':').next().unwrap_or(required);
                scopes.contains(&format!("{domain}:read").as_str())
            });
        prop_assert_eq!(tool_visible(&ctx, &name), expected, "{}", name);
    }
}

/// Every ungated tool has a read scope the log can check, and words of its own.
#[test]
fn every_ungated_tool_has_a_read_scope_and_words() {
    for tool in UNGATED_MUTATION_TOOLS {
        let scope = tool_read_scope(tool).unwrap_or_else(|| panic!("{tool} has no scope"));
        assert!(scope.ends_with(":read"), "{tool}: {scope}");
        let words = tool_words(tool);
        assert!(!words.is_empty() && !words.contains('_'), "{tool}: {words}");
    }
    assert_eq!(
        tool_read_scope("create_tax_code").as_deref(),
        Some("tax:read")
    );
    assert_eq!(
        tool_read_scope("delete_media").as_deref(),
        Some("media:read")
    );
    assert_eq!(tool_read_scope("not_a_tool"), None);
}

#[test]
fn outcome_codes_round_trip_and_are_distinct() {
    let mut seen = std::collections::BTreeSet::new();
    for outcome in Outcome::ALL {
        assert_eq!(Outcome::parse(outcome.code()), Some(outcome));
        assert!(seen.insert(outcome.code()), "{}", outcome.code());
    }
    assert_eq!(seen.len(), 12);
    assert_eq!(Outcome::parse("done"), None);
    assert_eq!(classify_decision("DENY"), Outcome::Refused);
    assert_eq!(classify_decision("ALLOW"), Outcome::StoppedBeforeReview);
    assert_eq!(
        classify_decision("REQUIRE_APPROVAL"),
        Outcome::StoppedBeforeReview
    );
}

/// The classifier over every combination of the rows it reads.
#[test]
fn an_approval_ends_in_exactly_the_outcome_its_rows_say() {
    let now = Utc.with_ymd_and_hms(2026, 11, 20, 12, 0, 0).unwrap();
    for state in ["REQUESTED", "APPROVED", "REJECTED", "EXPIRED", "REVOKED"] {
        for lapsed in [false, true] {
            for receipt in [None, Some("SUCCEEDED"), Some("FAILED"), Some("DENIED")] {
                for policy in [false, true] {
                    for eligible in [false, true] {
                        for reason in [None, Some("revoked"), Some(act_gate::NOT_COMMITTED_REASON)]
                        {
                            let got = classify_approval(&ApprovalFacts {
                                state,
                                expires_at: if lapsed {
                                    now - Duration::seconds(1)
                                } else {
                                    now + Duration::seconds(1)
                                },
                                now,
                                receipt_state: receipt,
                                decided_by_policy: policy,
                                eligible,
                                decision_reason: reason,
                            });
                            let want = match (state, receipt, policy) {
                                ("REQUESTED", _, _) if lapsed => Outcome::Expired,
                                ("REQUESTED", _, _) => Outcome::Held,
                                ("REVOKED", _, _)
                                    if reason == Some(act_gate::NOT_COMMITTED_REASON) =>
                                {
                                    Outcome::Failed
                                }
                                ("EXPIRED" | "REVOKED", _, _) => Outcome::Expired,
                                ("REJECTED", _, _) => Outcome::Rejected,
                                ("APPROVED", _, _) if eligible => Outcome::DoneOnItsOwn,
                                ("APPROVED", Some("SUCCEEDED"), _) => Outcome::Approved,
                                ("APPROVED", Some(_), _) => Outcome::Failed,
                                ("APPROVED", None, true) => Outcome::Failed,
                                ("APPROVED", None, false) => Outcome::ApprovedNotRun,
                                _ => unreachable!("{state}"),
                            };
                            assert_eq!(
                            got, want,
                            "{state} lapsed={lapsed} receipt={receipt:?} policy={policy} eligible={eligible} reason={reason:?}"
                        );
                        }
                    }
                }
            }
        }
    }
    // The instant an approval expires it reads expired, not held.
    let at_expiry = ApprovalFacts {
        state: "REQUESTED",
        expires_at: now,
        now,
        receipt_state: None,
        decided_by_policy: false,
        eligible: false,
        decision_reason: None,
    };
    assert_eq!(classify_approval(&at_expiry), Outcome::Expired);
}

/// Entries merge newest first, then by kind (approval, decision, tool), then by
/// key descending; a cursor is that position and nothing else.
#[test]
fn a_position_orders_newest_first_then_kind_then_key_descending() {
    let t = Utc.with_ymd_and_hms(2026, 11, 20, 12, 0, 0).unwrap();
    let low = Uuid::from_u128(1);
    let high = Uuid::from_u128(2);
    let mut order = vec![
        Position::of(t, RANK_TOOL, high),
        Position::of(t - Duration::seconds(1), RANK_APPROVAL, high),
        Position::of(t, RANK_APPROVAL, low),
        Position::of(t, RANK_APPROVAL, high),
        Position::of(t, RANK_DECISION, low),
    ];
    order.sort_by_key(Position::order);
    assert_eq!(
        order,
        vec![
            Position::of(t, RANK_APPROVAL, high),
            Position::of(t, RANK_APPROVAL, low),
            Position::of(t, RANK_DECISION, low),
            Position::of(t, RANK_TOOL, high),
            Position::of(t - Duration::seconds(1), RANK_APPROVAL, high),
        ]
    );
    for p in &order {
        assert_eq!(Position::parse(&p.encode()), Some(*p));
    }
    for bad in [
        "",
        "x",
        "1|2",
        "1|9|00000000-0000-0000-0000-000000000000",
        "%%%",
    ] {
        assert_eq!(Position::parse(bad), None, "{bad}");
    }
}

/// The partial index of migration 000170 holds exactly the ungated tools, and
/// the read writes the same list: a tool added to `UNGATED_MUTATION_TOOLS`
/// without a migration that replaces the index would make the read scan the
/// whole audit table.
#[test]
fn the_audit_index_lists_exactly_the_ungated_tools() {
    let migration = include_str!(
        "../../../../migrations/tenant_template/src/m20261120_000170_ai_activity_indexes.sql"
    );
    let start = migration
        .find("operation_ref IN (")
        .expect("the index names its tools")
        + "operation_ref IN (".len();
    let end = start + migration[start..].find(')').unwrap();
    let in_index: Vec<&str> = migration[start..end]
        .split(',')
        .map(|name| name.trim().trim_matches('\''))
        .collect();
    assert_eq!(in_index, UNGATED_MUTATION_TOOLS);
    for tool in UNGATED_MUTATION_TOOLS {
        assert!(
            tool.chars().all(|c| c.is_ascii_lowercase() || c == '_'),
            "{tool} is spliced into SQL as a literal"
        );
    }
    assert_eq!(
        ungated_tool_list(),
        "'create_tax_code', 'deactivate_tax_code', 'enable_tax_pack', 'delete_media'"
    );
}
