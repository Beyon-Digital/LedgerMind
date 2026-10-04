//! E05 commands — the two-sided authorized-intent lifecycle, each side on
//! its own plane (ADR-07: no distributed transaction; the counterpart
//! learns through the durable outbox/inbox channel).
//!
//! Every entry point is a normal P06 command on THIS entity's plane:
//! - `intercompany.operation.prepare` records the shared intent —
//!   `journal:post`.
//! - `intercompany.operation.commit` posts the origin's journal and
//!   stages `ic.intent.v1` in the SAME transaction — `journal:post`.
//! - `intercompany.counterpart.accept` — the receiving entity's OWN
//!   principal posts its side under the bound counterpart-acceptance
//!   approval — `journal:post` + verify/consume binding. The sender's
//!   context is never consulted on this plane.
//! - `intercompany.counterpart.reject` records a decided rejection —
//!   `journal:post`, the bound approval must be REJECTED/EXPIRED.
//! - `intercompany.operation.compensation_required` / `.compensate` —
//!   `journal:adjust`, the SECOND-actor halves of partial-failure
//!   recovery (the preparer can never self-resolve).
//! - `intercompany.operation.reconcile` — `payment:reconcile`.

use chrono::Utc;
use sea_orm::ConnectionTrait;
use serde_json::json;
use uuid::Uuid;

use crate::db::registry::DbRegistry;
use crate::db::routing::{self, Target};
use crate::finance::authorization::{
    capability, open_routing_target, verify_execution_binding, ResolvedExecutionContext,
};
use crate::finance::commands::envelope::{CommandEnvelope, CommandTarget, PostingScope};
use crate::finance::commands::types::{BusinessId, NewEffect, OutcomeKind};
use crate::finance::commands::uow::{self, Execution};
use crate::finance::context::entity::get_entity_profile;
use crate::finance::jobs::outbox;
use crate::finance::jobs::outbox::NewOutboxEvent;
use crate::finance::workflow::approval;
use crate::finance::workflow::types::{NewWorkItem, ObservedFacts};
use crate::finance::workflow::workitem;
use crate::render::format_money;

use super::error::IcError;
use super::rows;
use super::saga;
use super::types::*;

fn require(ctx: &ResolvedExecutionContext, cap: &str) -> Result<(), IcError> {
    if !ctx.has_capability(cap) {
        return Err(IcError::forbidden(format!("capability:{cap}")));
    }
    Ok(())
}

fn envelope(
    ctx: &ResolvedExecutionContext,
    operation: &str,
    idempotency_key: &str,
    payload: serde_json::Value,
    target: Option<CommandTarget>,
    approval_id: Option<Uuid>,
    posting: Option<PostingScope>,
) -> CommandEnvelope {
    CommandEnvelope {
        command_type: operation.to_string(),
        contract_version: CONTRACT_V1,
        idempotency_key: idempotency_key.to_string(),
        entity_id: ctx.entity_id(),
        book_id: ctx.book_id(),
        target,
        payload,
        source_refs: vec![],
        correlation_id: ctx.correlation_id().map(str::to_string),
        causation_id: ctx.causation_id().map(str::to_string),
        approval_id,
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

fn bid(kind: &str, id: impl std::fmt::Display) -> BusinessId {
    BusinessId {
        kind: kind.to_string(),
        id: id.to_string(),
    }
}

fn target_for(entity_id: &Uuid, correlation_id: &str) -> CommandTarget {
    CommandTarget {
        resource_kind: "ic_operations".to_string(),
        resource_id: rows::operation_id(entity_id, correlation_id).to_string(),
        expected_version: None,
    }
}

/// The digest the counterpart-acceptance approval binds — the would-be
/// `counterpart.accept` envelope with `approval_id = None`. Both the
/// inbox handler (requesting) and the service (verifying) compute it
/// through the same helper — identical bytes or no binding.
pub fn accept_bound_digest(
    ctx: &ResolvedExecutionContext,
    correlation_id: &str,
    intent_digest: &str,
) -> String {
    let env = envelope(
        ctx,
        command::COUNTERPART_ACCEPT,
        "",
        json!({
            "correlation_id": correlation_id,
            "intent_digest": intent_digest,
        }),
        Some(target_for(&ctx.entity_id(), correlation_id)),
        None,
        None,
    );
    env.payload_digest()
}

/// Read-side transaction helper — mirrors the fx lane (routing open +
/// execution-binding verification inside the tenant tx).
async fn with_tenant_tx<T, F>(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    f: F,
) -> Result<T, IcError>
where
    T: 'static,
    F: 'static
        + Send
        + for<'c> FnOnce(
            &'c sea_orm::DatabaseTransaction,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<T, IcError>> + Send + 'c>,
        >,
{
    let target: Target = open_routing_target(registry, ctx.route())
        .await
        .map_err(IcError::from)?;
    let owned = ctx.clone();
    routing::with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move {
            verify_execution_binding(tx, &owned)
                .await
                .map_err(IcError::from)?;
            f(tx).await
        })
    })
    .await
}

