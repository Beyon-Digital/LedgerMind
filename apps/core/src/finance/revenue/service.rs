//! The lane's command surface — typed commands dispatched through
//! `uow::execute` (receipt + effects + audit in one tx). Journal-posting
//! commands (billing execute, credit issue, recognition execute) declare
//! a `posting` scope so the UoW takes the period `FOR SHARE` guards in
//! the documented lock order before the handler runs.
//!
//! Capability map (fixed §8.1 vocabulary — see contract-impact.md):
//! - contract create/activate/modify/complete/cancel → `policy:manage`
//!   (a version IS an accounting-policy choice — the profile + posting
//!   accounts are its terms)
//! - billing execute + credit issue → `invoice:issue`
//! - recognition execute → `journal:adjust`
//! - schedule scan → `invoice:issue` and/or `journal:adjust` per kind; the
//!   worker, on its own channel, → `invoice:draft`
//! - `revenue.contract.position` aggregate → `report:export`

use std::sync::Arc;

use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::db::DbRegistry;
use crate::finance::authorization::{roles::capability, RequestChannel, ResolvedExecutionContext};
use crate::finance::commands::envelope::{CommandEnvelope, CommandTarget, PostingScope};
use crate::finance::commands::types::{BusinessId, NewEffect, OutcomeKind};
use crate::finance::commands::uow;
use crate::finance::commands::uow::Execution;
use crate::finance::jobs::queue::{self, NewJob};

use super::billing;
use super::contracts;
use super::error::RevenueError;
use super::jobs::{BillingExecuteHandler, RecognitionExecuteHandler};
use super::recognition;
use super::rows;
use super::types::*;

// ---------------------------------------------------------------------------
// Command-type vocabulary
// ---------------------------------------------------------------------------

pub const OP_CONTRACT_CREATE: &str = "revenue.contract.create";
pub const OP_CONTRACT_ACTIVATE: &str = "revenue.contract.activate";
pub const OP_CONTRACT_MODIFY: &str = "revenue.contract.modify";
pub const OP_CONTRACT_COMPLETE: &str = "revenue.contract.complete";
pub const OP_CONTRACT_CANCEL: &str = "revenue.contract.cancel";
pub const OP_BILLING_EXECUTE: &str = "revenue.billing.execute";
pub const OP_CREDIT_ISSUE: &str = "revenue.credit.issue";
pub const OP_RECOGNITION_EXECUTE: &str = "revenue.recognition.execute";
pub const OP_SCHEDULE_SCAN: &str = "revenue.schedule.scan";
pub const OP_CONTRACT_POSITION: &str = "revenue.contract.position";

const EFFECT_CONTRACT: &str = "REV_CONTRACT";
const EFFECT_VERSION: &str = "REV_CONTRACT_VERSION";
const EFFECT_BILLING: &str = "REV_BILLING_EVENT";
const EFFECT_OCCURRENCE: &str = "REV_RECOGNITION_OCCURRENCE";
const EFFECT_CREDIT: &str = "REV_CREDIT_EVENT";
const EFFECT_JOURNAL: &str = "BOOK_JOURNAL";
const EFFECT_JOB: &str = "JOB";

fn require(ctx: &ResolvedExecutionContext, cap: &str) -> Result<(), RevenueError> {
    if !ctx.has_capability(cap) {
        return Err(RevenueError::forbidden(format!("capability:{cap}")));
    }
    Ok(())
}

fn envelope(
    ctx: &ResolvedExecutionContext,
    operation: &str,
    idempotency_key: &str,
    payload: serde_json::Value,
    target: Option<CommandTarget>,
    posting: Option<PostingScope>,
    source_refs: Vec<crate::finance::commands::envelope::SourceRef>,
) -> CommandEnvelope {
    CommandEnvelope {
        command_type: operation.to_string(),
        contract_version: CONTRACT_V1,
        idempotency_key: idempotency_key.to_string(),
        entity_id: ctx.entity_id(),
        book_id: ctx.book_id(),
        target,
        payload,
        source_refs,
        correlation_id: ctx.correlation_id().map(str::to_string),
        causation_id: ctx.causation_id().map(str::to_string),
        approval_id: None,
        policy_revision: None,
        claim_id: None,
        posting,
    }
}

