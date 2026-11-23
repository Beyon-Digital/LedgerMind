use serde_json::json;
use uuid::Uuid;

use super::*;
use crate::finance::authorization::{RequestChannel, ResolvedRoute};

fn context(
    principal: Principal,
    scopes: &[&str],
    capabilities: &[&str],
) -> ResolvedExecutionContext {
    ResolvedExecutionContext::new(
        principal,
        Uuid::from_u128(1),
        Uuid::from_u128(2),
        Uuid::from_u128(3),
        Uuid::from_u128(4),
        "COMPANY_OWNER".to_string(),
        scopes.iter().map(|s| s.to_string()).collect(),
        capabilities.iter().map(|c| c.to_string()).collect(),
        None,
        ResolvedRoute::PoolSchema("tenant_x".into()),
        None,
        None,
        1,
        RequestChannel::Rest,
    )
}

fn user(id: u128) -> Principal {
    Principal::User(Uuid::from_u128(id))
}

fn principal_json(kind: &str, id: u128) -> serde_json::Value {
    json!({"kind": kind, "id": Uuid::from_u128(id).to_string()})
}

/// Every reach tool that names a compensator names one this module can run, and
/// the module finds the same one for the tool's operation: a tool added with a
/// compensator nobody can run would be offered Undo that always refuses.
#[test]
fn every_declared_compensator_is_one_undo_can_run() {
    assert_eq!(compensator_for(JOURNAL_OPERATION), Some(JOURNAL_REVERSE));
    assert_eq!(Kind::of(JOURNAL_OPERATION), Some(Kind::Journal));
    for tool in registry::all_tools() {
        match tool.compensator() {
            Some(op) => {
                assert_eq!(compensator_for(tool.op()), Some(op), "{}", tool.name());
                let kind = Kind::of(tool.op())
                    .unwrap_or_else(|| panic!("{} names {op}, which undo cannot run", tool.name()));
                assert_eq!(kind.compensator(), op, "{}", tool.name());
                assert!(
                    authority::policy_for(op).is_some(),
                    "{op} is not a mapped command"
                );
            }
            None => assert!(
                Kind::of(tool.op()).is_none() || compensator_for(tool.op()).is_some(),
                "{} has no compensator but undo would act on it",
                tool.name()
            ),
        }
    }
    assert_eq!(compensator_for("agent.memory.record"), None);
    assert_eq!(compensator_for("payments.release"), None);
}

/// A kind that has a compensator and the capability to run it are one table.
#[test]
fn the_compensator_capability_is_the_commands_own() {
    let adjuster = context(user(1), &["ledger:read"], &["journal:adjust"]);
    let clerk = context(user(2), &["ledger:read"], &["invoice:draft"]);
    assert!(holds_compensator_capability(&adjuster, Kind::Journal));
    assert!(!holds_compensator_capability(&clerk, Kind::Journal));
    assert!(holds_compensator_capability(&clerk, Kind::Draft));
    assert!(!holds_compensator_capability(&adjuster, Kind::Dispute));
}

/// Who may see an entry: the read scope of its domain, and a private note only
/// to the person whose run saved it.
#[test]
fn visibility_follows_the_domain_scope_and_the_owner_of_a_note() {
    let me = user(7);
    let ledger_only = context(me, &["ledger:read"], &[]);
    let tax_only = context(me, &["tax:read"], &[]);
    let media_only = context(me, &["media:read"], &[]);
    let nobody = context(me, &[], &[]);
    let worker = context(
        Principal::ServicePrincipal(Uuid::from_u128(7)),
        &["ledger:read", "tax:read"],
        &[],
    );
    let mine = principal_json("USER", 7);
    let theirs = principal_json("USER", 8);

    for op in [
        "journal.post",
        "commercial.document.draft",
        "receivables.open_item.dispute",
    ] {
        assert!(visible(&ledger_only, op, &theirs), "{op}");
        assert!(!visible(&tax_only, op, &theirs), "{op}");
        assert!(!visible(&nobody, op, &theirs), "{op}");
    }
    assert!(visible(&tax_only, "tax.registration.enable", &theirs));
    assert!(!visible(&ledger_only, "tax.registration.enable", &theirs));
    assert!(visible(&media_only, "media.delete", &theirs));
    assert!(!visible(&ledger_only, "media.delete", &theirs));

    // A private note: the owner alone, whatever scopes anyone holds.
    assert!(visible(&nobody, "agent.memory.record", &mine));
    assert!(!visible(&ledger_only, "agent.memory.record", &theirs));
    assert!(!visible(&worker, "agent.memory.record", &mine));
    assert!(!visible(
        &ledger_only,
        "agent.memory.record",
        &principal_json("SERVICE_PRINCIPAL", 7)
    ));
    assert!(!visible(&ledger_only, "agent.memory.record", &json!({})));
}