/// Stage a lane event on the `intercompany` channel — the durable
/// counterpart hop. Event key = the receiver's dedupe identity.
#[allow(clippy::too_many_arguments)]
async fn stage_event(
    tx: &sea_orm::DatabaseTransaction,
    entity_id: &Uuid,
    event_type: &str,
    correlation_id: &str,
    command_id: Uuid,
    aggregate_id: Uuid,
    aggregate_version: i64,
    payload: serde_json::Value,
) -> Result<Uuid, IcError> {
    outbox::stage(
        tx,
        &NewOutboxEvent {
            event_key: saga::event_key(event_type, correlation_id),
            event_type: event_type.to_string(),
            contract_version: CONTRACT_V1 as i32,
            command_id: Some(command_id),
            effect_id: None,
            entity_id: *entity_id,
            aggregate_kind: Some("ic_operations".to_string()),
            aggregate_id: Some(aggregate_id),
            aggregate_version: Some(aggregate_version),
            payload,
            payload_ref: None,
            available_at: None,
            channels: vec![CHANNEL.to_string()],
            max_attempts: 8,
        },
    )
    .await
    .map_err(IcError::from)
}

/// A pending-counterpart work item — half-committed operations are
/// visible, never hidden (§14.5).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn file_work_item(
    tx: &sea_orm::DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    book_id: Option<Uuid>,
    item_type: &str,
    operation_id: Uuid,
    source_version: i64,
    correlation_id: &str,
    title_key: &str,
    reason: Option<String>,
    required: bool,
) -> Result<Uuid, IcError> {
    let (item, _dup) = workitem::create(
        tx,
        ctx,
        &NewWorkItem {
            item_type: item_type.to_string(),
            book_id,
            source_kind: Some("ic_operations".to_string()),
            source_id: Some(operation_id.to_string()),
            source_version: Some(source_version),
            title_key: title_key.to_string(),
            safe_parameters: json!({
                "correlation_id": correlation_id,
            }),
            reason_code: reason,
            priority: 50,
            due_at: None,
            queue: "finance".to_string(),
            available_actions: json!([]),
            blocked_reasons: json!([]),
            evidence_refs: json!([]),
            required,
            dedupe_key: format!("ic:{item_type}:{correlation_id}"),
        },
    )
    .await
    .map_err(IcError::from)?;
    Ok(item.work_item_id)
}

// ---------------------------------------------------------------------------
// intercompany.operation.prepare — record the shared intent (PREPARED).
// ---------------------------------------------------------------------------

