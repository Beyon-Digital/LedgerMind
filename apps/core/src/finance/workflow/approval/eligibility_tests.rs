use proptest::prelude::*;
use serde_json::{json, Value};
use uuid::Uuid;

use super::approval::*;
use super::types::*;
use crate::finance::authorization::roles::capabilities_for;
use crate::finance::authorization::{
    Principal, RequestChannel, ResolvedExecutionContext, ResolvedRoute,
};

const ROLES: [&str; 3] = ["COMPANY_OWNER", "FINANCE_MANAGER", "DATA_ENTRY"];
const SCOPES: [&str; 4] = [
    "ledger:read",
    "ledger:write",
    "invoice:approve",
    "tax:write",
];

fn scopes_of(mask: u8) -> Vec<String> {
    SCOPES
        .iter()
        .enumerate()
        .filter(|(i, _)| mask & (1 << i) != 0)
        .map(|(_, s)| (*s).to_string())
        .collect()
}

fn context(
    principal: Principal,
    membership: Uuid,
    role: &str,
    scopes: Vec<String>,
) -> ResolvedExecutionContext {
    let capabilities = capabilities_for(role, &scopes);
    ResolvedExecutionContext::new(
        principal,
        Uuid::from_u128(1),
        Uuid::from_u128(2),
        Uuid::from_u128(3),
        membership,
        role.to_string(),
        scopes,
        capabilities,
        None,
        ResolvedRoute::PoolSchema("tenant_x".into()),
        None,
        None,
        1,
        RequestChannel::Rest,
    )
}

fn approval(spec: Value, requester: Option<Uuid>) -> ApprovalRow {
    ApprovalRow {
        approval_id: Uuid::from_u128(10),
        entity_id: Uuid::from_u128(2),
        book_id: None,
        request_nonce: 1,
        operation: "journal.post".into(),
        contract_version: 1,
        bound_digest: "d".into(),
        source_kind: None,
        source_id: None,
        source_version: None,
        amount: None,
        currency: None,
        beneficiary_id: None,
        beneficiary_revision: None,
        policy_versions: json!({}),
        approver_spec: spec,
        expires_at: None,
        impact_preview: json!({}),
        requester: requester
            .map(|id| json!({"kind": "USER", "id": id.to_string()}))
            .unwrap_or(Value::Null),
        requester_membership_id: None,
        requester_auth_version: None,
        request_channel: None,
        proposal_ref: None,
        state: ApprovalState::Requested,
        decided_at: None,
        decision_reason: None,
        consumed_command_id: None,
        work_item_id: None,
        evidence_id: None,
        created_at: None,
        updated_at: None,
        row_version: 1,
    }
}

#[derive(Debug, Clone)]
struct Case {
    kind: u8,
    capability: &'static str,
    listed: Vec<usize>,
    sod: bool,
    quorum: i64,
    requester_is_caller: bool,
    requester_other: bool,
    caller_is_user: bool,
    caller_role: usize,
    caller_scopes: u8,
    members: Vec<(usize, u8, bool, bool)>,
    waiver: bool,
}

fn case() -> impl Strategy<Value = Case> {
    (
        (
            0u8..5,
            prop_oneof![
                Just("invoice:approve"),
                Just("journal:adjust"),
                Just("bill:approve"),
                Just("no:such")
            ],
            prop::collection::vec(0usize..6, 0..4),
            any::<bool>(),
            1i64..4,
            any::<bool>(),
            any::<bool>(),
        ),
        (
            any::<bool>(),
            0usize..3,
            0u8..16,
            prop::collection::vec((0usize..3, 0u8..16, any::<bool>(), any::<bool>()), 0..5),
            any::<bool>(),
        ),
    )
        .prop_map(
            |(
                (kind, capability, listed, sod, quorum, requester_is_caller, requester_other),
                (caller_is_user, caller_role, caller_scopes, members, waiver),
            )| Case {
                kind,
                capability,
                listed,
                sod,
                quorum,
                requester_is_caller,
                requester_other,
                caller_is_user,
                caller_role,
                caller_scopes,
                members,
                waiver,
            },
        )
}

/// The membership id the caller holds, and the ones the spec may list.
fn membership(i: usize) -> Uuid {
    Uuid::from_u128(100 + i as u128)
}