/// What a person reads next to an item says why Undo is or is not on offer, in
/// the words the requirements give.
#[test]
fn the_undo_offer_says_why_in_words() {
    let adjuster = context(user(1), &["ledger:read"], &["journal:adjust"]);
    let clerk = context(user(2), &["ledger:read"], &["invoice:draft"]);
    let journal = Uuid::from_u128(11);
    let draft = Uuid::from_u128(12);
    let plain = Facts::default();
    let taxed = Facts {
        carries_tax: [journal].into_iter().collect(),
        ..Facts::default()
    };
    let issued = Facts {
        documents: [(draft, ("ISSUED".to_string(), 3))].into_iter().collect(),
        ..Facts::default()
    };
    let words = |offer: &Value| offer["words"].as_str().unwrap().to_string();
    let reason = |offer: &Value| offer["reason"].as_str().map(str::to_string);

    let offer = undo_offer(&adjuster, Some((Kind::Journal, journal)), false, &plain);
    assert_eq!(offer["available"], json!(true));
    assert_eq!(offer["compensator"], json!("journal.reverse"));
    assert_eq!(offer["date_choice"], json!(true));

    let offer = undo_offer(&adjuster, None, false, &plain);
    assert_eq!(offer["available"], json!(false));
    assert_eq!(reason(&offer).as_deref(), Some("no_compensator"));
    assert_eq!(
        words(&offer),
        "Undo is not available for this kind of change; use Correct"
    );

    let offer = undo_offer(&adjuster, Some((Kind::Journal, journal)), true, &plain);
    assert_eq!(reason(&offer).as_deref(), Some("compensated"));
    assert_eq!(words(&offer), "Already undone");

    let offer = undo_offer(&adjuster, Some((Kind::Journal, journal)), false, &taxed);
    assert_eq!(reason(&offer).as_deref(), Some("journal_carries_tax"));
    assert_eq!(
        words(&offer),
        "This journal carries tax; undo it with Correct"
    );

    let offer = undo_offer(&clerk, Some((Kind::Draft, draft)), false, &issued);
    assert_eq!(reason(&offer).as_deref(), Some("document_not_a_draft"));
    assert_eq!(words(&offer), "It was issued; use Correct");

    let offer = undo_offer(&clerk, Some((Kind::Journal, journal)), false, &plain);
    assert_eq!(reason(&offer).as_deref(), Some("missing_capability"));
    assert_eq!(words(&offer), "Undo needs permission to adjust journals");
    let offer = undo_offer(
        &clerk,
        Some((Kind::Dispute, Uuid::from_u128(13))),
        false,
        &plain,
    );
    assert_eq!(words(&offer), "Undo needs permission to record payments");
}

/// A compensation that someone else made never reads as this person's undo, and
/// one made under this undo's compensator key by this person does.
#[test]
fn only_this_persons_compensator_key_makes_an_undo_theirs() {
    let me = context(user(5), &["ledger:read"], &[]);
    let compensation = |kind: &str, id: u128, key: &str| Compensation {
        record_id: Uuid::from_u128(1),
        command_id: Some(Uuid::from_u128(2)),
        principal: Some((kind.to_string(), Uuid::from_u128(id))),
        key: Some(key.to_string()),
        at: None,
    };
    assert!(compensation("USER", 5, "k1:compensate").is_from_undo(&me, "k1"));
    assert!(!compensation("USER", 5, "k1:compensate").is_from_undo(&me, "k2"));
    assert!(!compensation("USER", 6, "k1:compensate").is_from_undo(&me, "k1"));
    assert!(!compensation("SERVICE_PRINCIPAL", 5, "k1:compensate").is_from_undo(&me, "k1"));
    assert!(!compensation("USER", 5, "k1").is_from_undo(&me, "k1"));
    let none = Compensation {
        record_id: Uuid::from_u128(1),
        command_id: None,
        principal: None,
        key: None,
        at: None,
    };
    assert!(!none.is_from_undo(&me, "k1"));
    assert_eq!(none.by(), None);
}

#[test]
fn a_cursor_round_trips_and_anything_else_is_refused() {
    let cursor = Cursor {
        micros: 1_700_000_000_123_456,
        approval_id: Uuid::from_u128(99),
    };
    assert_eq!(Cursor::parse(&cursor.encode()), Some(cursor));
    for bad in [
        "",
        "not-base64!",
        &URL_SAFE_NO_PAD.encode("1|not-a-uuid"),
        &URL_SAFE_NO_PAD.encode("x|"),
    ] {
        assert_eq!(Cursor::parse(bad), None, "{bad}");
    }
}

/// The key the compensator runs under fits the receipt column whenever the
/// undo's own key does not exceed what `undo` allows.
#[test]
fn the_compensator_key_is_the_clients_key_with_a_fixed_suffix() {
    assert_eq!(compensator_key("undo-1"), "undo-1:compensate");
    let longest =
        "k".repeat(crate::finance::commands::MAX_IDEMPOTENCY_KEY_LEN - COMPENSATE_SUFFIX.len());
    assert_eq!(
        compensator_key(&longest).len(),
        crate::finance::commands::MAX_IDEMPOTENCY_KEY_LEN
    );
}

/// The one definition of "done for you" names every condition of requirement
/// 1.2, so a loosened predicate fails here before it reaches a database.
#[test]
fn the_done_for_you_rule_names_every_condition_of_requirement_1_2() {
    for needle in [
        "a.request_channel = 'MCP'",
        "a.proposal_ref LIKE 'copilot:%'",
        "a.approver_spec->>'decider' = 'policy'",
        "s.actor->>'kind' = 'POLICY'",
        "pd.outcome = 'ALLOW'",
        "pd.command_type = a.operation",
        "pd.payload_digest = a.bound_digest",
        "r.state = 'SUCCEEDED'",
        "a.consumed_command_id",
    ] {
        assert!(ELIGIBLE.contains(needle), "{needle}");
    }
}
