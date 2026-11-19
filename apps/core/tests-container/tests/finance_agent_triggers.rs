//! Phase 2c-3: triggers as `agent_automations` rows (action `AGENT_RUN`).
//!
//! Proves, against real Postgres, that a trigger is turned on only by a
//! person who holds the capability and then acts as that person; that the
//! lifetime and per-day budgets are spent when a run is queued, under the row
//! lock, so concurrent events cannot overspend and a replayed event spends
//! nothing; that a DAILY trigger is dispatched as `agent.run` and an EVENT
//! trigger is never due; and that the existing tool automations are
//! unchanged.

mod common;
mod finance_harness;

#[allow(clippy::duplicate_mod)]
#[path = "finance_copilot_support.rs"]
mod sup;

use chrono::{Duration, NaiveDate, Utc};
use core_lib::finance::authorization::{self, RequestSelection, ResolvedExecutionContext};
use core_lib::finance::commands::uow::Execution;
use core_lib::finance::copilot::act_gate;
use core_lib::finance::copilot::enterprise::{
    activate_automation, admit_event, admit_event_on, cancel_automation, disable_automation,
    dispatch_due, get_automation, register_automation, suspend_automation, trigger_profile, ActionKind, Admit,
    ApprovalMode, EnterpriseError, NewAutomation, ScheduleKind, Trigger,
};
use core_lib::finance::copilot::reach::gate as reach_gate;
use serde_json::{json, Value};
use sup::sme_support::Fx;
use uuid::Uuid;

const FORBIDDEN: &str = "FORBIDDEN";
const VERSION_CONFLICT: &str = "VERSION_CONFLICT";
const IDEMPOTENCY_CONFLICT: &str = "IDEMPOTENCY_CONFLICT";

fn result_of(exec: &Execution) -> &Value {
    match exec {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => {
            receipt.result.as_ref().expect("receipt result")
        }
    }
}

fn automation_of(exec: &Execution) -> &Value {
    &result_of(exec)["automation"]
}

fn id_of(v: &Value) -> Uuid {
    Uuid::parse_str(v.as_str().expect("uuid string")).expect("uuid")
}

fn version_of(v: &Value) -> i64 {
    v["row_version"].as_i64().expect("row_version")
}

fn trigger_row(trigger: Trigger, name: &str, daily_cap: i64, max_runs: i32) -> NewAutomation {
    NewAutomation {
        name: name.to_string(),
        profile_id: trigger_profile(trigger).to_string(),
        worker_principal_id: None,
        book_id: None,
        schedule_kind: trigger.schedule_kind(),
        schedule: if trigger == Trigger::DailySweep {
            json!({"hour_utc": 3})
        } else {
            json!({})
        },
        action_kind: ActionKind::AgentRun,
        action: json!({"trigger": trigger.as_str(), "daily_cap": daily_cap}),
        approval_mode: ApprovalMode::Required,
        max_runs,
    }
}

async fn member(fx: &Fx, role: &str, scopes: &[&str]) -> (Uuid, ResolvedExecutionContext) {
    let user = sup::member_user(fx, role, scopes).await;
    let ctx = authorization::resolve_rest(
        &fx.harness.registry,
        &sup::member_tctx(fx, user, scopes),
        &RequestSelection {
            entity_id: Some(fx.entity_id),
            book_id: Some(fx.book_id),
            ..RequestSelection::default()
        },
    )
    .await
    .expect("member context");
    (user, ctx)
}

/// A second person who can manage policy and draft bills.
async fn manager(fx: &Fx) -> (Uuid, ResolvedExecutionContext) {
    member(
        fx,
        "COMPANY_OWNER",
        &["ledger:read", "ledger:write", "workspace:write"],
    )
    .await
}

async fn register(
    fx: &Fx,
    ctx: &ResolvedExecutionContext,
    new: &NewAutomation,
) -> Result<Value, EnterpriseError> {
    let key = format!("reg:{}:{}", new.name, Uuid::new_v4());
    register_automation(&fx.harness.registry, ctx, &key, new)
        .await
        .map(|e| automation_of(&e).clone())
}

async fn activate(
    fx: &Fx,
    ctx: &ResolvedExecutionContext,
    row: &Value,
) -> Result<Value, EnterpriseError> {
    activate_automation(
        &fx.harness.registry,
        ctx,
        &format!("act:{}", Uuid::new_v4()),
        id_of(&row["automation_id"]),
        version_of(row),
    )
    .await
    .map(|e| automation_of(&e).clone())
}

