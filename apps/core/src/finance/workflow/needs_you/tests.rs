use std::collections::BTreeMap;

use chrono::{Duration, TimeZone};
use proptest::prelude::*;
use serde_json::json;

use super::*;
use crate::finance::authorization::{RequestChannel, ResolvedRoute};
use crate::finance::workflow::types::ApprovalState;

fn at(micros: i64) -> DateTime<Utc> {
    Utc.timestamp_micros(1_700_000_000_000_000 + micros)
        .single()
        .expect("a valid instant")
}

fn item(key: &str, kind: Kind, micros: i64) -> NeedItem {
    NeedItem {
        key: key.to_string(),
        kind,
        id: key.to_string(),
        title: key.to_string(),
        detail: None,
        who: "Copilot".to_string(),
        created_at: at(micros),
        expires_at: None,
        amount: None,
        currency: None,
        readable: Value::Null,
        rule: Value::Null,
        waiting_reason: Waiting {
            code: "approval",
            words: "Waiting for your decision".to_string(),
        },
        decide: Decide::NoDecision {
            why: "test".to_string(),
        },
        open: None,
        record: None,
    }
}

fn candidate(key: &str, kind: Kind, micros: i64, also: &[String], rank: u8) -> Candidate {
    Candidate {
        item: item(key, kind, micros),
        also: also.to_vec(),
        rank,
    }
}

/// One thing that can wait in up to three forms: an approval, the work item
/// created with it and the chat proposal behind it. The approval names the other
/// two (when it links them), as the real approval does.
#[derive(Debug, Clone)]
struct Thing {
    approval: bool,
    work_item: bool,
    proposal: bool,
    links_work_item: bool,
    links_proposal: bool,
    micros: [i64; 3],
}

fn thing() -> impl Strategy<Value = Thing> {
    (
        any::<bool>(),
        any::<bool>(),
        any::<bool>(),
        any::<bool>(),
        any::<bool>(),
        [0i64..6, 0i64..6, 0i64..6],
    )
        .prop_filter("a thing exists in some form", |t| t.0 || t.1 || t.2)
        .prop_map(
            |(approval, work_item, proposal, links_work_item, links_proposal, micros)| Thing {
                approval,
                work_item,
                proposal,
                links_work_item,
                links_proposal,
                micros,
            },
        )
}

/// The candidates of generated things, in the order the sources would yield them
/// (approvals, work items, proposals).
fn expand(things: &[Thing]) -> Vec<Candidate> {
    let mut approvals = Vec::new();
    let mut work_items = Vec::new();
    let mut proposals = Vec::new();
    for (i, t) in things.iter().enumerate() {
        let mut also = Vec::new();
        if t.links_work_item {
            also.push(format!("work_item:{i}"));
        }
        if t.links_proposal {
            also.push(format!("proposal:{i}"));
        }
        if t.approval {
            approvals.push(candidate(
                &format!("approval:{i}"),
                Kind::Approval,
                t.micros[0],
                &also,
                RANK_APPROVAL,
            ));
        }
        if t.work_item {
            work_items.push(candidate(
                &format!("work_item:{i}"),
                Kind::WorkItem,
                t.micros[1],
                &[],
                RANK_WORK_ITEM,
            ));
        }
        if t.proposal {
            proposals.push(candidate(
                &format!("proposal:{i}"),
                Kind::ChatProposal,
                t.micros[2],
                &[],
                RANK_PROPOSAL,
            ));
        }
    }
    let mut all = approvals;
    all.extend(work_items);
    all.extend(proposals);
    all
}

/// The rows the contract leaves for one thing: the approval is one row with the
/// work item it created, and a proposal is one row with the approval it
/// produced; a form that is not linked to an approval stands alone.
fn expected_rows(i: usize, t: &Thing) -> Vec<String> {
    let mut rows = Vec::new();
    let work_joins = t.approval && t.work_item && t.links_work_item;
    let proposal_joins = t.approval && t.proposal && t.links_proposal;
    if t.work_item && !work_joins {
        rows.push(format!("work_item:{i}"));
    }
    if t.proposal && !proposal_joins {
        rows.push(format!("proposal:{i}"));
    }
    if t.approval {
        // The component holds the approval and whatever joined it; its most
        // specific member is the row.
        let winner = if proposal_joins {
            "proposal"
        } else {
            "approval"
        };
        rows.push(format!("{winner}:{i}"));
    }
    rows
}