// Property 5: eligibility agreement. For generated approvals, approver specs,
// members and callers, `eligibility` is `Eligible` exactly when the decision
// command's eligibility rule admits the caller, `SodBlocked` exactly when it
// refuses a requester deciding their own request without the sole-approver
// waiver, and `NotEligible` otherwise. The oracle below restates the contract
// (approval-binding.md, "Sole-approver waiver") with no call into
// `eligibility`, `sod_verdict` or `eligible_user_ids`.
// Validates: Requirements 2.2
proptest! {
    #![proptest_config(ProptestConfig { cases: 512, failure_persistence: None, ..ProptestConfig::default() })]
    #[test]
    fn p5_eligibility_agrees_with_the_decision_rule(c in case()) {
        let caller_user = Uuid::from_u128(7);
        let caller_membership = membership(0);
        let principal = if c.caller_is_user {
            Principal::User(caller_user)
        } else {
            Principal::ServicePrincipal(caller_user)
        };
        let role = ROLES[c.caller_role];
        let ctx = context(principal, caller_membership, role, scopes_of(c.caller_scopes));
        let spec = match c.kind {
            0 => json!({"kind": "memberships", "membership_ids": c.listed.iter().map(|i| membership(*i).to_string()).collect::<Vec<_>>()}),
            1 => json!({"kind": "capability", "capability": c.capability}),
            2 => json!({"kind": "any_member"}),
            3 => json!({"kind": "something_unknown"}),
            _ => json!({}),
        };
        let mut spec = spec;
        if c.sod {
            spec["sod"] = json!("requester_neq_approver");
        }
        spec["quorum"] = json!(c.quorum);
        let requester = if c.requester_is_caller {
            Some(caller_user)
        } else if c.requester_other {
            Some(Uuid::from_u128(8))
        } else {
            None
        };
        let row = approval(spec.clone(), requester);
        let members: Vec<EntityMember> = c
            .members
            .iter()
            .enumerate()
            .map(|(i, (role, scopes, is_user, caller))| EntityMember {
                membership_id: membership(i),
                user_id: is_user.then(|| if *caller { caller_user } else { Uuid::from_u128(200 + i as u128) }),
                access: crate::finance::authorization::roles::Source::BuiltIn(ROLES[*role].to_string()),
                granted_scopes: scopes_of(*scopes),
            })
            .collect();

        // The oracle.
        let admits = |m_membership: Uuid, m_role: &str, m_scopes: &[String]| match c.kind {
            0 => c.listed.iter().any(|i| membership(*i) == m_membership),
            1 => capabilities_for(m_role, m_scopes).iter().any(|cap| cap == c.capability),
            // No `kind` at all means any member, as the decision command reads it.
            2 | 4 => true,
            _ => false,
        };
        let expected = if !admits(caller_membership, role, &scopes_of(c.caller_scopes)) {
            Eligibility::NotEligible
        } else if !c.sod || requester != Some(caller_user) {
            Eligibility::Eligible { waiver: None }
        } else if !c.waiver || !c.caller_is_user || c.quorum > 1 {
            Eligibility::SodBlocked
        } else {
            let mut users: Vec<Uuid> = members
                .iter()
                .filter(|m| admits(m.membership_id, m.access.role(), &m.granted_scopes))
                .filter_map(|m| m.user_id)
                .collect();
            users.sort_unstable();
            users.dedup();
            if users == vec![caller_user] {
                Eligibility::Eligible {
                    waiver: Some(json!({
                        "rule": "requester_neq_approver",
                        "reason": "sole_eligible_approver",
                        "eligible_count": 1,
                    })),
                }
            } else {
                Eligibility::SodBlocked
            }
        };
        prop_assert_eq!(eligibility_with(&ctx, &row, &members, c.waiver), expected);
    }
}

/// Only the waiver reads the member list: every other answer is the same with
/// no members at all.
#[test]
fn members_matter_only_to_the_waiver() {
    let caller = Uuid::from_u128(7);
    let ctx = context(
        Principal::User(caller),
        membership(0),
        "COMPANY_OWNER",
        scopes_of(0b1111),
    );
    let spec = json!({"kind": "any_member", "sod": "requester_neq_approver", "quorum": 1});
    let own = approval(spec.clone(), Some(caller));
    let someone_elses = approval(spec, Some(Uuid::from_u128(8)));
    assert!(waiver_needs_members_with(&ctx, &own, true));
    assert!(!waiver_needs_members_with(&ctx, &own, false));
    assert!(!waiver_needs_members_with(&ctx, &someone_elses, true));
    assert_eq!(
        eligibility_with(&ctx, &someone_elses, &[], true),
        Eligibility::Eligible { waiver: None }
    );
    assert_eq!(
        eligibility_with(&ctx, &own, &[], true),
        Eligibility::SodBlocked,
        "no member list means the waiver cannot be proven"
    );
}

/// Whatever a caller writes, they cannot approve their own request, except in a
/// workspace where nobody else could.
#[test]
fn a_caller_cannot_let_themselves_approve() {
    let caller = Uuid::from_u128(7);
    let ctx = context(
        Principal::User(caller),
        membership(0),
        "COMPANY_OWNER",
        scopes_of(0b1111),
    );
    let member = |i: usize, user: Uuid| EntityMember {
        membership_id: membership(i),
        user_id: Some(user),
        access: crate::finance::authorization::roles::Source::BuiltIn("COMPANY_OWNER".to_string()),
        granted_scopes: scopes_of(0b1111),
    };
    let alone = [member(0, caller)];
    let with_another = [member(0, caller), member(1, Uuid::from_u128(8))];
    let only_me = json!({
        "kind": "memberships",
        "membership_ids": [membership(0).to_string()],
        "sole_approver_waiver": true,
    });
    for asked in [
        json!({}),
        Value::Null,
        json!({"kind": "any_member", "quorum": 1, "sod": "none", "decider": "policy"}),
        only_me.clone(),
        json!({"kind": "capability", "capability": "payment:approve", "sod": "none"}),
    ] {
        let spec = caller_spec(asked.clone());
        assert!(spec.get("decider").is_none());
        assert_eq!(
            eligibility_with(&ctx, &approval(spec, Some(caller)), &with_another, true),
            Eligibility::SodBlocked,
            "{asked}"
        );
    }
    let mine = |spec| approval(caller_spec(spec), Some(caller));
    assert!(matches!(
        eligibility_with(&ctx, &mine(json!({})), &alone, true),
        Eligibility::Eligible { waiver: Some(_) }
    ));
    assert_eq!(
        eligibility_with(&ctx, &mine(only_me), &alone, true),
        Eligibility::SodBlocked
    );
    // Somebody else still decides it.
    assert_eq!(
        eligibility_with(
            &ctx,
            &approval(caller_spec(json!({})), Some(Uuid::from_u128(8))),
            &with_another,
            true
        ),
        Eligibility::Eligible { waiver: None }
    );
}