async fn suspend(
    fx: &Fx,
    ctx: &ResolvedExecutionContext,
    row: &Value,
) -> Result<Value, EnterpriseError> {
    suspend_automation(
        &fx.harness.registry,
        ctx,
        &format!("sus:{}", Uuid::new_v4()),
        id_of(&row["automation_id"]),
        version_of(row),
    )
    .await
    .map(|e| automation_of(&e).clone())
}

async fn reread(fx: &Fx, ctx: &ResolvedExecutionContext, row: &Value) -> Value {
    get_automation(&fx.harness.registry, ctx, id_of(&row["automation_id"]))
        .await
        .expect("read")
        .expect("row exists")
}

/// Offer one event in its own transaction, as a hook would.
async fn admit(
    fx: &Fx,
    trigger: Trigger,
    document_type: Option<&str>,
    key: &str,
    day: Option<NaiveDate>,
) -> Admit {
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    let input = json!({"subject": key});
    let out = match day {
        Some(d) => {
            admit_event_on(
                &ht.tx,
                &fx.tenant.tenant_id,
                &fx.entity_id,
                trigger,
                document_type,
                key,
                input,
                d,
            )
            .await
        }
        None => {
            admit_event(
                &ht.tx,
                &fx.tenant.tenant_id,
                &fx.entity_id,
                trigger,
                document_type,
                key,
                input,
            )
            .await
        }
    }
    .expect("admit");
    ht.commit().await.expect("commit");
    out
}

async fn jobs_for(fx: &Fx, handler: &str) -> i64 {
    sup::count_where(fx, "jobs", &format!("handler = '{handler}'")).await
}

async fn exec(fx: &Fx, sql: String) {
    sup::exec_sql(fx, sql).await;
}

/// A trigger registered and activated by the owner.
async fn active_trigger(
    fx: &Fx,
    trigger: Trigger,
    name: &str,
    daily_cap: i64,
    max_runs: i32,
) -> Value {
    let reg = register(
        fx,
        &fx.owner_ctx,
        &trigger_row(trigger, name, daily_cap, max_runs),
    )
    .await
    .expect("register");
    activate(fx, &fx.owner_ctx, &reg).await.expect("activate")
}

// ---------------------------------------------------------------------------
// Who may configure a trigger
// ---------------------------------------------------------------------------

#[tokio::test]
async fn only_a_person_with_the_capability_can_set_up_or_turn_on_a_trigger() {
    let Some(fx) = sup::sme_support::fixture("trig-gate").await else {
        return;
    };

    // No policy:manage: refused at register and at activate.
    let (_, clerk) = member(&fx, "DATA_ENTRY", &["ledger:read", "ledger:write"]).await;
    let err = register(
        &fx,
        &clerk,
        &trigger_row(Trigger::DailySweep, "clerk", 5, 100),
    )
    .await
    .expect_err("a clerk cannot register");
    assert_eq!(err.code(), FORBIDDEN);

    let row = register(
        &fx,
        &fx.owner_ctx,
        &trigger_row(Trigger::DocumentRegistered, "documents", 20, 100),
    )
    .await
    .expect("owner registers");
    assert_eq!(row["state"], "NEEDS_REVIEW");
    assert!(row["worker_principal_id"].is_null());
    assert!(row["run_as_user_id"].is_null());
    assert_eq!(
        activate(&fx, &clerk, &row).await.unwrap_err().code(),
        FORBIDDEN
    );

    // A service principal cannot activate, even a full-capability one.
    assert_eq!(
        activate(&fx, &fx.copilot_ctx, &row)
            .await
            .unwrap_err()
            .code(),
        FORBIDDEN
    );
    assert_eq!(
        reread(&fx, &fx.owner_ctx, &row).await["state"],
        "NEEDS_REVIEW"
    );

    // policy:manage without bill:draft: the document trigger needs both, at
    // register and at activate; the others need only policy:manage.
    let (_, policy_only) = member(&fx, "COMPANY_OWNER", &["ledger:read", "workspace:write"]).await;
    let err = register(
        &fx,
        &policy_only,
        &trigger_row(Trigger::DocumentRegistered, "documents-2", 20, 100),
    )
    .await
    .expect_err("no bill:draft");
    assert_eq!(err.code(), FORBIDDEN);
    assert_eq!(err.reason(), "capability:bill:draft");
    let err = activate(&fx, &policy_only, &row).await.unwrap_err();
    assert_eq!(err.code(), FORBIDDEN);
    assert_eq!(err.reason(), "capability:bill:draft");
    let sweep = register(
        &fx,
        &policy_only,
        &trigger_row(Trigger::DailySweep, "sweep", 1, 100),
    )
    .await
    .expect("a sweep needs only policy:manage");
    activate(&fx, &policy_only, &sweep)
        .await
        .expect("and so does turning it on");

    // The owner, a person with both, turns the document trigger on and the
    // trigger acts as that person.
    let on = activate(&fx, &fx.owner_ctx, &row)
        .await
        .expect("owner activates");
    assert_eq!(on["state"], "ACTIVE");
    assert_eq!(
        on["run_as_user_id"],
        fx.owner_ctx.principal().id().to_string()
    );
    assert!(
        on["next_due_at"].is_null(),
        "an event trigger has no due time"
    );
}