fn effect(kind: &str, key: String, book: Option<Uuid>, result_ref: Option<String>) -> NewEffect {
    NewEffect {
        effect_kind: kind.to_string(),
        effect_key: key,
        target_book_id: book,
        target: result_ref.clone(),
        request_digest: None,
        outcome: OutcomeKind::Succeeded,
        result_ref,
    }
}

fn bid(kind: &str, id: Uuid) -> BusinessId {
    BusinessId {
        kind: kind.to_string(),
        id: id.to_string(),
    }
}

fn money(d: &rust_decimal::Decimal) -> serde_json::Value {
    serde_json::Value::String(crate::render::format_money(d))
}

fn obligations_echo(obligations: &[ObligationSpec]) -> serde_json::Value {
    serde_json::json!(obligations
        .iter()
        .map(|o| {
            serde_json::json!({
                "obligation_key": o.obligation_key,
                "description": o.description,
                "allocated_price": o.allocated_price,
                "service_start": o.service_start.to_db_string(),
                "service_end": o.service_end.to_db_string(),
            })
        })
        .collect::<Vec<_>>())
}

fn billing_echo(schedule: &[BillingEventSpec]) -> serde_json::Value {
    serde_json::json!(schedule
        .iter()
        .map(|b| {
            serde_json::json!({
                "billing_date": b.billing_date.to_db_string(),
                "amount": b.amount,
                "document_ref": b.document_ref,
            })
        })
        .collect::<Vec<_>>())
}

fn versioned_result(o: &VersionedOutcome) -> serde_json::Value {
    serde_json::json!({
        "contract_id": o.contract_id.to_string(),
        "contract_version_id": o.contract_version_id.to_string(),
        "version_no": o.version_no,
        "obligations_created": o.obligations_created,
        "billing_events_created": o.billing_events_created,
        "occurrences_created": o.occurrences_created,
        "catchup_occurrence_id": o.catchup_occurrence_id.map(|u| u.to_string()),
        "catchup_amount": money(&o.catchup_amount),
        "billed_total": money(&o.billed_total),
        "recognized_total": money(&o.recognized_total),
    })
}

// ---------------------------------------------------------------------------
// contract lifecycle
// ---------------------------------------------------------------------------

/// `revenue.contract.create` — head + INITIAL version + materialized
/// billing/recognition schedules (PENDING). `policy:manage`.
pub async fn create_contract(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: CreateContractSpec,
) -> Result<Execution, RevenueError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let env = envelope(
        ctx,
        OP_CONTRACT_CREATE,
        idempotency_key,
        serde_json::json!({
            "code": spec.code,
            "party_id": spec.party_id.map(|u| u.to_string()),
            "currency": spec.currency,
            "recognition_profile": spec.recognition_profile,
            "transaction_price": spec.transaction_price,
            "obligations": obligations_echo(&spec.obligations),
            "billing_schedule": billing_echo(&spec.billing_schedule),
            "deferral_account_number": spec.deferral_account_number,
            "revenue_account_number": spec.revenue_account_number,
            "billing_account_number": spec.billing_account_number,
        }),
        None,
        None,
        spec.source_refs.clone(),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = contracts::create(tx, &inv.context, &inv, &spec).await?;
            Ok(uow::succeeded(
                versioned_result(&outcome),
                vec![
                    bid("REV_CONTRACT", outcome.contract_id),
                    bid("REV_CONTRACT_VERSION", outcome.contract_version_id),
                ],
                vec![
                    effect(
                        EFFECT_CONTRACT,
                        "contract:0".into(),
                        ctx_book(&inv),
                        Some(outcome.contract_id.to_string()),
                    ),
                    effect(
                        EFFECT_VERSION,
                        "version:0".into(),
                        ctx_book(&inv),
                        Some(outcome.contract_version_id.to_string()),
                    ),
                ],
            ))
        })
    })
    .await
    .map_err(RevenueError::from)
}