/// `intercompany.operation.prepare` — `journal:post`. The counterpart is
/// checked on the catalog (same organization + ACTIVE + a tenant route);
/// nothing is posted yet and no event is staged — commit does both in
/// one transaction.
pub async fn prepare_operation(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: &PrepareSpec,
) -> Result<Execution, IcError> {
    require(ctx, capability::JOURNAL_POST)?;
    saga::check_intent_material(&ctx.entity_id(), spec)?;
    let book_id = ctx
        .book_id()
        .ok_or_else(|| IcError::forbidden("book_required"))?;
    let counterpart_tenant =
        saga::counterpart_tenant(registry, &ctx.entity_id(), &spec.counterpart_entity_id).await?;
    let intent_digest = intent_digest_of(&ctx.entity_id(), spec);
    let material = saga::intent_material(&ctx.entity_id(), spec);

    let env = envelope(
        ctx,
        command::OPERATION_PREPARE,
        idempotency_key,
        json!({
            "correlation_id": spec.correlation_id,
            "counterpart_entity_id": spec.counterpart_entity_id.to_string(),
            "transaction_currency": spec.transaction_currency,
            "transaction_amount": format_money(&spec.transaction_amount),
            "accounting_date": spec.accounting_date.to_db_string(),
            "intent_digest": intent_digest,
        }),
        Some(target_for(&ctx.entity_id(), &spec.correlation_id)),
        None,
        None,
    );
    let spec = spec.clone();
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let (operation_id, _) = rows::insert(
                tx,
                &inv.context.entity_id(),
                &rows::NewOperation {
                    correlation_id: spec.correlation_id.clone(),
                    recorded_side: RecordedSide::Origin,
                    counterpart_entity_id: spec.counterpart_entity_id,
                    counterpart_tenant_id: counterpart_tenant,
                    operation_kind: OperationKind::Transfer,
                    transaction_currency: spec.transaction_currency.clone(),
                    transaction_amount: spec.transaction_amount,
                    accounting_date: spec.accounting_date,
                    book_id,
                    debit_role: spec.side_a.debit_role.clone(),
                    credit_role: spec.side_a.credit_role.clone(),
                    rate_version_id: spec.side_a.rate_version_id,
                    state: SagaState::Prepared,
                    intent_digest: intent_digest.clone(),
                    prepared_by: inv.context.principal().id(),
                    prepared_command_id: inv.command_id,
                    approval_id: None,
                    // The counterpart treatment rides in `detail` — the
                    // intent payload at commit rebuilds from it verbatim.
                    detail: json!({
                        "intent": material,
                        "side_b": saga::treatment_json(&spec.side_b),
                    }),
                },
            )
            .await
            .map_err(IcError::into_command)?;
            let result = json!({
                "operation_id": operation_id.to_string(),
                "correlation_id": spec.correlation_id,
                "state": SagaState::Prepared.as_str(),
                "intent_digest": intent_digest,
                "recorded_side": "A",
            });
            Ok(uow::succeeded(
                result,
                vec![bid(effect::IC_OPERATION, operation_id)],
                vec![effect(
                    effect::IC_OPERATION,
                    "ic-operation:0".into(),
                    Some(book_id),
                    Some(operation_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(IcError::from)
}

/// The stored counterpart treatment on this plane's row (`detail.side_*`).
fn stored_treatment(row: &IcOperation) -> SideTreatment {
    SideTreatment {
        debit_role: row.debit_role.clone(),
        credit_role: row.credit_role.clone(),
        rate_version_id: row.rate_version_id,
    }
}

/// Rebuild the `PrepareSpec` view this plane recorded (origin rows hold
/// `detail.intent` + `detail.side_b`; counterpart rows hold the decoded
/// intent + their own `detail.side_b`).
fn spec_from_material(row: &IcOperation) -> Result<PrepareSpec, IcError> {
    let intent = &row.detail["intent"];
    let side = |k: &str| -> Result<SideTreatment, IcError> {
        let t = &intent["side_a"];
        let side_b = &intent["side_b"];
        let pick = if k == "a" { t } else { side_b };
        Ok(SideTreatment {
            debit_role: pick["debit_role"]
                .as_str()
                .ok_or_else(|| IcError::dependency("side_role_decode"))?
                .to_string(),
            credit_role: pick["credit_role"]
                .as_str()
                .ok_or_else(|| IcError::dependency("side_role_decode"))?
                .to_string(),
            rate_version_id: pick["rate_version_id"]
                .as_str()
                .and_then(|s| Uuid::parse_str(s).ok()),
        })
    };
    Ok(PrepareSpec {
        correlation_id: row.correlation_id.clone(),
        counterpart_entity_id: row.counterpart_entity_id,
        transaction_currency: row.transaction_currency.clone(),
        transaction_amount: row.transaction_amount,
        accounting_date: row.accounting_date,
        side_a: side("a")?,
        side_b: side("b")?,
    })
}

// ---------------------------------------------------------------------------
// intercompany.operation.commit — post side A + stage the intent (one tx).
// ---------------------------------------------------------------------------

/// `intercompany.operation.commit` — `journal:post`. The journal commit
/// and the `ic.intent.v1` outbox row commit in ONE transaction: the
/// counterpart never sees a journal without its intent (and vice versa).
/// A pending-counterpart work item keeps the half-committed group visible.
pub async fn commit_side_a(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    correlation_id: &str,
) -> Result<Execution, IcError> {
    require(ctx, capability::JOURNAL_POST)?;
    // Pre-read for the posting scope — the period guard for the recorded
    // accounting date is taken by the UoW before the handler runs.
    let (book_id, accounting_date) = read_scope(registry, ctx, correlation_id).await?;
    let correlation = correlation_id.to_string();
    let env = envelope(
        ctx,
        command::OPERATION_COMMIT,
        idempotency_key,
        json!({ "correlation_id": correlation_id }),
        Some(target_for(&ctx.entity_id(), correlation_id)),
        None,
        Some(PostingScope {
            accounting_date,
            book_ids: vec![book_id],
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let row = rows::for_update(tx, &inv.context.entity_id(), &correlation)
                .await
                .map_err(IcError::into_command)?
                .ok_or_else(|| IcError::not_found("ic_operation", &correlation).into_command())?;
            if row.recorded_side != RecordedSide::Origin {
                return Err(IcError::forbidden("not_origin_side").into_command());
            }
            if row.state != SagaState::Prepared {
                return Err(IcError::forbidden(format!(
                    "state_not_prepared:{}",
                    row.state.as_str()
                ))
                .into_command());
            }
            let profile = get_entity_profile(tx, inv.context.entity_id())
                .await
                .map_err(IcError::from)
                .map_err(IcError::into_command)?
                .ok_or_else(|| IcError::dependency("entity_profile_missing").into_command())?;
            let tx_ccy = crate::finance::context::CurrencyCode::parse(&row.transaction_currency)
                .map_err(IcError::from)
                .map_err(IcError::into_command)?;
            let plan = saga::side_plan(
                tx,
                &inv.context.entity_id(),
                &row.book_id,
                &profile.functional_currency,
                &tx_ccy,
                &row.transaction_amount,
                &row.accounting_date,
                &stored_treatment(&row),
            )
            .await
            .map_err(IcError::into_command)?;
            let (journal_id, journal_number) =
                crate::finance::commercial::documents::posting::commit_journal(
                    tx,
                    &inv,
                    row.book_id,
                    &row.accounting_date,
                    &format!("IC {correlation} — origin side"),
                    plan.lines,
                    "side-a",
                )
                .await
                .map_err(IcError::from)
                .map_err(IcError::into_command)?;

            let spec = spec_from_material(&row).map_err(IcError::into_command)?;
            let payload = saga::intent_payload(
                &row,
                &inv.context.entity_id(),
                &inv.context.tenant_id(),
                &spec,
            );
            let event_id = stage_event(
                tx,
                &inv.context.entity_id(),
                event::INTENT,
                &correlation,
                inv.command_id,
                row.operation_id,
                row.row_version + 1,
                payload,
            )
            .await
            .map_err(IcError::into_command)?;
            let work_item_id = file_work_item(
                tx,
                &inv.context,
                Some(row.book_id),
                work::COUNTERPART_PENDING,
                row.operation_id,
                row.row_version + 1,
                &correlation,
                "ic.counterpart_pending",
                None,
                false,
            )
            .await
            .map_err(IcError::into_command)?;
            rows::transition(
                tx,
                &row,
                SagaState::SideACommitted,
                &rows::TransitionPatch {
                    committed_journal_id: Some(journal_id),
                    committed_command_id: Some(inv.command_id),
                    committed_at: Some(Utc::now()),
                    detail_merge: Some(json!({
                        "committed": {
                            "journal_number": journal_number,
                            "functional_amount": format_money(&plan.functional_amount),
                            "functional_currency": profile.functional_currency.as_str(),
                            "conversion": plan.conversion,
                        },
                    })),
                    ..Default::default()
                },
            )
            .await
            .map_err(IcError::into_command)?;

            let result = json!({
                "operation_id": row.operation_id.to_string(),
                "state": SagaState::SideACommitted.as_str(),
                "journal_id": journal_id.to_string(),
                "journal_number": journal_number,
                "event_id": event_id.to_string(),
                "work_item_id": work_item_id.to_string(),
            });
            Ok(uow::succeeded(
                result,
                vec![
                    bid(effect::IC_OPERATION, row.operation_id),
                    bid(effect::JOURNAL, journal_id),
                ],
                vec![
                    effect(
                        effect::IC_OPERATION,
                        "ic-operation:0".into(),
                        Some(row.book_id),
                        Some(row.operation_id.to_string()),
                    ),
                    effect(
                        effect::JOURNAL,
                        "journal:0".into(),
                        Some(row.book_id),
                        Some(journal_id.to_string()),
                    ),
                    effect(
                        effect::OUTBOX_EVENT,
                        "outbox:0".into(),
                        Some(row.book_id),
                        Some(event_id.to_string()),
                    ),
                    effect(
                        effect::WORK_ITEM,
                        "work-item:0".into(),
                        Some(row.book_id),
                        Some(work_item_id.to_string()),
                    ),
                ],
            ))
        })
    })
    .await
    .map_err(IcError::from)
}

async fn read_scope(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    correlation_id: &str,
) -> Result<(Uuid, crate::finance::context::AccountingDate), IcError> {
    let correlation = correlation_id.to_string();
    let entity = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = rows::by_correlation(tx, &entity, &correlation)
                .await?
                .ok_or_else(|| IcError::not_found("ic_operation", &correlation))?;
            Ok((row.book_id, row.accounting_date))
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// intercompany.counterpart.accept — the receiving side's own authorized
// acceptance under its bound approval (SIDE_B_COMMITTED).
// ---------------------------------------------------------------------------

/// `intercompany.counterpart.accept` — `journal:post` on the RECEIVING
/// entity's plane. The envelope binds `approval_id`; `verify_binding`
/// re-checks scope + digest + state + TTL + single-use + the bound
/// row-version inside this transaction; `consume_binding` stamps it
/// single-use. Sender context never enters this path — the approver's
/// delegation is B-side authority.
pub async fn accept_counterpart(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    correlation_id: &str,
    intent_digest: &str,
    approval_id: Uuid,
) -> Result<Execution, IcError> {
    require(ctx, capability::JOURNAL_POST)?;
    let (book_id, accounting_date) = read_scope(registry, ctx, correlation_id).await?;
    let env = envelope(
        ctx,
        command::COUNTERPART_ACCEPT,
        idempotency_key,
        json!({
            "correlation_id": correlation_id,
            "intent_digest": intent_digest,
            "approval_id": approval_id.to_string(),
        }),
        Some(target_for(&ctx.entity_id(), correlation_id)),
        Some(approval_id),
        Some(PostingScope {
            accounting_date,
            book_ids: vec![book_id],
        }),
    );
    let bound = accept_bound_digest(ctx, correlation_id, intent_digest);
    let intent_digest_owned = intent_digest.to_string();
    let correlation = correlation_id.to_string();
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let row = rows::for_update(tx, &inv.context.entity_id(), &correlation)
                .await
                .map_err(IcError::into_command)?
                .ok_or_else(|| IcError::not_found("ic_operation", &correlation).into_command())?;
            if row.recorded_side != RecordedSide::Counterpart {
                return Err(IcError::forbidden("not_counterpart_side").into_command());
            }
            if row.intent_digest != intent_digest_owned {
                return Err(IcError::forbidden("intent_digest_mismatch").into_command());
            }
            // The bound approval first: scope + digest + APPROVED + TTL +
            // single-use + observed row-version. A replayed accept hits
            // the consumed-approval gate (APPROVAL_STALE) before the
            // already-advanced row state masks it.
            let approval = approval::verify_binding(
                tx,
                &inv.context,
                &inv,
                &approval_id,
                &bound,
                &ObservedFacts {
                    source_version: Some(row.row_version),
                    beneficiary_revision: None,
                },
            )
            .await
            .map_err(|e| IcError::from(e).into_command())?;
            if row.approval_id != Some(approval.approval_id) {
                return Err(IcError::forbidden("approval_not_bound_to_row").into_command());
            }
            if row.state != SagaState::PendingAcceptance {
                return Err(IcError::forbidden(format!(
                    "state_not_pending:{}",
                    row.state.as_str()
                ))
                .into_command());
            }

            let profile = get_entity_profile(tx, inv.context.entity_id())
                .await
                .map_err(IcError::from)
                .map_err(IcError::into_command)?
                .ok_or_else(|| IcError::dependency("entity_profile_missing").into_command())?;
            let tx_ccy = crate::finance::context::CurrencyCode::parse(&row.transaction_currency)
                .map_err(IcError::from)
                .map_err(IcError::into_command)?;
            let plan = saga::side_plan(
                tx,
                &inv.context.entity_id(),
                &row.book_id,
                &profile.functional_currency,
                &tx_ccy,
                &row.transaction_amount,
                &row.accounting_date,
                &stored_treatment(&row),
            )
            .await
            .map_err(IcError::into_command)?;
            let (journal_id, journal_number) =
                crate::finance::commercial::documents::posting::commit_journal(
                    tx,
                    &inv,
                    row.book_id,
                    &row.accounting_date,
                    &format!("IC {correlation} — counterpart side"),
                    plan.lines,
                    "side-b",
                )
                .await
                .map_err(IcError::from)
                .map_err(IcError::into_command)?;
            approval::consume_binding(tx, &inv.context, &inv, &approval)
                .await
                .map_err(|e| IcError::from(e).into_command())?;

            let payload = saga::committed_payload(
                &row,
                &journal_id,
                &journal_number,
                &plan.functional_amount,
                profile.functional_currency.as_str(),
                &inv.command_id,
            );
            let event_id = stage_event(
                tx,
                &inv.context.entity_id(),
                event::COMMITTED,
                &correlation,
                inv.command_id,
                row.operation_id,
                row.row_version + 1,
                payload,
            )
            .await
            .map_err(IcError::into_command)?;
            rows::transition(
                tx,
                &row,
                SagaState::SideBCommitted,
                &rows::TransitionPatch {
                    committed_journal_id: Some(journal_id),
                    committed_command_id: Some(inv.command_id),
                    committed_at: Some(Utc::now()),
                    detail_merge: Some(json!({
                        "committed": {
                            "journal_number": journal_number,
                            "functional_amount": format_money(&plan.functional_amount),
                            "functional_currency": profile.functional_currency.as_str(),
                            "conversion": plan.conversion,
                        },
                    })),
                    ..Default::default()
                },
            )
            .await
            .map_err(IcError::into_command)?;

            let result = json!({
                "operation_id": row.operation_id.to_string(),
                "state": SagaState::SideBCommitted.as_str(),
                "journal_id": journal_id.to_string(),
                "journal_number": journal_number,
                "event_id": event_id.to_string(),
                "approval_id": approval_id.to_string(),
            });
            Ok(uow::succeeded(
                result,
                vec![
                    bid(effect::IC_OPERATION, row.operation_id),
                    bid(effect::JOURNAL, journal_id),
                ],
                vec![
                    effect(
                        effect::IC_OPERATION,
                        "ic-operation:0".into(),
                        Some(row.book_id),
                        Some(row.operation_id.to_string()),
                    ),
                    effect(
                        effect::JOURNAL,
                        "journal:0".into(),
                        Some(row.book_id),
                        Some(journal_id.to_string()),
                    ),
                    effect(
                        effect::OUTBOX_EVENT,
                        "outbox:0".into(),
                        Some(row.book_id),
                        Some(event_id.to_string()),
                    ),
                ],
            ))
        })
    })
    .await
    .map_err(IcError::from)
}

// ---------------------------------------------------------------------------
// intercompany.counterpart.reject — record the decided rejection.
// ---------------------------------------------------------------------------

/// `intercompany.counterpart.reject` — `journal:post` on the RECEIVING
/// plane. The decision itself always flows through `decide_approval` —
/// this command only records its saga consequence (REJECTED + the durable
/// `ic.rejected.v1` event back to the origin). The approval row must be
/// REJECTED or EXPIRED and bound to this exact intent.
pub async fn reject_counterpart(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    correlation_id: &str,
    intent_digest: &str,
    approval_id: Uuid,
) -> Result<Execution, IcError> {
    require(ctx, capability::JOURNAL_POST)?;
    let env = envelope(
        ctx,
        command::COUNTERPART_REJECT,
        idempotency_key,
        json!({
            "correlation_id": correlation_id,
            "intent_digest": intent_digest,
            "approval_id": approval_id.to_string(),
        }),
        Some(target_for(&ctx.entity_id(), correlation_id)),
        None,
        None,
    );
    let bound = accept_bound_digest(ctx, correlation_id, intent_digest);
    let correlation = correlation_id.to_string();
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let row = rows::for_update(tx, &inv.context.entity_id(), &correlation)
                .await
                .map_err(IcError::into_command)?
                .ok_or_else(|| IcError::not_found("ic_operation", &correlation).into_command())?;
            if row.recorded_side != RecordedSide::Counterpart {
                return Err(IcError::forbidden("not_counterpart_side").into_command());
            }
            if row.state != SagaState::PendingAcceptance {
                return Err(IcError::forbidden(format!(
                    "state_not_pending:{}",
                    row.state.as_str()
                ))
                .into_command());
            }
            // The approval must exist on this plane, bound to THIS accept
            // intent, and already decided REJECTED/EXPIRED — a live or
            // unbound approval cannot drive a rejection.
            let approval = approval::get_for_update(tx, &approval_id)
                .await
                .map_err(|e| IcError::from(e).into_command())?
                .ok_or_else(|| IcError::not_found("approvals", approval_id).into_command())?;
            if approval.entity_id != inv.context.entity_id()
                || approval.book_id != inv.context.book_id()
            {
                return Err(IcError::forbidden("approval_scope_mismatch").into_command());
            }
            if approval.bound_digest != bound {
                return Err(IcError::forbidden("approval_digest_mismatch").into_command());
            }
            let decided = matches!(
                approval.state,
                crate::finance::workflow::types::ApprovalState::Rejected
                    | crate::finance::workflow::types::ApprovalState::Expired
            );
            if !decided {
                return Err(IcError::forbidden("approval_not_decided").into_command());
            }
            let reason = approval
                .decision_reason
                .clone()
                .unwrap_or_else(|| "counterpart_declined".to_string());
            let payload = saga::rejected_payload(&row, &approval_id, &reason);
            let event_id = stage_event(
                tx,
                &inv.context.entity_id(),
                event::REJECTED,
                &correlation,
                inv.command_id,
                row.operation_id,
                row.row_version + 1,
                payload,
            )
            .await
            .map_err(IcError::into_command)?;
            rows::transition(
                tx,
                &row,
                SagaState::Rejected,
                &rows::TransitionPatch {
                    detail_merge: Some(json!({
                        "rejection": {
                            "approval_id": approval_id.to_string(),
                            "reason": reason,
                        },
                    })),
                    ..Default::default()
                },
            )
            .await
            .map_err(IcError::into_command)?;
            let result = json!({
                "operation_id": row.operation_id.to_string(),
                "state": SagaState::Rejected.as_str(),
                "event_id": event_id.to_string(),
            });
            Ok(uow::succeeded(
                result,
                vec![bid(effect::IC_OPERATION, row.operation_id)],
                vec![
                    effect(
                        effect::IC_OPERATION,
                        "ic-operation:0".into(),
                        Some(row.book_id),
                        Some(row.operation_id.to_string()),
                    ),
                    effect(
                        effect::OUTBOX_EVENT,
                        "outbox:0".into(),
                        Some(row.book_id),
                        Some(event_id.to_string()),
                    ),
                ],
            ))
        })
    })
    .await
    .map_err(IcError::from)
}