#[tokio::test]
async fn a_trigger_must_be_wellformed_and_names_no_worker() {
    let Some(fx) = sup::sme_support::fixture("trig-shape").await else {
        return;
    };
    let owner = &fx.owner_ctx;

    let mut with_worker = trigger_row(Trigger::BankImportCommitted, "w", 5, 10);
    with_worker.worker_principal_id = Some(fx.copilot_ctx.principal().id());
    assert_eq!(
        register(&fx, owner, &with_worker)
            .await
            .unwrap_err()
            .reason(),
        "worker_principal_not_allowed"
    );

    let mut bad_cap = trigger_row(Trigger::BankImportCommitted, "c", 5, 10);
    bad_cap.action = json!({"trigger": "BANK_IMPORT_COMMITTED", "daily_cap": 201});
    assert!(register(&fx, owner, &bad_cap).await.is_err());

    let mut assist = trigger_row(Trigger::DocumentRegistered, "a", 5, 10);
    assist.action = json!({"trigger": "DOCUMENT_REGISTERED", "daily_cap": 5, "assist": true});
    assert_eq!(
        register(&fx, owner, &assist).await.unwrap_err().reason(),
        "action_invalid:unknown_key:assist"
    );

    let mut bad_hour = trigger_row(Trigger::DailySweep, "h", 1, 10);
    bad_hour.schedule = json!({"hour_utc": 24});
    assert!(register(&fx, owner, &bad_hour).await.is_err());

    let mut wrong_schedule = trigger_row(Trigger::DailySweep, "s", 1, 10);
    wrong_schedule.schedule_kind = ScheduleKind::Event;
    wrong_schedule.schedule = json!({});
    assert!(register(&fx, owner, &wrong_schedule).await.is_err());

    let mut wrong_profile = trigger_row(Trigger::DocumentRegistered, "p", 5, 10);
    wrong_profile.profile_id = "agent.controller_reviewer".to_string();
    assert!(register(&fx, owner, &wrong_profile).await.is_err());

    // An approval mode of NONE is for read emissions only.
    let mut no_approval = trigger_row(Trigger::DailySweep, "n", 1, 10);
    no_approval.approval_mode = ApprovalMode::None;
    assert!(register(&fx, owner, &no_approval).await.is_err());

    // One live trigger of each kind per workspace entity, whatever its name.
    register(
        &fx,
        owner,
        &trigger_row(Trigger::BankImportCommitted, "bank", 5, 10),
    )
    .await
    .expect("first");
    let err = register(
        &fx,
        owner,
        &trigger_row(Trigger::BankImportCommitted, "bank-again", 5, 10),
    )
    .await
    .expect_err("second of the same kind");
    assert_eq!(err.code(), IDEMPOTENCY_CONFLICT);
    assert_eq!(
        err.reason(),
        "trigger_already_registered:BANK_IMPORT_COMMITTED"
    );
}

#[tokio::test]
async fn an_ai_call_cannot_register_or_activate_a_trigger() {
    // The same prefix exclusion that already covers automations: refused before
    // any evaluation, whatever any policy set says.
    for tail in ["register", "activate", "suspend", "disable", "cancel"] {
        let op = format!("agent.automation.{tail}");
        assert!(act_gate::excluded_reason(&op).is_some(), "{op}");
        assert!(reach_gate::offered_reason(&op).is_some(), "{op}");
    }
}