fn ctx_book(inv: &uow::Invocation) -> Option<Uuid> {
    inv.context.book_id()
}

/// `revenue.contract.activate` — DRAFT → ACTIVE. `policy:manage`.
pub async fn activate_contract(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ActivateSpec,
) -> Result<Execution, RevenueError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let env = envelope(
        ctx,
        OP_CONTRACT_ACTIVATE,
        idempotency_key,
        serde_json::json!({"contract_id": spec.contract_id.to_string()}),
        Some(CommandTarget {
            resource_kind: "rev_contract".into(),
            resource_id: spec.contract_id.to_string(),
            expected_version: None,
        }),
        None,
        vec![],
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let contract_id = contracts::activate(tx, &inv.context, &inv, &spec).await?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "contract_id": contract_id.to_string(),
                    "lifecycle": "ACTIVE",
                }),
                vec![bid("REV_CONTRACT", contract_id)],
                vec![effect(
                    EFFECT_CONTRACT,
                    "contract:0".into(),
                    ctx_book(&inv),
                    Some(contract_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(RevenueError::from)
}

/// `revenue.contract.modify` — write the next version under the selected
/// reviewed adjustment policy. `policy:manage`.
pub async fn modify_contract(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ModifySpec,
) -> Result<Execution, RevenueError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let env = envelope(
        ctx,
        OP_CONTRACT_MODIFY,
        idempotency_key,
        serde_json::json!({
            "contract_id": spec.contract_id.to_string(),
            "effective_date": spec.effective_date.to_db_string(),
            "modification_kind": spec.modification_kind,
            "recognition_profile": spec.recognition_profile,
            "transaction_price": spec.transaction_price,
            "obligations": obligations_echo(&spec.obligations),
            "billing_schedule": billing_echo(&spec.billing_schedule),
            "deferral_account_number": spec.deferral_account_number,
            "revenue_account_number": spec.revenue_account_number,
            "billing_account_number": spec.billing_account_number,
        }),
        Some(CommandTarget {
            resource_kind: "rev_contract".into(),
            resource_id: spec.contract_id.to_string(),
            expected_version: Some(spec.expected_version_no),
        }),
        None,
        spec.source_refs.clone(),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = contracts::modify(tx, &inv.context, &inv, &spec).await?;
            Ok(uow::succeeded(
                versioned_result(&outcome),
                vec![
                    bid("REV_CONTRACT", outcome.contract_id),
                    bid("REV_CONTRACT_VERSION", outcome.contract_version_id),
                ],
                vec![
                    effect(
                        EFFECT_CONTRACT,
                        "contract:0".into(),
                        ctx_book(&inv),
                        Some(outcome.contract_id.to_string()),
                    ),
                    effect(
                        EFFECT_VERSION,
                        "version:0".into(),
                        ctx_book(&inv),
                        Some(outcome.contract_version_id.to_string()),
                    ),
                ],
            ))
        })
    })
    .await
    .map_err(RevenueError::from)
}

