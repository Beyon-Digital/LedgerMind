use proptest::prelude::*;
use uuid::Uuid;

use super::principal::{require_user_principal, PERSON_ONLY_OPS};
use crate::finance::authorization::{
    Principal, RequestChannel, ResolvedExecutionContext, ResolvedRoute,
};
use crate::finance::copilot::act_gate::excluded_reason;
use crate::finance::copilot::reach::gate::offered_reason;

fn uuid() -> impl Strategy<Value = Uuid> {
    any::<u128>().prop_map(Uuid::from_u128)
}

fn channel() -> impl Strategy<Value = RequestChannel> {
    prop_oneof![
        Just(RequestChannel::Rest),
        Just(RequestChannel::Graphql),
        Just(RequestChannel::Local),
        Just(RequestChannel::Mcp),
        Just(RequestChannel::Worker),
    ]
}

/// Every capability and scope a membership could hold: the guard must refuse a
/// service principal even when its authority would pass any capability check.
fn everything() -> (Vec<String>, Vec<String>) {
    (
        crate::finance::commands::authority::all_capabilities()
            .into_iter()
            .map(str::to_string)
            .collect(),
        ["ledger:read", "ledger:write", "tax:read", "media:read"]
            .into_iter()
            .map(str::to_string)
            .collect(),
    )
}

#[allow(clippy::too_many_arguments)]
fn context(
    principal: Principal,
    ids: (Uuid, Uuid, Uuid, Uuid),
    role: &str,
    channel: RequestChannel,
    book: Option<Uuid>,
    version: i32,
) -> ResolvedExecutionContext {
    let (capabilities, scopes) = everything();
    ResolvedExecutionContext::new(
        principal,
        ids.0,
        ids.1,
        ids.2,
        ids.3,
        role.to_string(),
        scopes,
        capabilities,
        book,
        ResolvedRoute::PoolSchema("tenant_x".into()),
        None,
        None,
        version,
        channel,
    )
}

// Property 14: person-only. For every operation in `PERSON_ONLY_OPS` and
// generated principals, contexts and payload keys, a `ServicePrincipal` context
// is refused with `FORBIDDEN person_required` and a person passes, whatever
// capabilities and scopes the membership holds; `excluded_reason` and the
// reach gate each refuse the operation for an AI-originated call, so it is
// refused before evaluation; and every entrypoint that is person-only calls the
// guard as its first statement, before any read or write.
// Validates: Requirements 1.5, 5.4, 8.5, 2.6
proptest! {
    #![proptest_config(ProptestConfig { cases: 256, failure_persistence: None, ..ProptestConfig::default() })]
    #[test]
    fn p14_person_only_operations_refuse_a_service_principal(
        op_index in 0..PERSON_ONLY_OPS.len(),
        principal_id in uuid(),
        ids in (uuid(), uuid(), uuid(), uuid()),
        role in prop_oneof![Just("COMPANY_OWNER"), Just("FINANCE_MANAGER"), Just("DATA_ENTRY")],
        channel in channel(),
        book in proptest::option::of(uuid()),
        version in 0..1000i32,
        key in "[a-z0-9:-]{1,60}",
    ) {
        let op = PERSON_ONLY_OPS[op_index];
        prop_assert!(!key.is_empty(), "the payload key generator is non-empty for {}", op);
        let person = context(Principal::User(principal_id), ids, role, channel, book, version);
        prop_assert!(require_user_principal(&person).is_ok());
        let worker = context(Principal::ServicePrincipal(principal_id), ids, role, channel, book, version);
        let refused = require_user_principal(&worker).expect_err("a service principal is refused");
        prop_assert_eq!(refused.code(), "FORBIDDEN");
        prop_assert_eq!(refused.reason(), "person_required");
        prop_assert!(excluded_reason(op).is_some(), "{} is not excluded for an AI call", op);
        prop_assert!(offered_reason(op).is_some(), "{} is offered to a model", op);
    }
}

/// The body of `async fn name(` in `source`: from its signature to the next
/// top-level item.
fn function_body<'a>(source: &'a str, name: &str) -> &'a str {
    let start = source
        .find(&format!("pub async fn {name}("))
        .unwrap_or_else(|| panic!("{name} is missing"));
    let body = &source[start..];
    let end = body[1..]
        .find("\npub ")
        .or_else(|| body[1..].find("\nasync fn "))
        .or_else(|| body[1..].find("\nfn "))
        .map_or(body.len(), |i| i + 1);
    &body[..end]
}