// ---------------------------------------------------------------------------
// The transitions
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_stale_version_conflicts_and_resuming_re_attributes_the_trigger() {
    let Some(fx) = sup::sme_support::fixture("trig-cas").await else {
        return;
    };
    let reg = register(
        &fx,
        &fx.owner_ctx,
        &trigger_row(Trigger::DocumentRegistered, "documents", 20, 100),
    )
    .await
    .expect("register");

    // A stale expected version is a conflict; nothing changed.
    let mut stale = reg.clone();
    stale["row_version"] = json!(version_of(&reg) + 7);
    assert_eq!(
        activate(&fx, &fx.owner_ctx, &stale)
            .await
            .unwrap_err()
            .code(),
        VERSION_CONFLICT
    );
    assert_eq!(
        reread(&fx, &fx.owner_ctx, &reg).await["state"],
        "NEEDS_REVIEW"
    );

    let on = activate(&fx, &fx.owner_ctx, &reg).await.expect("activate");
    assert_eq!(
        on["run_as_user_id"],
        fx.owner_ctx.principal().id().to_string()
    );

    // Pausing keeps who it acted as; a different person turning it back on
    // becomes the person it acts as.
    let paused = suspend(&fx, &fx.owner_ctx, &on).await.expect("suspend");
    assert_eq!(paused["state"], "SUSPENDED");
    assert_eq!(paused["run_as_user_id"], on["run_as_user_id"]);
    let (other_user, other) = manager(&fx).await;
    let resumed = activate(&fx, &other, &paused)
        .await
        .expect("resume by another");
    assert_eq!(resumed["state"], "ACTIVE");
    assert_eq!(resumed["run_as_user_id"], other_user.to_string());
    assert_ne!(resumed["run_as_user_id"], on["run_as_user_id"]);

    // A paused trigger admits nothing.
    let paused_again = suspend(&fx, &other, &resumed).await.expect("suspend again");
    assert_eq!(
        admit(
            &fx,
            Trigger::DocumentRegistered,
            Some("RECEIPT"),
            "doc-paused",
            None
        )
        .await,
        Admit::NotSubscribed
    );
    assert_eq!(jobs_for(&fx, "agent.run").await, 0);

    // Cancelling frees the kind for a fresh registration.
    cancel_automation(
        &fx.harness.registry,
        &fx.owner_ctx,
        "cancel-1",
        id_of(&paused_again["automation_id"]),
        version_of(&paused_again),
    )
    .await
    .expect("cancel");
    register(
        &fx,
        &fx.owner_ctx,
        &trigger_row(Trigger::DocumentRegistered, "documents-new", 20, 100),
    )
    .await
    .expect("a new document trigger after the cancelled one");
}

// ---------------------------------------------------------------------------
// Spending the budgets when a run is queued
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_day_queues_its_cap_then_one_refusal_that_is_recorded_once() {
    let Some(fx) = sup::sme_support::fixture("trig-cap").await else {
        return;
    };
    let on = active_trigger(&fx, Trigger::BankImportCommitted, "bank", 3, 100).await;
    let id = id_of(&on["automation_id"]);
    let day = Utc::now().date_naive();

    let mut enqueued = 0;
    for n in 0..3 {
        match admit(
            &fx,
            Trigger::BankImportCommitted,
            None,
            &format!("bank-{n}"),
            Some(day),
        )
        .await
        {
            Admit::Enqueued {
                automation_id,
                exhausted,
                ..
            } => {
                assert_eq!(automation_id, id);
                assert!(!exhausted);
                enqueued += 1;
            }
            other => panic!("expected a queued run, got {other:?}"),
        }
    }
    assert_eq!(enqueued, 3);
    assert_eq!(jobs_for(&fx, "agent.run").await, 3);

    // The fourth and fifth are over the day's cap: refused, nothing queued, the
    // refusal recorded once for the day.
    for n in 3..5 {
        assert_eq!(
            admit(
                &fx,
                Trigger::BankImportCommitted,
                None,
                &format!("bank-{n}"),
                Some(day)
            )
            .await,
            Admit::OverDailyCap { automation_id: id }
        );
    }
    assert_eq!(jobs_for(&fx, "agent.run").await, 3);
    assert_eq!(
        sup::count_where(
            &fx,
            "command_audit_events",
            &format!(
                "operation = 'agent.run.admit' AND outcome = 'DENIED' \
                 AND idempotency_key = 'over_cap:{id}:{day}' AND channel = 'TRIGGER' \
                 AND error_code = 'OVER_DAILY_CAP'"
            )
        )
        .await,
        1
    );

    // The row records the day's count, and the job carries the automation and
    // the trigger the worker finds its authority from.
    let row = reread(&fx, &fx.owner_ctx, &on).await;
    assert_eq!(row["runs_today"], 3);
    assert_eq!(row["runs_count"], 3);
    assert_eq!(row["runs_day"], day.to_string());
    assert_eq!(row["state"], "ACTIVE");
    assert_eq!(
        sup::count_where(
            &fx,
            "jobs",
            &format!(
                "handler = 'agent.run' AND input->>'automation_id' = '{id}' \
                 AND input->>'kind' = 'BANK_IMPORT_COMMITTED' AND state = 'QUEUED'"
            )
        )
        .await,
        3
    );

    // The next day has its own cap, the lifetime count carries on.
    let tomorrow = day + Duration::days(1);
    assert!(matches!(
        admit(
            &fx,
            Trigger::BankImportCommitted,
            None,
            "bank-next-day",
            Some(tomorrow)
        )
        .await,
        Admit::Enqueued { .. }
    ));
    let row = reread(&fx, &fx.owner_ctx, &on).await;
    assert_eq!(row["runs_today"], 1);
    assert_eq!(row["runs_count"], 4);
    assert_eq!(row["runs_day"], tomorrow.to_string());
}