/// `revenue.contract.complete` — ACTIVE → COMPLETED once settled.
/// `policy:manage`.
pub async fn complete_contract(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: CompleteSpec,
) -> Result<Execution, RevenueError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let env = envelope(
        ctx,
        OP_CONTRACT_COMPLETE,
        idempotency_key,
        serde_json::json!({"contract_id": spec.contract_id.to_string()}),
        Some(CommandTarget {
            resource_kind: "rev_contract".into(),
            resource_id: spec.contract_id.to_string(),
            expected_version: None,
        }),
        None,
        vec![],
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let contract_id = contracts::complete(tx, &inv.context, &inv, &spec).await?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "contract_id": contract_id.to_string(),
                    "lifecycle": "COMPLETED",
                }),
                vec![bid("REV_CONTRACT", contract_id)],
                vec![effect(
                    EFFECT_CONTRACT,
                    "contract:0".into(),
                    ctx_book(&inv),
                    Some(contract_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(RevenueError::from)
}

/// `revenue.contract.cancel` — bounded to a zero position.
/// `policy:manage`.
pub async fn cancel_contract(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: CancelSpec,
) -> Result<Execution, RevenueError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let env = envelope(
        ctx,
        OP_CONTRACT_CANCEL,
        idempotency_key,
        serde_json::json!({
            "contract_id": spec.contract_id.to_string(),
            "reason": spec.reason,
        }),
        Some(CommandTarget {
            resource_kind: "rev_contract".into(),
            resource_id: spec.contract_id.to_string(),
            expected_version: None,
        }),
        None,
        vec![],
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let contract_id = contracts::cancel(tx, &inv.context, &inv, &spec).await?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "contract_id": contract_id.to_string(),
                    "lifecycle": "CANCELLED",
                }),
                vec![bid("REV_CONTRACT", contract_id)],
                vec![effect(
                    EFFECT_CONTRACT,
                    "contract:0".into(),
                    ctx_book(&inv),
                    Some(contract_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(RevenueError::from)
}

// ---------------------------------------------------------------------------
// billing / credits / recognition
// ---------------------------------------------------------------------------

/// `revenue.billing.execute` — post one scheduled billing event.
/// `invoice:issue`. Declared posting scope takes the period guard.
pub async fn execute_billing(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ExecuteBillingSpec,
) -> Result<Execution, RevenueError> {
    require(ctx, capability::INVOICE_ISSUE)?;
    let env = envelope(
        ctx,
        OP_BILLING_EXECUTE,
        idempotency_key,
        serde_json::json!({
            "contract_id": spec.contract_id.to_string(),
            "billing_event_id": spec.billing_event_id.to_string(),
            "book_id": spec.book_id.to_string(),
            "accounting_date": spec.accounting_date.to_db_string(),
            "document_ref": spec.document_ref,
        }),
        Some(CommandTarget {
            resource_kind: "rev_billing_event".into(),
            resource_id: spec.billing_event_id.to_string(),
            expected_version: None,
        }),
        Some(PostingScope {
            accounting_date: spec.accounting_date,
            book_ids: vec![spec.book_id],
        }),
        vec![],
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = billing::execute_event(tx, &inv.context, &inv, &spec).await?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "billing_event_id": outcome.billing_event_id.to_string(),
                    "deduplicated": outcome.deduplicated,
                    "journal_id": outcome.journal_id.to_string(),
                    "journal_number": outcome.journal_number,
                    "billed_total": money(&outcome.billed_total),
                    "recognized_total": money(&outcome.recognized_total),
                }),
                vec![
                    bid("REV_CONTRACT", spec.contract_id),
                    bid("REV_BILLING_EVENT", outcome.billing_event_id),
                ],
                vec![
                    effect(
                        EFFECT_BILLING,
                        "billing:0".into(),
                        Some(spec.book_id),
                        Some(outcome.billing_event_id.to_string()),
                    ),
                    effect(
                        EFFECT_JOURNAL,
                        "journal:0".into(),
                        Some(spec.book_id),
                        Some(outcome.journal_id.to_string()),
                    ),
                ],
            ))
        })
    })
    .await
    .map_err(RevenueError::from)
}