fn pages(all: &[Candidate], limit: usize) -> (Vec<NeedItem>, Vec<usize>, usize) {
    let mut out = Vec::new();
    let mut sizes = Vec::new();
    let mut cursor: Option<Position> = None;
    loop {
        let page = merge(all.to_vec(), cursor.as_ref(), limit);
        sizes.push(page.items.len());
        out.extend(page.items);
        match page.next {
            Some(next) => cursor = Some(next),
            None => return (out, sizes, page.count),
        }
    }
}

// Property 7: Needs you merge. For generated source lists, the merged page
// sequence under any limit concatenates to the unpaged list with no duplicate
// and no gap, is ordered `(created_at DESC, key)`, and folds an approval with its
// work item and a proposal with its held approval into one item. The merge does
// not depend on the order the sources are read in, and a cursor survives the
// round trip through its encoding.
// Validates: Requirements 2.1, 2.4
proptest! {
    #![proptest_config(ProptestConfig { cases: 256, failure_persistence: None, ..ProptestConfig::default() })]
    #[test]
    fn p7_needs_you_merge_pages_without_gap_or_duplicate(
        things in prop::collection::vec(thing(), 1..8),
        limit in 1usize..6,
    ) {
        let all = expand(&things);
        let whole = merge(all.clone(), None, all.len() + 1);
        prop_assert!(whole.next.is_none());
        prop_assert_eq!(whole.count, whole.items.len());

        // Ordered (created_at DESC, key), and unique.
        for pair in whole.items.windows(2) {
            let (a, b) = (&pair[0], &pair[1]);
            prop_assert!(
                (std::cmp::Reverse(a.created_at), &a.key) < (std::cmp::Reverse(b.created_at), &b.key),
                "{} before {}", a.key, b.key
            );
        }

        // One row per thing in its most specific linked form.
        let mut want: Vec<String> = things
            .iter()
            .enumerate()
            .flat_map(|(i, t)| expected_rows(i, t))
            .collect();
        let mut have: Vec<String> = whole.items.iter().map(|i| i.key.clone()).collect();
        want.sort();
        have.sort();
        prop_assert_eq!(have, want);

        // Paging concatenates to the whole list, whatever the limit.
        let (paged, sizes, count) = pages(&all, limit);
        prop_assert_eq!(&paged, &whole.items);
        prop_assert_eq!(count, whole.count);
        prop_assert!(sizes.iter().all(|n| *n >= 1 && *n <= limit));

        // The order the sources are read in changes nothing.
        let mut reversed = all.clone();
        reversed.reverse();
        prop_assert_eq!(merge(reversed, None, all.len() + 1).items, whole.items.clone());

        // A cursor survives its encoding.
        if let Some(first) = whole.items.first() {
            let position = Position::of(first);
            prop_assert_eq!(Position::parse(&position.encode()), Some(position));
        }
    }
}

#[test]
fn the_most_specific_form_of_one_thing_is_the_row() {
    // A proposal, the held approval it produced and that approval's work item
    // are one row: the proposal.
    let all = vec![
        candidate(
            "approval:a",
            Kind::Approval,
            2,
            &["work_item:w".into(), "proposal:p".into()],
            RANK_APPROVAL,
        ),
        candidate("work_item:w", Kind::WorkItem, 1, &[], RANK_WORK_ITEM),
        candidate("proposal:p", Kind::ChatProposal, 3, &[], RANK_PROPOSAL),
        candidate("suggestion:s", Kind::Suggestion, 0, &[], 0),
    ];
    let page = merge(all, None, 10);
    let keys: Vec<&str> = page.items.iter().map(|i| i.key.as_str()).collect();
    assert_eq!(keys, vec!["proposal:p", "suggestion:s"]);
    assert_eq!(page.count, 2);
}