#[tokio::test]
async fn a_replayed_event_spends_nothing_and_never_conflicts() {
    let Some(fx) = sup::sme_support::fixture("trig-dup").await else {
        return;
    };
    let on = active_trigger(&fx, Trigger::BankImportCommitted, "bank", 1, 100).await;
    let day = Utc::now().date_naive();

    let first = admit(
        &fx,
        Trigger::BankImportCommitted,
        None,
        "import-1",
        Some(day),
    )
    .await;
    let Admit::Enqueued { job_id, .. } = first else {
        panic!("first event queues a run: {first:?}");
    };
    // The cap (1) is spent, but the same event again is a duplicate, answered
    // before the budget and with the original job.
    assert_eq!(
        admit(
            &fx,
            Trigger::BankImportCommitted,
            None,
            "import-1",
            Some(day)
        )
        .await,
        Admit::Duplicate { job_id }
    );
    let row = reread(&fx, &fx.owner_ctx, &on).await;
    assert_eq!(
        (row["runs_count"].as_i64(), row["runs_today"].as_i64()),
        (Some(1), Some(1))
    );
    // A different event is over the cap, and is not recorded as a duplicate.
    assert!(matches!(
        admit(
            &fx,
            Trigger::BankImportCommitted,
            None,
            "import-2",
            Some(day)
        )
        .await,
        Admit::OverDailyCap { .. }
    ));
    assert_eq!(jobs_for(&fx, "agent.run").await, 1);
}

#[tokio::test]
async fn the_lifetime_budget_exhausts_the_trigger_exactly_at_max_runs() {
    let Some(fx) = sup::sme_support::fixture("trig-life").await else {
        return;
    };
    let on = active_trigger(&fx, Trigger::BankImportCommitted, "bank", 50, 2).await;
    let day = Utc::now().date_naive();

    let Admit::Enqueued { exhausted, .. } =
        admit(&fx, Trigger::BankImportCommitted, None, "life-1", Some(day)).await
    else {
        panic!("first run queues");
    };
    assert!(!exhausted);
    let Admit::Enqueued { exhausted, .. } =
        admit(&fx, Trigger::BankImportCommitted, None, "life-2", Some(day)).await
    else {
        panic!("second run queues");
    };
    assert!(exhausted, "the last run of the budget exhausts the trigger");
    let row = reread(&fx, &fx.owner_ctx, &on).await;
    assert_eq!(row["state"], "EXHAUSTED");
    assert_eq!(row["runs_count"], 2);

    assert_eq!(
        admit(&fx, Trigger::BankImportCommitted, None, "life-3", Some(day)).await,
        Admit::NotSubscribed
    );
    assert_eq!(jobs_for(&fx, "agent.run").await, 2);
    // Exhausted is terminal: it cannot be turned back on.
    assert!(activate(&fx, &fx.owner_ctx, &row).await.is_err());
}