// ---------------------------------------------------------------------------
// Compensation path — a side that failed after the other committed is
// marked by a second actor, then compensated by an authorized new
// accounting effect (never a deletion).
// ---------------------------------------------------------------------------

/// `intercompany.operation.compensation_required` — `journal:adjust`,
/// separation of duties: the preparing principal may not mark their own
/// operation. The mark files the required compensation WorkItem.
pub async fn mark_compensation_required(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    correlation_id: &str,
    failure_code: &str,
) -> Result<Execution, IcError> {
    require(ctx, capability::JOURNAL_ADJUST)?;
    let env = envelope(
        ctx,
        command::OPERATION_MARK_COMPENSATION,
        idempotency_key,
        json!({
            "correlation_id": correlation_id,
            "failure_code": failure_code,
        }),
        Some(target_for(&ctx.entity_id(), correlation_id)),
        None,
        None,
    );
    let correlation = correlation_id.to_string();
    let code = failure_code.to_string();
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let row = rows::for_update(tx, &inv.context.entity_id(), &correlation)
                .await
                .map_err(IcError::into_command)?
                .ok_or_else(|| {
                    IcError::not_found("ic_operation", &correlation).into_command()
                })?;
            if row.recorded_side != RecordedSide::Origin {
                return Err(IcError::forbidden("not_origin_side").into_command());
            }
            if row.state != SagaState::SideACommitted {
                return Err(IcError::forbidden(format!(
                    "state_not_side_a_committed:{}",
                    row.state.as_str()
                ))
                .into_command());
            }
            if inv.context.principal().id() == row.prepared_by {
                return Err(IcError::forbidden("sod:self_resolution").into_command());
            }
            let work_item_id = file_work_item(
                tx,
                &inv.context,
                Some(row.book_id),
                work::COMPENSATION_REQUIRED,
                row.operation_id,
                row.row_version + 1,
                &correlation,
                "ic.compensation_required",
                Some(code.clone()),
                true,
            )
            .await
            .map_err(IcError::into_command)?;
            rows::transition(
                tx,
                &row,
                SagaState::CompensationRequired,
                &rows::TransitionPatch {
                    failure_code: Some(code.clone()),
                    failure_reason: Some("counterpart leg failed after origin commit".into()),
                    detail_merge: Some(json!({
                        "failure": { "code": code, "marked_command_id": inv.command_id.to_string() },
                    })),
                    ..Default::default()
                },
            )
            .await
            .map_err(IcError::into_command)?;
            let result = json!({
                "operation_id": row.operation_id.to_string(),
                "state": SagaState::CompensationRequired.as_str(),
                "failure_code": code,
                "work_item_id": work_item_id.to_string(),
            });
            Ok(uow::succeeded(
                result,
                vec![bid(effect::IC_OPERATION, row.operation_id)],
                vec![
                    effect(
                        effect::IC_OPERATION,
                        "ic-operation:0".into(),
                        Some(row.book_id),
                        Some(row.operation_id.to_string()),
                    ),
                    effect(
                        effect::WORK_ITEM,
                        "work-item:0".into(),
                        Some(row.book_id),
                        Some(work_item_id.to_string()),
                    ),
                ],
            ))
        })
    })
    .await
    .map_err(IcError::from)
}