#[test]
fn a_cursor_this_module_did_not_write_is_refused() {
    for raw in ["", "!!", "bm90LWEtY3Vyc29y", "MXw"] {
        assert!(Position::parse(raw).is_none(), "{raw:?}");
    }
}

// ---------------------------------------------------------------------------
// Property 8: work-item actability
// ---------------------------------------------------------------------------

fn ctx_with(principal: Principal, capabilities: Vec<String>) -> ResolvedExecutionContext {
    ctx_scoped(principal, vec!["ledger:read".to_string()], capabilities)
}

fn ctx_scoped(
    principal: Principal,
    scopes: Vec<String>,
    capabilities: Vec<String>,
) -> ResolvedExecutionContext {
    ResolvedExecutionContext::new(
        principal,
        Uuid::from_u128(1),
        Uuid::from_u128(2),
        Uuid::from_u128(3),
        Uuid::from_u128(4),
        "FINANCE_MANAGER".to_string(),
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

fn work_item(
    status: WorkItemStatus,
    actions: Value,
    snoozed_until: Option<DateTime<Utc>>,
    claimed_by: Value,
    lease_expiry: Option<DateTime<Utc>>,
) -> WorkItemRow {
    WorkItemRow {
        work_item_id: Uuid::from_u128(9),
        entity_id: Uuid::from_u128(2),
        book_id: None,
        item_type: "review".into(),
        source_kind: None,
        source_id: None,
        source_version: None,
        title_key: "workitem.test".into(),
        safe_parameters: Value::Null,
        reason_code: None,
        priority: 50,
        due_at: None,
        queue: "review".into(),
        status,
        available_actions: actions,
        blocked_reasons: json!([]),
        evidence_refs: json!([]),
        required: false,
        dedupe_key: "k".into(),
        claimed_by,
        lease_owner: None,
        lease_expiry,
        fencing: 0,
        snoozed_until,
        resolved_by: None,
        resolved_at: None,
        resolution: None,
        resolution_command_id: None,
        created_at: Some(at(0)),
        updated_at: Some(at(0)),
        row_version: 1,
    }
}

/// An item says what it is about: which line, which return and for when. One of
/// a kind without words of its own is named by its key.
#[test]
fn work_items_are_titled_in_words() {
    let titled = |key: &str, reason: Option<&str>, parameters: Value| {
        let mut row = work_item(WorkItemStatus::Open, json!([]), None, Value::Null, None);
        row.title_key = key.into();
        row.reason_code = reason.map(str::to_string);
        row.safe_parameters = parameters;
        work_item_candidate(row).item
    };
    let line = titled(
        "workitem.bank.import.row_malformed",
        Some("malformed_source_row"),
        json!({ "raw_preview": json!({ "line": "2026-12-07,TAXI,abc" }).to_string() }),
    );
    assert_eq!(line.title, "A line of a bank statement could not be read");
    assert_eq!(line.detail.as_deref(), Some("2026-12-07,TAXI,abc"));
    assert_eq!(
        line.waiting_reason.words,
        "Correct it in the file and import it again"
    );
    let monthly = json!({
        "form": "GSTR3B", "period": "2026-12", "period_start": "2026-12", "period_months": 1,
    });
    assert_eq!(
        titled("tax.return.due", None, monthly).title,
        "GSTR-3B for Dec 2026 is due"
    );
    let quarterly = json!({
        "form": "GSTR1", "period": "2026-Q3", "period_start": "2026-10", "period_months": 3,
    });
    assert_eq!(
        titled("tax.return.overdue", None, quarterly).title,
        "GSTR-1 for 2026-Q3 is overdue"
    );
    let bare = titled("tax.return.ready", None, Value::Null);
    assert_eq!(bare.title, "A GST return is ready to check");
    assert_eq!(bare.detail, None);
    assert_eq!(
        titled("workitem.ap.on_hold", None, Value::Null).title,
        "On hold"
    );
}

/// Registered operations with a static capability, one registered operation with
/// none, and free verbs.
const ACTION_POOL: [&str; 9] = [
    "journal.post",
    "payments.duplicate.resolve",
    "payments.release",
    "agent.activity.undo",
    "recon.line.requeue",
    "acknowledge",
    "renew",
    "retry_commit",
    "psp.dispatch.attest",
];

/// The pool really spans both kinds of registered operation, and free verbs, so
/// the property below is not vacuous.
#[test]
fn the_action_pool_spans_free_verbs_and_registered_operations() {
    let policies: Vec<_> = ACTION_POOL
        .iter()
        .filter_map(|n| authority::policy_for(n))
        .collect();
    assert!(policies.len() >= 3 && policies.len() < ACTION_POOL.len());
    assert!(policies.iter().any(|p| !p.capabilities.is_empty()));
    assert!(policies.iter().any(|p| p.capabilities.is_empty()));
}

// Property 8: work-item actability. For generated items (status, snooze, claim,
// lease, `available_actions` mixing registered operations and free verbs, as
// names and as descriptors) and callers (capabilities), `actable` holds exactly
// as requirement 2.10 states. The oracle restates the sentence.
// Validates: Requirements 2.10
proptest! {
    #![proptest_config(ProptestConfig { cases: 512, failure_persistence: None, ..ProptestConfig::default() })]
    #[test]
    fn p8_work_item_actability(
        status in 0usize..7,
        snooze in 0u8..3,
        claim in 0u8..3,
        lease in 0u8..3,
        picks in prop::collection::vec((0usize..ACTION_POOL.len(), any::<bool>()), 0..4),
        shape in 0u8..8,
        caps in prop::collection::vec(any::<prop::sample::Index>(), 0..6),
        caller_is_user in any::<bool>(),
    ) {
        let now = at(1_000_000);
        let statuses = [
            WorkItemStatus::Open, WorkItemStatus::InProgress, WorkItemStatus::Blocked,
            WorkItemStatus::Snoozed, WorkItemStatus::Resolved, WorkItemStatus::Dismissed,
            WorkItemStatus::Superseded,
        ];
        let status = statuses[status];
        let all_caps = authority::all_capabilities();
        let held: Vec<String> = caps
            .iter()
            .map(|i| all_caps[i.index(all_caps.len())].to_string())
            .collect();
        let me = Uuid::from_u128(7);
        let principal = if caller_is_user { Principal::User(me) } else { Principal::ServicePrincipal(me) };
        let ctx = ctx_with(principal, held.clone());

        let actions = match shape {
            0 => Value::Null,
            1 => json!("not an array"),
            _ => Value::Array(picks.iter().map(|(name, as_object)| {
                if *as_object { json!({"action_id": "x", "command_type": ACTION_POOL[*name]}) }
                else { json!(ACTION_POOL[*name]) }
            }).collect()),
        };
        let snoozed_until = match snooze {
            0 => None,
            1 => Some(now - Duration::seconds(5)),
            _ => Some(now + Duration::seconds(5)),
        };
        let claimed_by = match claim {
            0 => Value::Null,
            1 => json!({"kind": "USER", "id": me.to_string(), "worker": "w"}),
            _ => json!({"kind": "USER", "id": Uuid::from_u128(8).to_string(), "worker": "w"}),
        };
        let lease_expiry = match lease {
            0 => None,
            1 => Some(now - Duration::seconds(5)),
            _ => Some(now + Duration::seconds(5)),
        };
        let row = work_item(status, actions, snoozed_until, claimed_by, lease_expiry);

        // The oracle, sentence by sentence.
        let open = status == WorkItemStatus::Open || status == WorkItemStatus::Blocked;
        let not_snoozed = snooze != 2;
        let claimed_by_someone_else_under_lease = claim == 2 && lease == 2;
        let mut registered_any = false;
        let mut holds_one = false;
        if shape >= 2 {
            for (name, _) in &picks {
                if let Some(policy) = authority::policy_for(ACTION_POOL[*name]) {
                    registered_any = true;
                    if policy.capabilities.is_empty()
                        || policy.capabilities.iter().any(|c| held.iter().any(|h| h == c))
                    {
                        holds_one = true;
                    }
                }
            }
        }
        let expected = open
            && not_snoozed
            && !claimed_by_someone_else_under_lease
            && (!registered_any || holds_one);
        prop_assert_eq!(actable(&ctx, &row, now), expected);
    }
}

// ---------------------------------------------------------------------------
// Rows
// ---------------------------------------------------------------------------

fn approval_row(
    operation: &str,
    proposal_ref: Option<&str>,
    channel: Option<&str>,
    source: (Option<&str>, Option<&str>),
) -> ApprovalRow {
    ApprovalRow {
        approval_id: Uuid::from_u128(10),
        entity_id: Uuid::from_u128(2),
        book_id: None,
        request_nonce: 1,
        operation: operation.into(),
        contract_version: 1,
        bound_digest: "d".into(),
        source_kind: source.0.map(str::to_string),
        source_id: source.1.map(str::to_string),
        source_version: None,
        amount: Some("120.0000".into()),
        currency: Some("INR".into()),
        beneficiary_id: None,
        beneficiary_revision: None,
        policy_versions: json!({}),
        approver_spec: json!({"kind": "any_member", "quorum": 1, "sod": "none"}),
        expires_at: None,
        impact_preview: json!({}),
        requester: json!({"kind": "USER", "id": Uuid::from_u128(8).to_string()}),
        requester_membership_id: None,
        requester_auth_version: None,
        request_channel: channel.map(str::to_string),
        proposal_ref: proposal_ref.map(str::to_string),
        state: ApprovalState::Requested,
        decided_at: None,
        decision_reason: None,
        consumed_command_id: None,
        work_item_id: Some(Uuid::from_u128(11)),
        evidence_id: None,
        created_at: Some(at(5)),
        updated_at: None,
        row_version: 1,
    }
}

fn facts() -> ApprovalFacts {
    ApprovalFacts {
        decisions: BTreeMap::new(),
        rules: BTreeMap::new(),
        names: HashMap::from([(Uuid::from_u128(8), "Asha Rao".to_string())]),
    }
}

fn caller() -> ResolvedExecutionContext {
    ctx_with(
        Principal::User(Uuid::from_u128(7)),
        vec!["journal:adjust".to_string()],
    )
}

fn eligible() -> Eligibility {
    Eligibility::Eligible { waiver: None }
}

#[test]
fn a_held_ai_approval_is_reject_only_with_ask_copilot() {
    let row = approval_row(
        "journal.post",
        Some("copilot:abc"),
        Some("MCP"),
        (None, None),
    );
    assert!(approval::is_held_ai(&row));
    let c = approval_candidate(&caller(), row, &eligible(), &facts()).expect("a row");
    match &c.item.decide {
        Decide::RejectOnly {
            why,
            reject,
            ask_copilot,
        } => {
            assert_eq!(why, HELD_AI_WHY);
            assert_eq!(reject.via, "workflow.approval.decide");
            let ask = ask_copilot.as_ref().expect("Ask Copilot is on offer");
            assert_eq!(ask.kind, "ai_action");
            assert_eq!(ask.id, c.item.id);
        }
        other => panic!("a held AI approval must not be approvable: {other:?}"),
    }
    assert_eq!(c.item.waiting_reason.code, "policy_hold");
    assert_eq!(c.item.who, "Copilot, acting for Asha Rao");
    // It folds with its work item.
    assert!(c
        .also
        .contains(&format!("work_item:{}", Uuid::from_u128(11))));
}

#[test]
fn a_held_ai_approval_is_a_row_only_for_a_member_who_may_see_that_write() {
    // Requirement 6.4 governs the whole row, not just the link to Copilot. A
    // private memory note is the owner's alone (no recorded decision names the
    // caller here), and a tax write needs tax:read.
    let memory = approval_row(
        "agent.memory.record",
        Some("copilot:abc"),
        Some("MCP"),
        (None, None),
    );
    assert!(approval_candidate(&caller(), memory, &eligible(), &facts()).is_none());

    let tax = || {
        approval_row(
            "tax.registration.enable",
            Some("copilot:abc"),
            Some("MCP"),
            (None, None),
        )
    };
    assert!(
        approval_candidate(&caller(), tax(), &eligible(), &facts()).is_none(),
        "ledger:read alone does not show a tax write"
    );
    let tax_reader = ctx_scoped(
        Principal::User(Uuid::from_u128(7)),
        vec!["tax:read".to_string()],
        vec!["journal:adjust".to_string()],
    );
    let row = approval_candidate(&tax_reader, tax(), &eligible(), &facts()).expect("a row");
    assert!(matches!(row.item.decide, Decide::RejectOnly { .. }));
}

#[test]
fn the_held_ai_reference_decides_not_the_channel() {
    // A request that merely borrows the AI reference is made un-approvable, never
    // approvable, and is not offered to Copilot as an AI action.
    let row = approval_row("journal.post", Some("copilot:forged"), None, (None, None));
    let c = approval_candidate(&caller(), row, &eligible(), &facts()).expect("a row");
    match c.item.decide {
        Decide::RejectOnly { ask_copilot, .. } => assert!(ask_copilot.is_none()),
        other => panic!("{other:?}"),
    }
    assert_eq!(c.item.who, "Asha Rao");
}

#[test]
fn a_proposal_reference_folds_the_approval_into_the_proposal() {
    let proposal = Uuid::from_u128(77);
    let row = approval_row(
        "journal.post",
        Some(&format!("copilot:{proposal}")),
        Some("MCP"),
        (None, None),
    );
    let c = approval_candidate(&caller(), row, &eligible(), &facts()).expect("a row");
    assert!(c.also.contains(&format!("proposal:{proposal}")));
}

#[test]
fn the_requester_under_separation_of_duties_sees_no_buttons() {
    let row = approval_row("journal.post", None, None, (None, None));
    let c = approval_candidate(&caller(), row, &Eligibility::SodBlocked, &facts()).expect("a row");
    assert_eq!(
        c.item.decide,
        Decide::NoDecision {
            why: SOD_WHY.to_string()
        }
    );
}

#[test]
fn a_member_the_approval_does_not_admit_sees_nothing() {
    let row = approval_row("journal.post", None, None, (None, None));
    assert!(approval_candidate(&caller(), row, &Eligibility::NotEligible, &facts()).is_none());
}

#[test]
fn each_kind_of_approval_is_decided_where_its_record_lives() {
    let generic = approval_row("close.period.reopen", None, None, (None, None));
    let c = approval_candidate(&caller(), generic, &eligible(), &facts()).unwrap();
    assert_eq!(c.item.title, "Approve reopening a closed period");
    assert!(matches!(
        &c.item.decide,
        Decide::Inline { approve, reject }
            if approve.via == "workflow.approval.decide" && reject.via == "workflow.approval.decide"
    ));

    let bill = approval_row(
        "workflow.approval",
        None,
        None,
        (Some("ap_bills"), Some("bill-1")),
    );
    let c = approval_candidate(&caller(), bill, &eligible(), &facts()).unwrap();
    assert!(matches!(
        &c.item.decide,
        Decide::Inline { approve, .. } if approve.via == "payables.bill.decide" && approve.id == "bill-1"
    ));
    assert_eq!(
        c.item.record,
        Some(RecordRef {
            kind: "bill".into(),
            id: "bill-1".into()
        })
    );

    for (op, source, href) in [
        (
            "payments.release",
            (Some("payment_intents"), Some("pi-1")),
            "payment_approval",
        ),
        (
            "payroll.run.post",
            (Some("payroll_runs"), Some("run-1")),
            "payroll_run",
        ),
        ("expenses.claim.approve", (None, None), "expense_claims"),
        ("procurement.order.approve", (None, None), "procurement"),
    ] {
        let row = approval_row(op, None, None, source);
        let c = approval_candidate(&caller(), row, &eligible(), &facts()).unwrap();
        assert!(
            matches!(&c.item.decide, Decide::OpenRecord { href_kind, .. } if href_kind == href),
            "{op}: {:?}",
            c.item.decide
        );
    }
}

#[test]
fn a_floor_operation_says_it_always_needs_a_person() {
    let release = approval_row("payments.release", None, None, (None, None));
    let c = approval_candidate(&caller(), release, &eligible(), &facts()).unwrap();
    assert_eq!(c.item.waiting_reason.code, "floor_rule");
    assert_eq!(
        c.item.waiting_reason.words,
        "Releasing a payment always needs a person"
    );
    let filed = approval_row("tax.return.gst.mark_filed", None, None, (None, None));
    let c = approval_candidate(&caller(), filed, &eligible(), &facts()).unwrap();
    assert_eq!(
        c.item.waiting_reason.words,
        "Marking a return filed always needs a person"
    );
}

#[test]
fn money_stays_a_string_in_the_serialised_item() {
    let row = approval_row("close.period.reopen", None, None, (None, None));
    let c = approval_candidate(&caller(), row, &eligible(), &facts()).unwrap();
    let value = serde_json::to_value(&c.item).unwrap();
    assert_eq!(value["amount"], json!("120.0000"));
    assert_eq!(value["currency"], json!("INR"));
    assert_eq!(value["decide"]["kind"], json!("inline"));
    assert_eq!(value["kind"], json!("approval"));
    assert!(value["created_at"].as_str().unwrap().ends_with("+00:00"));
}

#[test]
fn only_a_journal_suggestion_can_be_accepted_and_every_one_can_be_dismissed() {
    let make = |kind: &str| Suggestion {
        id: Some(Uuid::from_u128(5)),
        suggestion_type: kind.to_string(),
        payload: json!({"title": "Coffee"}),
        proposed_amount: Some("12.5000".into()),
        status: "PENDING".into(),
        created_by_user_id: None,
        created_at: Some(at(1)),
    };
    let journal = suggestion_candidate(make("JOURNAL_ENTRY"), Some("INR")).unwrap();
    assert!(matches!(
        &journal.item.decide,
        Decide::Inline { approve, reject }
            if approve.via == "copilot.suggestion.accept" && reject.via == "agent.suggestion.reject"
    ));
    assert_eq!(journal.item.currency.as_deref(), Some("INR"));
    assert_eq!(journal.item.amount.as_deref(), Some("12.5000"));

    let category = suggestion_candidate(make("CATEGORIZATION"), Some("INR")).unwrap();
    assert!(matches!(
        &category.item.decide,
        Decide::RejectOnly { reject, ask_copilot: None, .. } if reject.via == "agent.suggestion.reject"
    ));

    let document = suggestion_candidate(make("DOCUMENT"), None).unwrap();
    assert_eq!(document.item.waiting_reason.code, "extraction_check");
    assert!(document.item.currency.is_none(), "no base currency known");
}

fn run(
    status: RunStatus,
    proposal: Option<(ProposalStatus, Option<&str>)>,
    error: Option<&str>,
) -> TriggerRunItem {
    TriggerRunItem {
        run_id: Uuid::from_u128(20),
        conversation_id: Uuid::from_u128(21),
        kind: TriggerKind::DocumentRegistered,
        subject: None,
        status,
        created_at: at(3),
        updated_at: at(4),
        error_code: error.map(str::to_string),
        proposal: proposal.map(|(status, headline)| {
            crate::copilot::conversations::types::TriggerRunProposal {
                id: Uuid::from_u128(22),
                status,
                headline: headline.map(str::to_string),
                expires_at: Some(at(100)),
            }
        }),
    }
}

#[test]
fn an_automatic_run_is_a_task_only_when_it_needs_a_person() {
    use ProposalStatus::{Expired, Pending};
    // The fixture's draft expires at(100); the sweeper has not run yet.
    let before = at(50);
    assert_eq!(
        attention(
            &run(RunStatus::AwaitingApproval, Some((Pending, None)), None),
            before
        ),
        Some(Attention::Awaiting)
    );
    assert_eq!(
        attention(&run(RunStatus::Failed, None, Some("interrupted")), before),
        Some(Attention::Failed)
    );
    assert_eq!(
        attention(
            &run(RunStatus::Completed, Some((Expired, None)), None),
            before
        ),
        Some(Attention::Expired)
    );
    for quiet in [
        run(RunStatus::Completed, None, None),
        run(RunStatus::Running, Some((Pending, None)), None),
        run(RunStatus::Cancelled, Some((Expired, None)), None),
        run(RunStatus::AwaitingApproval, Some((Expired, None)), None),
    ] {
        assert_eq!(attention(&quiet, before), None, "{:?}", quiet.status);
    }
}

#[test]
fn a_pending_draft_past_its_expiry_is_expired_not_approvable() {
    let pending = run(
        RunStatus::AwaitingApproval,
        Some((ProposalStatus::Pending, None)),
        None,
    );
    // The draft's expiry is at(100): up to it Approve can win, from it on it
    // cannot, whether or not the sweeper has marked the proposal yet.
    assert_eq!(attention(&pending, at(99)), Some(Attention::Awaiting));
    assert_eq!(attention(&pending, at(100)), Some(Attention::Expired));
    assert_eq!(attention(&pending, at(500)), Some(Attention::Expired));

    let mut no_expiry = pending;
    no_expiry.proposal.as_mut().unwrap().expires_at = None;
    assert_eq!(attention(&no_expiry, at(500)), Some(Attention::Awaiting));
}

#[test]
fn an_automatic_run_reads_in_words_with_the_proposal_decided_inline() {
    let awaiting = run(
        RunStatus::AwaitingApproval,
        Some((ProposalStatus::Pending, Some("Draft a bill for Acme"))),
        None,
    );
    let c = trigger_candidate(awaiting, Attention::Awaiting);
    assert_eq!(c.item.title, "Review what the AI drafted");
    assert_eq!(
        c.item.who,
        "Copilot, automatically (supplier bill uploaded)"
    );
    assert_eq!(c.item.detail.as_deref(), Some("Draft a bill for Acme"));
    assert!(matches!(
        &c.item.decide,
        Decide::Inline { approve, reject }
            if approve.via == "copilot.proposal.approve"
                && reject.via == "copilot.proposal.reject"
                && approve.id == Uuid::from_u128(22).to_string()
    ));
    assert!(c
        .also
        .contains(&format!("proposal:{}", Uuid::from_u128(22))));

    let failed = trigger_candidate(
        run(RunStatus::Failed, None, Some("provider_unavailable")),
        Attention::Failed,
    );
    assert_eq!(failed.item.waiting_reason.code, "failed");
    assert_eq!(
        failed.item.waiting_reason.words,
        "The AI service could not be reached."
    );
    assert!(matches!(failed.item.decide, Decide::OpenRecord { .. }));
    let unknown = trigger_candidate(
        run(RunStatus::Failed, None, Some("a_code_nobody_knows")),
        Attention::Failed,
    );
    assert!(!unknown
        .item
        .waiting_reason
        .words
        .contains("a_code_nobody_knows"));
}

#[test]
fn a_chat_proposal_is_decided_inline_and_money_is_not_parsed() {
    let p = conversations::PendingProposal {
        id: Uuid::from_u128(30),
        conversation_id: Uuid::from_u128(31),
        tool: "journal.post".into(),
        preview: Some(
            json!({"headline": "Post a journal", "amount": "99.9000", "currency": "INR"}),
        ),
        expires_at: Some(at(50)),
        created_at: at(2),
    };
    let c = proposal_candidate(p);
    assert_eq!(c.item.who, "Copilot in your chat");
    assert_eq!(c.item.amount.as_deref(), Some("99.9000"));
    assert_eq!(c.item.currency.as_deref(), Some("INR"));
    assert_eq!(c.item.detail.as_deref(), Some("Post a journal"));
    assert_eq!(c.rank, RANK_PROPOSAL);
}