#[tokio::test]
async fn a_spent_disabled_or_cancelled_trigger_is_replaced_by_a_new_one_never_revived() {
    let Some(fx) = sup::sme_support::fixture("trig-replace").await else {
        return;
    };
    let owner = &fx.owner_ctx;
    let day = Utc::now().date_naive();

    // Spend the whole lifetime budget: EXHAUSTED is terminal and cannot be
    // cancelled, so it must not hold the kind's slot.
    let spent = active_trigger(&fx, Trigger::DocumentRegistered, "documents", 50, 1).await;
    admit(&fx, Trigger::DocumentRegistered, None, "spent-1", Some(day)).await;
    let spent = reread(&fx, owner, &spent).await;
    assert_eq!(spent["state"], "EXHAUSTED");
    let err = cancel_automation(
        &fx.harness.registry,
        owner,
        "cancel-spent",
        id_of(&spent["automation_id"]),
        version_of(&spent),
    )
    .await
    .expect_err("a spent trigger cannot be cancelled");
    assert_eq!(err.code(), FORBIDDEN);

    // The old name is retired: it is not a replay of the dead row.
    let err = register(
        &fx,
        owner,
        &trigger_row(Trigger::DocumentRegistered, "documents", 50, 1),
    )
    .await
    .expect_err("a spent trigger's name is retired");
    assert_eq!(err.code(), IDEMPOTENCY_CONFLICT);
    assert_eq!(err.reason(), "automation_name_retired:documents");

    // A new name registers and turns on; events reach it, not the spent row.
    let second = active_trigger(&fx, Trigger::DocumentRegistered, "documents 2", 50, 5).await;
    assert_eq!(second["state"], "ACTIVE");
    assert!(matches!(
        admit(&fx, Trigger::DocumentRegistered, None, "spent-2", Some(day)).await,
        Admit::Enqueued { .. }
    ));
    assert_eq!(reread(&fx, owner, &second).await["runs_count"], 1);
    assert_eq!(reread(&fx, owner, &spent).await["runs_count"], 1);

    // While the new one can still run, another of the kind is refused.
    let err = register(
        &fx,
        owner,
        &trigger_row(Trigger::DocumentRegistered, "documents 3", 50, 5),
    )
    .await
    .expect_err("one live trigger per kind");
    assert_eq!(
        err.reason(),
        "trigger_already_registered:DOCUMENT_REGISTERED"
    );

    // A disabled trigger can never be activated, so it frees the slot too.
    let bank = register(
        &fx,
        owner,
        &trigger_row(Trigger::BankImportCommitted, "bank", 5, 10),
    )
    .await
    .expect("bank");
    let disabled = disable_automation(
        &fx.harness.registry,
        owner,
        "disable-bank",
        id_of(&bank["automation_id"]),
        version_of(&bank),
    )
    .await
    .expect("disable");
    assert_eq!(automation_of(&disabled)["state"], "DISABLED");
    assert!(activate(&fx, owner, automation_of(&disabled))
        .await
        .is_err());
    let bank2 = register(
        &fx,
        owner,
        &trigger_row(Trigger::BankImportCommitted, "bank 2", 5, 10),
    )
    .await
    .expect("a disabled trigger does not block a new one");
    activate(&fx, owner, &bank2).await.expect("activate");

    // The disabled row keeps its name, which stays retired.
    let err = register(
        &fx,
        owner,
        &trigger_row(Trigger::BankImportCommitted, "bank", 5, 10),
    )
    .await
    .expect_err("a disabled trigger's name is retired");
    assert_eq!(err.reason(), "automation_name_retired:bank");
}

#[tokio::test]
async fn an_event_for_a_trigger_that_is_not_on_is_not_subscribed() {
    let Some(fx) = sup::sme_support::fixture("trig-off").await else {
        return;
    };
    // Registered but never turned on (NEEDS_REVIEW), and a kind never set up.
    register(
        &fx,
        &fx.owner_ctx,
        &trigger_row(Trigger::BankImportCommitted, "bank", 5, 10),
    )
    .await
    .expect("register");
    for (trigger, key) in [
        (Trigger::BankImportCommitted, "off-1"),
        (Trigger::DocumentRegistered, "off-2"),
    ] {
        assert_eq!(
            admit(&fx, trigger, Some("RECEIPT"), key, None).await,
            Admit::NotSubscribed
        );
    }
    assert_eq!(jobs_for(&fx, "agent.run").await, 0);
}