/// `intercompany.operation.compensate` — `journal:adjust`, a second
/// authorized actor (never the preparer) posts the MIRROR journal as a
/// new accounting effect — the committed side is never deleted. Stages
/// `ic.compensated.v1` toward the counterpart and resolves the operation's
/// open work items.
pub async fn compensate_operation(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    correlation_id: &str,
) -> Result<Execution, IcError> {
    require(ctx, capability::JOURNAL_ADJUST)?;
    let (book_id, accounting_date) = read_scope(registry, ctx, correlation_id).await?;
    let env = envelope(
        ctx,
        command::OPERATION_COMPENSATE,
        idempotency_key,
        json!({ "correlation_id": correlation_id }),
        Some(target_for(&ctx.entity_id(), correlation_id)),
        None,
        Some(PostingScope {
            accounting_date,
            book_ids: vec![book_id],
        }),
    );
    let correlation = correlation_id.to_string();
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let row = rows::for_update(tx, &inv.context.entity_id(), &correlation)
                .await
                .map_err(IcError::into_command)?
                .ok_or_else(|| IcError::not_found("ic_operation", &correlation).into_command())?;
            if row.recorded_side != RecordedSide::Origin {
                return Err(IcError::forbidden("not_origin_side").into_command());
            }
            if row.state != SagaState::CompensationRequired {
                return Err(IcError::forbidden(format!(
                    "state_not_compensation_required:{}",
                    row.state.as_str()
                ))
                .into_command());
            }
            if inv.context.principal().id() == row.prepared_by {
                return Err(IcError::forbidden("sod:self_compensation").into_command());
            }
            let original = row
                .committed_journal_id
                .ok_or_else(|| IcError::dependency("compensation_without_commit").into_command())?;
            let lines = saga::mirror_plan(tx, &original)
                .await
                .map_err(IcError::into_command)?;
            let (journal_id, journal_number) =
                crate::finance::commercial::documents::posting::commit_journal(
                    tx,
                    &inv,
                    row.book_id,
                    &row.accounting_date,
                    &format!("IC {correlation} — compensation (mirror of committed side)"),
                    lines,
                    "compensation",
                )
                .await
                .map_err(IcError::from)
                .map_err(IcError::into_command)?;
            let payload = saga::compensated_payload(&row, &inv.context.tenant_id(), &journal_id);
            let event_id = stage_event(
                tx,
                &inv.context.entity_id(),
                event::COMPENSATED,
                &correlation,
                inv.command_id,
                row.operation_id,
                row.row_version + 1,
                payload,
            )
            .await
            .map_err(IcError::into_command)?;
            rows::transition(
                tx,
                &row,
                SagaState::Compensated,
                &rows::TransitionPatch {
                    compensation_journal_id: Some(journal_id),
                    compensation_command_id: Some(inv.command_id),
                    detail_merge: Some(json!({
                        "compensation": {
                            "journal_number": journal_number,
                            "mirrored_journal_id": original.to_string(),
                        },
                    })),
                    ..Default::default()
                },
            )
            .await
            .map_err(IcError::into_command)?;
            workitem::resolve_source_items(
                tx,
                "ic_operations",
                &row.operation_id.to_string(),
                "COMPENSATED",
                inv.command_id,
            )
            .await
            .map_err(|e| IcError::from(e).into_command())?;

            let result = json!({
                "operation_id": row.operation_id.to_string(),
                "state": SagaState::Compensated.as_str(),
                "compensation_journal_id": journal_id.to_string(),
                "journal_number": journal_number,
                "event_id": event_id.to_string(),
            });
            Ok(uow::succeeded(
                result,
                vec![
                    bid(effect::IC_OPERATION, row.operation_id),
                    bid(effect::JOURNAL, journal_id),
                ],
                vec![
                    effect(
                        effect::IC_OPERATION,
                        "ic-operation:0".into(),
                        Some(row.book_id),
                        Some(row.operation_id.to_string()),
                    ),
                    effect(
                        effect::JOURNAL,
                        "journal:compensation".into(),
                        Some(row.book_id),
                        Some(journal_id.to_string()),
                    ),
                    effect(
                        effect::OUTBOX_EVENT,
                        "outbox:0".into(),
                        Some(row.book_id),
                        Some(event_id.to_string()),
                    ),
                ],
            ))
        })
    })
    .await
    .map_err(IcError::from)
}