/// `revenue.credit.issue` — immediate credit memo bounded by the
/// deferred position. `invoice:issue`.
pub async fn issue_credit(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: IssueCreditSpec,
) -> Result<Execution, RevenueError> {
    require(ctx, capability::INVOICE_ISSUE)?;
    let env = envelope(
        ctx,
        OP_CREDIT_ISSUE,
        idempotency_key,
        serde_json::json!({
            "contract_id": spec.contract_id.to_string(),
            "book_id": spec.book_id.to_string(),
            "credit_date": spec.credit_date.to_db_string(),
            "amount": spec.amount,
            "reason": spec.reason,
            "document_ref": spec.document_ref,
        }),
        Some(CommandTarget {
            resource_kind: "rev_contract".into(),
            resource_id: spec.contract_id.to_string(),
            expected_version: None,
        }),
        Some(PostingScope {
            accounting_date: spec.credit_date,
            book_ids: vec![spec.book_id],
        }),
        vec![],
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = billing::issue_credit(tx, &inv.context, &inv, &spec).await?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "credit_event_id": outcome.credit_event_id.to_string(),
                    "journal_id": outcome.journal_id.to_string(),
                    "journal_number": outcome.journal_number,
                    "amount": money(&outcome.amount),
                    "billed_total": money(&outcome.billed_total),
                    "recognized_total": money(&outcome.recognized_total),
                    "deferred_position": money(&outcome.deferred_position),
                }),
                vec![
                    bid("REV_CONTRACT", spec.contract_id),
                    bid("REV_CREDIT_EVENT", outcome.credit_event_id),
                ],
                vec![
                    effect(
                        EFFECT_CREDIT,
                        "credit:0".into(),
                        Some(spec.book_id),
                        Some(outcome.credit_event_id.to_string()),
                    ),
                    effect(
                        EFFECT_JOURNAL,
                        "journal:0".into(),
                        Some(spec.book_id),
                        Some(outcome.journal_id.to_string()),
                    ),
                ],
            ))
        })
    })
    .await
    .map_err(RevenueError::from)
}

/// `revenue.recognition.execute` — post one scheduled occurrence.
/// `journal:adjust`.
pub async fn execute_recognition(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ExecuteRecognitionSpec,
) -> Result<Execution, RevenueError> {
    require(ctx, capability::JOURNAL_ADJUST)?;
    let env = envelope(
        ctx,
        OP_RECOGNITION_EXECUTE,
        idempotency_key,
        serde_json::json!({
            "contract_id": spec.contract_id.to_string(),
            "occurrence_id": spec.occurrence_id.to_string(),
            "book_id": spec.book_id.to_string(),
            "accounting_date": spec.accounting_date.to_db_string(),
        }),
        Some(CommandTarget {
            resource_kind: "rev_recognition_occurrence".into(),
            resource_id: spec.occurrence_id.to_string(),
            expected_version: None,
        }),
        Some(PostingScope {
            accounting_date: spec.accounting_date,
            book_ids: vec![spec.book_id],
        }),
        vec![],
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = recognition::execute_occurrence(tx, &inv.context, &inv, &spec).await?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "occurrence_id": outcome.occurrence_id.to_string(),
                    "deduplicated": outcome.deduplicated,
                    "journal_id": outcome.journal_id.to_string(),
                    "journal_number": outcome.journal_number,
                    "billed_total": money(&outcome.billed_total),
                    "recognized_total": money(&outcome.recognized_total),
                }),
                vec![
                    bid("REV_CONTRACT", spec.contract_id),
                    bid("REV_RECOGNITION_OCCURRENCE", outcome.occurrence_id),
                ],
                vec![
                    effect(
                        EFFECT_OCCURRENCE,
                        "occurrence:0".into(),
                        Some(spec.book_id),
                        Some(outcome.occurrence_id.to_string()),
                    ),
                    effect(
                        EFFECT_JOURNAL,
                        "journal:0".into(),
                        Some(spec.book_id),
                        Some(outcome.journal_id.to_string()),
                    ),
                ],
            ))
        })
    })
    .await
    .map_err(RevenueError::from)
}