/// The first statement after the signature of a person-only entrypoint is the
/// guard: nothing is read, minted or written before it.
#[test]
fn every_person_only_entrypoint_guards_first() {
    let activity = include_str!("../copilot/activity.rs");
    let reverse = include_str!("../posting/reverse.rs");
    let suggestions = include_str!("../../copilot/suggestions.rs");
    let autonomy = include_str!("../workflow/autonomy.rs");
    let inbox = include_str!("../workflow/inbox.rs");
    let payment_runs = include_str!("../payment_runs/service.rs");
    for (source, name) in [
        (activity, "undo"),
        (activity, "acknowledge"),
        (reverse, "reverse_journal"),
        (suggestions, "reject"),
        (autonomy, "apply_preset"),
        (inbox, "mark_seen"),
        (payment_runs, "download"),
        (payment_runs, "mark_returned"),
        (payment_runs, "store_account_details"),
        // Not in the list: exporting is a floor operation, which the gate
        // refuses by its own rule, but a service principal must not pass here.
        (payment_runs, "export"),
    ] {
        let body = function_body(source, name);
        let open = body.find("{\n").expect("body opens") + 2;
        let first = body[open..].trim_start();
        assert!(
            first.starts_with("require_user_principal(ctx)?;"),
            "{name} does not guard first: {}",
            &first[..first.len().min(80)]
        );
    }
}

/// Payroll has a guard of its own, `payroll::access::require`, which calls
/// `require_user_principal` first and then looks at the channel too. Every
/// payroll command starts with it.
#[test]
fn every_payroll_entrypoint_guards_first() {
    let access = include_str!("../payroll/access.rs");
    let body = &access[access.find("pub fn require(").expect("the guard")..];
    let open = body.find("{\n").expect("body opens") + 2;
    assert!(body[open..]
        .trim_start()
        .starts_with("require_user_principal(ctx)?;"));
    let mut guarded = 0;
    for source in [
        include_str!("../payroll/employees.rs"),
        include_str!("../payroll/liabilities.rs"),
        include_str!("../payroll/pack.rs"),
        include_str!("../payroll/pay.rs"),
        include_str!("../payroll/prepare.rs"),
        include_str!("../payroll/registers.rs"),
        include_str!("../payroll/runs.rs"),
        include_str!("../payroll/setup.rs"),
        include_str!("../payroll/structure.rs"),
    ] {
        for at in source.match_indices("pub async fn ").map(|(at, _)| at) {
            let signature = &source[at..];
            let open = signature.find("{\n").expect("body opens") + 2;
            // Commands take the registry; the helpers beside them take a
            // transaction their caller opened.
            if !signature[..open].contains("registry: &DbRegistry") {
                continue;
            }
            guarded += 1;
            let first = signature[open..].trim_start();
            assert!(
                first.starts_with("access::require(ctx, cap::"),
                "not guarded first: {}",
                &signature[..open]
            );
        }
    }
    assert_eq!(guarded, crate::finance::payroll::OPS.len());
}

/// The entrypoints above are the whole list: a new person-only operation is a
/// new row here and a new guard test.
#[test]
fn the_person_only_list_names_the_guarded_commands() {
    assert_eq!(
        PERSON_ONLY_OPS,
        &[
            "agent.activity.acknowledge",
            "agent.activity.undo",
            "agent.suggestion.reject",
            "banking.account.store_details",
            "journal.reverse",
            "payments.run.download",
            "payments.run.mark_returned",
            "payroll.assignment.revise",
            "payroll.component.upsert",
            "payroll.declaration.revise",
            "payroll.employee.enroll",
            "payroll.employee.revise",
            "payroll.liability.record_payment",
            "payroll.liability.reverse_payment",
            "payroll.pay_run.create",
            "payroll.register.accept",
            "payroll.register.discard",
            "payroll.register.map",
            "payroll.register.read",
            "payroll.rules.review",
            "payroll.run.adjust",
            "payroll.run.decide",
            "payroll.run.discard",
            "payroll.run.post",
            "payroll.run.prepare",
            "payroll.run.recompute",
            "payroll.run.reverse",
            "payroll.run.submit",
            "payroll.run.withdraw",
            "payroll.salary.record_payment",
            "payroll.salary.reverse_payment",
            "payroll.settings.save",
            "payroll.structure.revise",
            "workflow.inbox.mark_seen",
            "workflow.policy.apply_preset"
        ]
    );
    let mut sorted = PERSON_ONLY_OPS.to_vec();
    sorted.sort_unstable();
    assert_eq!(sorted, PERSON_ONLY_OPS);
}