// ---------------------------------------------------------------------------
// intercompany.operation.reconcile — the durable confirmation.
// ---------------------------------------------------------------------------

/// `intercompany.operation.reconcile` — `payment:reconcile`. Requires the
/// counterpart's committed fact (the `ic.committed.v1` payload recorded
/// on this row's detail); reconciling a partial group is denied. Stages
/// `ic.reconciled.v1` back to the counterpart.
pub async fn reconcile_operation(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    correlation_id: &str,
) -> Result<Execution, IcError> {
    require(ctx, capability::PAYMENT_RECONCILE)?;
    let env = envelope(
        ctx,
        command::OPERATION_RECONCILE,
        idempotency_key,
        json!({ "correlation_id": correlation_id }),
        Some(target_for(&ctx.entity_id(), correlation_id)),
        None,
        None,
    );
    let correlation = correlation_id.to_string();
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let row = rows::for_update(tx, &inv.context.entity_id(), &correlation)
                .await
                .map_err(IcError::into_command)?
                .ok_or_else(|| IcError::not_found("ic_operation", &correlation).into_command())?;
            if row.recorded_side != RecordedSide::Origin {
                return Err(IcError::forbidden("not_origin_side").into_command());
            }
            if row.state != SagaState::SideBCommitted {
                return Err(IcError::forbidden(format!(
                    "state_not_side_b_committed:{}",
                    row.state.as_str()
                ))
                .into_command());
            }
            let counterpart_journal = row.detail["counterpart"]["journal_id"]
                .as_str()
                .and_then(|s| Uuid::parse_str(s).ok())
                .ok_or_else(|| IcError::dependency("counterpart_journal_missing"))
                .map_err(IcError::into_command)?;
            let payload =
                saga::reconciled_payload(&row, &inv.context.tenant_id(), &counterpart_journal);
            let event_id = stage_event(
                tx,
                &inv.context.entity_id(),
                event::RECONCILED,
                &correlation,
                inv.command_id,
                row.operation_id,
                row.row_version + 1,
                payload,
            )
            .await
            .map_err(IcError::into_command)?;
            rows::transition(
                tx,
                &row,
                SagaState::Reconciled,
                &rows::TransitionPatch {
                    detail_merge: Some(json!({
                        "reconciled": {
                            "command_id": inv.command_id.to_string(),
                            "counterpart_journal_id": counterpart_journal.to_string(),
                        },
                    })),
                    ..Default::default()
                },
            )
            .await
            .map_err(IcError::into_command)?;
            workitem::resolve_source_items(
                tx,
                "ic_operations",
                &row.operation_id.to_string(),
                "RECONCILED",
                inv.command_id,
            )
            .await
            .map_err(|e| IcError::from(e).into_command())?;

            let result = json!({
                "operation_id": row.operation_id.to_string(),
                "state": SagaState::Reconciled.as_str(),
                "event_id": event_id.to_string(),
            });
            Ok(uow::succeeded(
                result,
                vec![bid(effect::IC_OPERATION, row.operation_id)],
                vec![
                    effect(
                        effect::IC_OPERATION,
                        "ic-operation:0".into(),
                        Some(row.book_id),
                        Some(row.operation_id.to_string()),
                    ),
                    effect(
                        effect::OUTBOX_EVENT,
                        "outbox:0".into(),
                        Some(row.book_id),
                        Some(event_id.to_string()),
                    ),
                ],
            ))
        })
    })
    .await
    .map_err(IcError::from)
}