// ---------------------------------------------------------------------------
// schedule scan + position
// ---------------------------------------------------------------------------

/// `revenue.schedule.scan` — enqueue the due scheduled events as durable
/// jobs (dedupe-keyed per event — a re-scan converges). `invoice:issue`
/// covers billing rows, `journal:adjust` recognition rows; `ALL`
/// requires both.
///
/// The worker is enrolled as DATA_ENTRY and holds neither. A person with
/// `policy:manage` set the amounts, dates and accounts and activated the
/// contract; that is what lets its due entries post on their own, so the
/// worker needs only what lets it draft.
pub async fn scan_schedule(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ScanSpec,
) -> Result<Execution, RevenueError> {
    let want_billing = matches!(spec.kind.as_str(), "BILLING" | "ALL");
    let want_recognition = matches!(spec.kind.as_str(), "RECOGNITION" | "ALL");
    if !want_billing && !want_recognition {
        return Err(RevenueError::feature_unavailable(&spec.kind));
    }
    if ctx.channel() == RequestChannel::Worker {
        require(ctx, capability::INVOICE_DRAFT)?;
    } else {
        if want_billing {
            require(ctx, capability::INVOICE_ISSUE)?;
        }
        if want_recognition {
            require(ctx, capability::JOURNAL_ADJUST)?;
        }
    }
    let env = envelope(
        ctx,
        OP_SCHEDULE_SCAN,
        idempotency_key,
        serde_json::json!({
            "contract_id": spec.contract_id.map(|u| u.to_string()),
            "kind": spec.kind,
            "as_of": spec.as_of.to_db_string(),
            "enqueue": spec.enqueue,
        }),
        None,
        None,
        vec![],
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = run_scan(tx, &inv.context, &inv, &spec).await?;
            let mut effects = Vec::new();
            for (i, job_id) in outcome.1.iter().enumerate() {
                effects.push(effect(
                    EFFECT_JOB,
                    format!("job:{i}"),
                    None,
                    Some(job_id.to_string()),
                ));
            }
            let o = &outcome.0;
            Ok(uow::succeeded(
                serde_json::json!({
                    "billing_due": o.billing_due,
                    "recognition_due": o.recognition_due,
                    "jobs_enqueued": o.jobs_enqueued,
                }),
                spec.contract_id
                    .into_iter()
                    .map(|c| bid("REV_CONTRACT", c))
                    .collect(),
                effects,
            ))
        })
    })
    .await
    .map_err(RevenueError::from)
}