#[tokio::test]
async fn a_document_trigger_limited_to_some_kinds_ignores_the_others_without_spending() {
    let Some(fx) = sup::sme_support::fixture("trig-kinds").await else {
        return;
    };
    let mut row = trigger_row(Trigger::DocumentRegistered, "documents", 5, 10);
    row.action = json!({"trigger": "DOCUMENT_REGISTERED", "daily_cap": 5,
                        "document_types": ["SUPPLIER_BILL"]});
    let reg = register(&fx, &fx.owner_ctx, &row).await.expect("register");
    let on = activate(&fx, &fx.owner_ctx, &reg).await.expect("activate");

    for (kind, key) in [(Some("RECEIPT"), "kind-1"), (None, "kind-2")] {
        assert_eq!(
            admit(&fx, Trigger::DocumentRegistered, kind, key, None).await,
            Admit::Filtered
        );
    }
    assert!(matches!(
        admit(
            &fx,
            Trigger::DocumentRegistered,
            Some("SUPPLIER_BILL"),
            "kind-3",
            None
        )
        .await,
        Admit::Enqueued { .. }
    ));
    let row = reread(&fx, &fx.owner_ctx, &on).await;
    assert_eq!(row["runs_count"], 1);
    assert_eq!(jobs_for(&fx, "agent.run").await, 1);
}

#[tokio::test]
async fn concurrent_events_cannot_spend_the_same_budget_twice() {
    let Some(fx) = sup::sme_support::fixture("trig-race").await else {
        return;
    };
    let on = active_trigger(&fx, Trigger::BankImportCommitted, "bank", 3, 100).await;
    let id = id_of(&on["automation_id"]);
    let day = Utc::now().date_naive();

    // Six events at once, each in its own transaction on its own connection.
    let event = |key: &'static str| admit(&fx, Trigger::BankImportCommitted, None, key, Some(day));
    let (a, b, c, d, e, f) = tokio::join!(
        event("race-0"),
        event("race-1"),
        event("race-2"),
        event("race-3"),
        event("race-4"),
        event("race-5"),
    );
    let outcomes = [a, b, c, d, e, f];
    let queued = outcomes
        .iter()
        .filter(|o| matches!(o, Admit::Enqueued { .. }))
        .count();
    let refused = outcomes
        .iter()
        .filter(|o| matches!(o, Admit::OverDailyCap { automation_id } if *automation_id == id))
        .count();
    assert_eq!((queued, refused), (3, 3), "{outcomes:?}");
    assert_eq!(jobs_for(&fx, "agent.run").await, 3);
    let row = reread(&fx, &fx.owner_ctx, &on).await;
    assert_eq!(row["runs_today"], 3);
    assert_eq!(row["runs_count"], 3);
    // One recorded refusal for the day, however many were refused.
    assert_eq!(
        sup::count_where(
            &fx,
            "command_audit_events",
            &format!("operation = 'agent.run.admit' AND idempotency_key = 'over_cap:{id}:{day}'")
        )
        .await,
        1
    );
}