// ---------------------------------------------------------------------------
// Reads.
// ---------------------------------------------------------------------------

/// `intercompany.operation.get` — `party:read`. The view carries the
/// explicit partiality flags: one committed side is visibly partial.
pub async fn get_operation(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    correlation_id: &str,
) -> Result<Option<OperationView>, IcError> {
    require(ctx, capability::PARTY_READ)?;
    let correlation = correlation_id.to_string();
    let entity = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let Some(row) = rows::by_correlation(tx, &entity, &correlation).await? else {
                return Ok(None);
            };
            let counterpart_committed = row.detail["counterpart"]["journal_id"].is_string()
                || matches!(row.state, SagaState::SideBCommitted | SagaState::Reconciled);
            Ok(Some(OperationView {
                partial: row.state.is_partial() && row.committed_journal_id.is_some(),
                counterpart_committed,
                row,
            }))
        })
    })
    .await
}

/// `intercompany.operations.list` — `party:read`. All of this entity's
/// operations, newest first — the operational dashboard feed.
pub async fn list_operations(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
) -> Result<Vec<IcOperation>, IcError> {
    require(ctx, capability::PARTY_READ)?;
    let entity = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let rows_out = tx
                .query_all(super::rowutil::stmt(
                    &format!(
                        "SELECT {} FROM ic_operations WHERE entity_id = $1::uuid \
                         ORDER BY created_at DESC, correlation_id",
                        "operation_id::text AS operation_id, entity_id::text AS entity_id, \
                         correlation_id, recorded_side, \
                         counterpart_entity_id::text AS counterpart_entity_id, \
                         counterpart_tenant_id::text AS counterpart_tenant_id, \
                         operation_kind, transaction_currency, \
                         transaction_amount::text AS transaction_amount, \
                         accounting_date::text AS accounting_date, \
                         book_id::text AS book_id, debit_role, credit_role, \
                         rate_version_id::text AS rate_version_id, state, \
                         intent_digest, prepared_by::text AS prepared_by, \
                         prepared_command_id::text AS prepared_command_id, \
                         approval_id::text AS approval_id, \
                         committed_journal_id::text AS committed_journal_id, \
                         committed_command_id::text AS committed_command_id, \
                         committed_at, \
                         compensation_journal_id::text AS compensation_journal_id, \
                         compensation_command_id::text AS compensation_command_id, \
                         failure_code, failure_reason, \
                         row_version::text AS row_version, \
                         detail::text AS detail, created_at, updated_at"
                    ),
                    vec![entity.to_string().into()],
                ))
                .await
                .map_err(IcError::storage)?;
            rows_out
                .iter()
                .map(rows::decode)
                .collect::<Result<Vec<_>, _>>()
        })
    })
    .await
}

pub use saga::intent_digest_of;