/// The scan's tx body — find due rows, enqueue execute jobs (dedupe-key
/// per event so a re-scan never enqueues a twin).
async fn run_scan(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &uow::Invocation,
    spec: &ScanSpec,
) -> Result<(ScanOutcome, Vec<Uuid>), RevenueError> {
    let mut billing_due = 0i64;
    let mut recognition_due = 0i64;
    let mut enqueued = Vec::new();
    if matches!(spec.kind.as_str(), "BILLING" | "ALL") {
        for due in rows::due_billing(tx, spec.contract_id, spec.as_of.naive()).await? {
            billing_due += 1;
            if !spec.enqueue {
                continue;
            }
            let job = NewJob {
                handler: BILLING_EXECUTE_HANDLER.to_string(),
                handler_version: HANDLER_V1,
                dedupe_key: format!("rev-billing-exec:{}", due.event.billing_event_id),
                input: serde_json::json!({
                    "contract_id": due.event.contract_id.to_string(),
                    "billing_event_id": due.event.billing_event_id.to_string(),
                    "accounting_date": due.event.billing_date.to_string(),
                }),
                entity_id: ctx.entity_id(),
                book_id: Some(due.book_id),
                command_id: Some(inv.command_id),
                effect_id: None,
                due_at: None,
                max_attempts: 8,
                correlation_id: inv.envelope.correlation_id.clone(),
                causation_id: Some(inv.command_id.to_string()),
            };
            let out = queue::enqueue(tx, &ctx.tenant_id(), &job).await?;
            if !out.deduplicated {
                enqueued.push(out.job_id);
            }
        }
    }
    if matches!(spec.kind.as_str(), "RECOGNITION" | "ALL") {
        for due in rows::due_occurrences(tx, spec.contract_id, spec.as_of.naive()).await? {
            recognition_due += 1;
            if !spec.enqueue {
                continue;
            }
            let job = NewJob {
                handler: RECOGNITION_EXECUTE_HANDLER.to_string(),
                handler_version: HANDLER_V1,
                dedupe_key: format!("rev-recognition-exec:{}", due.occurrence.occurrence_id),
                input: serde_json::json!({
                    "contract_id": due.occurrence.contract_id.to_string(),
                    "occurrence_id": due.occurrence.occurrence_id.to_string(),
                    "accounting_date": due.occurrence.recognition_date.to_string(),
                }),
                entity_id: ctx.entity_id(),
                book_id: Some(due.book_id),
                command_id: Some(inv.command_id),
                effect_id: None,
                due_at: None,
                max_attempts: 8,
                correlation_id: inv.envelope.correlation_id.clone(),
                causation_id: Some(inv.command_id.to_string()),
            };
            let out = queue::enqueue(tx, &ctx.tenant_id(), &job).await?;
            if !out.deduplicated {
                enqueued.push(out.job_id);
            }
        }
    }
    Ok((
        ScanOutcome {
            billing_due,
            recognition_due,
            jobs_enqueued: enqueued.len() as i64,
        },
        enqueued,
    ))
}

/// `revenue.contract.position` — the reconciliation read.
/// `report:export`.
pub async fn contract_position(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: PositionSpec,
) -> Result<Execution, RevenueError> {
    require(ctx, capability::REPORT_EXPORT)?;
    let env = envelope(
        ctx,
        OP_CONTRACT_POSITION,
        idempotency_key,
        serde_json::json!({"contract_id": spec.contract_id.to_string()}),
        Some(CommandTarget {
            resource_kind: "rev_contract".into(),
            resource_id: spec.contract_id.to_string(),
            expected_version: None,
        }),
        None,
        vec![],
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = contracts::position(tx, &inv.context, &spec).await?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "contract_id": outcome.contract_id.to_string(),
                    "version_no": outcome.version_no,
                    "lifecycle": outcome.lifecycle.as_str(),
                    "transaction_price": money(&outcome.transaction_price),
                    "billed_total": money(&outcome.billed_total),
                    "recognized_total": money(&outcome.recognized_total),
                    "deferred_position": money(&outcome.deferred_position),
                    "unbilled_consideration": money(&outcome.unbilled_consideration),
                    "pending_billing_count": outcome.pending_billing_count,
                    "pending_recognition_count": outcome.pending_recognition_count,
                    "reconciles": outcome.reconciles,
                }),
                vec![bid("REV_CONTRACT", outcome.contract_id)],
                vec![effect(
                    EFFECT_CONTRACT,
                    "contract:0".into(),
                    ctx_book(&inv),
                    Some(outcome.contract_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(RevenueError::from)
}

// ---------------------------------------------------------------------------
// job handler registration (controller wiring — registration.md)
// ---------------------------------------------------------------------------

/// Register the lane's durable job handlers. Called by the controller
/// when wiring the shared `jobs::Registry` (see registration.md).
pub fn register_jobs(
    registry: &mut crate::finance::jobs::worker::Registry,
    ctx: ResolvedExecutionContext,
) {
    registry.register(
        BILLING_EXECUTE_HANDLER,
        HANDLER_V1,
        Arc::new(BillingExecuteHandler::new(ctx.clone())),
    );
    registry.register(
        RECOGNITION_EXECUTE_HANDLER,
        HANDLER_V1,
        Arc::new(RecognitionExecuteHandler::new(ctx)),
    );
}