// ---------------------------------------------------------------------------
// The clock-driven kind and the existing kinds
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_daily_trigger_is_dispatched_as_agent_run_and_event_triggers_never_are() {
    let Some(fx) = sup::sme_support::fixture("trig-daily").await else {
        return;
    };
    let worker = &fx.copilot_ctx;

    // An event trigger and a tool automation alongside.
    let event = active_trigger(&fx, Trigger::BankImportCommitted, "bank", 5, 10).await;
    assert!(event["next_due_at"].is_null());

    let daily = active_trigger(&fx, Trigger::DailySweep, "sweep", 1, 5).await;
    let id = id_of(&daily["automation_id"]);
    let next = daily["next_due_at"].as_str().expect("daily has a due time");
    let next = chrono::DateTime::parse_from_rfc3339(next)
        .unwrap()
        .with_timezone(&Utc);
    assert!(next > Utc::now());
    assert!(next - Utc::now() <= Duration::days(1));
    assert_eq!(chrono::Timelike::hour(&next), 3);

    // Not due yet: nothing is emitted, and the event trigger is never selected.
    assert!(dispatch_due(&fx.harness.registry, worker, 16)
        .await
        .unwrap()
        .is_empty());

    // Make the daily trigger due (a typed API only ever advances it).
    let due_day = (Utc::now() - Duration::seconds(1)).date_naive();
    exec(
        &fx,
        format!(
            "UPDATE {} SET next_due_at = NOW() - interval '1 second', \
             row_version = row_version + 1 WHERE automation_id = '{id}'",
            fx.tenant.table("agent_automations")
        ),
    )
    .await;
    let emitted = dispatch_due(&fx.harness.registry, worker, 16)
        .await
        .unwrap();
    assert_eq!(emitted.len(), 1);
    assert_eq!(emitted[0].automation_id, id);
    assert!(!emitted[0].deduplicated);

    // It is an `agent.run` job keyed by the day it was due, never an
    // `agent.automation.run`.
    assert_eq!(jobs_for(&fx, "agent.run").await, 1);
    assert_eq!(jobs_for(&fx, "agent.automation.run").await, 0);
    assert_eq!(
        sup::count_where(
            &fx,
            "jobs",
            &format!(
                "handler = 'agent.run' AND dedupe_key = 'agent.run:daily:{id}:{due_day}' \
                 AND input->>'kind' = 'DAILY_SWEEP' AND input->>'date' = '{due_day}' \
                 AND input->>'automation_id' = '{id}'"
            )
        )
        .await,
        1
    );
    let row = reread(&fx, &fx.owner_ctx, &daily).await;
    assert_eq!(row["runs_count"], 1);
    assert_eq!(row["runs_today"], 1);
    assert_eq!(row["state"], "ACTIVE");
    let advanced = chrono::DateTime::parse_from_rfc3339(row["next_due_at"].as_str().unwrap())
        .unwrap()
        .with_timezone(&Utc);
    assert!(advanced > Utc::now());
    assert_eq!(chrono::Timelike::hour(&advanced), 3);

    // The same due day again is the same job: nothing is spent.
    exec(
        &fx,
        format!(
            "UPDATE {} SET next_due_at = '{due_day} 03:00:00+00', \
             row_version = row_version + 1 WHERE automation_id = '{id}'",
            fx.tenant.table("agent_automations")
        ),
    )
    .await;
    let again = dispatch_due(&fx.harness.registry, worker, 16)
        .await
        .unwrap();
    assert_eq!(again.len(), 1);
    assert!(again[0].deduplicated);
    assert_eq!(jobs_for(&fx, "agent.run").await, 1);
    assert_eq!(reread(&fx, &fx.owner_ctx, &daily).await["runs_count"], 1);
}

#[tokio::test]
async fn a_tool_automation_still_dispatches_as_before() {
    let Some(fx) = sup::sme_support::fixture("trig-legacy").await else {
        return;
    };
    // A read automation with a worker principal, due immediately.
    let new = NewAutomation {
        name: "ap-aging-scan".to_string(),
        profile_id: "agent.ap_specialist".to_string(),
        worker_principal_id: Some(fx.copilot_ctx.principal().id()),
        book_id: None,
        schedule_kind: ScheduleKind::Interval,
        schedule: json!({"every_secs": 3600, "anchor_at": "2026-06-01T00:00:00Z"}),
        action_kind: ActionKind::ToolRead,
        action: json!({"tool_id": "sme.ap_aging", "args": {"as_of": "2026-07-01"}}),
        approval_mode: ApprovalMode::None,
        max_runs: 4,
    };
    // A tool automation without a worker principal is refused: only an agent
    // run acts as a person.
    let mut missing = new.clone();
    missing.worker_principal_id = None;
    assert_eq!(
        register(&fx, &fx.owner_ctx, &missing)
            .await
            .unwrap_err()
            .reason(),
        "worker_principal_required"
    );
    let reg = register(&fx, &fx.owner_ctx, &new).await.expect("register");
    assert_eq!(
        reg["worker_principal_id"],
        fx.copilot_ctx.principal().id().to_string()
    );
    let on = activate(&fx, &fx.owner_ctx, &reg).await.expect("activate");
    assert!(
        on["run_as_user_id"].is_null(),
        "only an agent run records a run-as person"
    );

    let emitted = dispatch_due(&fx.harness.registry, &fx.copilot_ctx, 16)
        .await
        .unwrap();
    assert_eq!(emitted.len(), 1);
    assert_eq!(emitted[0].run_seq, 1);
    assert_eq!(jobs_for(&fx, "agent.automation.run").await, 1);
    assert_eq!(jobs_for(&fx, "agent.run").await, 0);
}
