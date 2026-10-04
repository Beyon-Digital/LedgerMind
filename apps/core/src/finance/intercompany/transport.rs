//! The cross-plane transport — ADR-07 made concrete. Two halves:
//!
//! - [`IcTransport`] (`OutboxAdapter`) hands each `intercompany`-channel
//!   delivery to the counterpart's OWN database: the counterpart tenant
//!   is resolved through the catalog (`db::routing::resolve_target`),
//!   then the event is recorded into that plane's `inbox_messages`
//!   (dedupe on `(connector, external_event_id)`). A redelivery records a
//!   `Duplicate` — never a second message.
//! - [`IcInbox`] (`InboxHandler`) processes a claimed counterpart message
//!   inside one tenant transaction: the saga row + the bound approval +
//!   the work item commit together.
//!
//! No fake atomicity: each hop is a durable deduped step; a crash between
//! halves leaves explicit partial state, not corruption.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use sea_orm::DatabaseTransaction;
use serde_json::json;
use uuid::Uuid;

use crate::auth::TenantContext;
use crate::db::registry::DbRegistry;
use crate::db::routing;
use crate::finance::authorization::ResolvedExecutionContext;

use crate::finance::jobs::inbox::{self, NewInboxMessage};
use crate::finance::jobs::types::{DeliveryRow, Failure, FailureClass, InboxRow};
use crate::finance::jobs::worker::{InboxHandler, OutboxAdapter};
use crate::finance::jobs::RecordOutcome;
use crate::finance::workflow::approval;
use crate::finance::workflow::types::NewApproval;

use super::error::IcError;
use super::rows;
use super::saga;
use super::service;
use super::types::*;

fn permanent(code: &str, reason: &str) -> Failure {
    Failure {
        class: FailureClass::Permanent,
        code: code.to_string(),
        reason: reason.to_string(),
    }
}

fn retryable(reason: &str) -> Failure {
    Failure {
        class: FailureClass::Retryable,
        code: crate::finance::context::error::RETRYABLE_CONFLICT.to_string(),
        reason: reason.to_string(),
    }
}

fn ic_to_failure(e: &IcError) -> Failure {
    let class = match e.code() {
        // Environment/dependency faults retry; everything else is a
        // definitive domain outcome — dead-letter for a human.
        crate::finance::context::error::DEPENDENCY_UNAVAILABLE
        | crate::finance::context::error::RETRYABLE_CONFLICT => FailureClass::Retryable,
        _ => FailureClass::Permanent,
    };
    Failure {
        class,
        code: e.code().to_string(),
        reason: e.reason().to_string(),
    }
}

// ---------------------------------------------------------------------------
// Outbound half — delivery = record into the counterpart's inbox.
// ---------------------------------------------------------------------------

/// Delivers `intercompany`-channel outbox rows to the counterpart
/// tenant's data plane. Holds only the registry — every other fact
/// (which tenant, which entity, what material) comes from the event
/// payload the sender committed.
pub struct IcTransport {
    registry: Arc<DbRegistry>,
}

impl IcTransport {
    pub fn new(registry: Arc<DbRegistry>) -> Self {
        Self { registry }
    }
}

impl OutboxAdapter for IcTransport {
    fn deliver<'a>(
        &'a self,
        delivery: &'a DeliveryRow,
    ) -> Pin<Box<dyn Future<Output = Result<Option<serde_json::Value>, Failure>> + Send + 'a>> {
        Box::pin(async move {
            let payload = &delivery.event.payload;
            let counterpart_tenant: Uuid = payload["counterpart"]["tenant_id"]
                .as_str()
                .and_then(|s| Uuid::parse_str(s).ok())
                .ok_or_else(|| permanent("malformed_payload", "counterpart_tenant_id"))?;
            let counterpart_entity: Uuid = payload["counterpart"]["entity_id"]
                .as_str()
                .and_then(|s| Uuid::parse_str(s).ok())
                .ok_or_else(|| permanent("malformed_payload", "counterpart_entity_id"))?;
            let correlation_id = payload["correlation_id"]
                .as_str()
                .ok_or_else(|| permanent("malformed_payload", "correlation_id"))?
                .to_string();

            // Catalog-derived routing only — the sender's context never
            // names the counterpart's storage.
            let tctx = TenantContext {
                user_id: "intercompany-transport".to_string(),
                tenant_id: counterpart_tenant.to_string(),
                schema_name: String::new(),
                scopes: vec![],
            };
            let target = routing::resolve_target(&self.registry, &tctx)
                .await
                .map_err(|e| retryable(&format!("routing:{e}")))?;
            let event = delivery.event.clone();
            let outcome = routing::with_tenant_connection(&self.registry, target, move |tx| {
                Box::pin(async move {
                    inbox::record(
                        tx,
                        &NewInboxMessage {
                            connector_id: CONNECTOR.to_string(),
                            external_event_id: event.event_key.clone(),
                            payload: event.payload.clone(),
                            payload_ref: None,
                            handler: Some("intercompany.v1".to_string()),
                            entity_id: Some(counterpart_entity),
                            correlation_id: Some(correlation_id.clone()),
                            max_attempts: 8,
                        },
                    )
                    .await
                })
            })
            .await
            .map_err(|e: crate::finance::jobs::JobsError| {
                let class = match e.code() {
                    // Digest mismatch under an existing id is a security
                    // case — never retried.
                    crate::finance::context::error::IDEMPOTENCY_CONFLICT => {
                        permanent("IDEMPOTENCY_CONFLICT", e.reason())
                    }
                    _ => retryable(e.reason()),
                };
                class
            })?;
            let duplicate = matches!(outcome, RecordOutcome::Duplicate(_));
            let row = match outcome {
                RecordOutcome::Recorded(r) | RecordOutcome::Duplicate(r) => r,
            };
            Ok(Some(json!({
                "message_id": row.message_id.to_string(),
                "duplicate": duplicate,
                "counterpart_tenant_id": counterpart_tenant.to_string(),
            })))
        })
    }
}

// ---------------------------------------------------------------------------
// Inbound half — apply the event to this plane's saga row.
// ---------------------------------------------------------------------------

/// The counterpart-side consumer: each message applies inside the claim
/// transaction. `ctx` is the RECEIVING entity's execution context — the
/// approvals this handler requests are bound to it, and entity mismatch
/// against the payload fails permanently (a misrouted message is never
/// applied).
pub struct IcInbox {
    ctx: ResolvedExecutionContext,
    /// Unused inside the handler (all writes are tx-local) — kept for the
    /// construction symmetry the drivers document.
    _registry: Arc<DbRegistry>,
}

impl IcInbox {
    pub fn new(registry: Arc<DbRegistry>, ctx: ResolvedExecutionContext) -> Self {
        Self {
            ctx,
            _registry: registry,
        }
    }
}

impl InboxHandler for IcInbox {
    fn handle<'c>(
        &'c self,
        tx: &'c DatabaseTransaction,
        message: &'c InboxRow,
    ) -> Pin<Box<dyn Future<Output = Result<serde_json::Value, Failure>> + Send + 'c>> {
        Box::pin(async move {
            let payload = message
                .payload
                .clone()
                .ok_or_else(|| permanent("malformed_payload", "payload_missing"))?;
            let event = payload["event"]
                .as_str()
                .ok_or_else(|| permanent("malformed_payload", "event_missing"))?;
            let correlation_id = payload["correlation_id"]
                .as_str()
                .ok_or_else(|| permanent("malformed_payload", "correlation_id"))?
                .to_string();
            let intent_digest = payload["intent_digest"]
                .as_str()
                .ok_or_else(|| permanent("malformed_payload", "intent_digest"))?
                .to_string();
            // The addressed counterpart is THIS entity — a message
            // carrying another entity id was misrouted.
            let addressed = payload["counterpart"]["entity_id"]
                .as_str()
                .and_then(|s| Uuid::parse_str(s).ok());
            if addressed != Some(self.ctx.entity_id()) {
                return Err(permanent("wrong_entity", "counterpart_entity_mismatch"));
            }

            match event {
                event::INTENT => {
                    self.on_intent(tx, &payload, &correlation_id, &intent_digest)
                        .await
                }
                event::COMMITTED => {
                    self.on_committed(tx, &payload, &correlation_id, &intent_digest)
                        .await
                }
                event::REJECTED => {
                    self.on_rejected(tx, &payload, &correlation_id, &intent_digest)
                        .await
                }
                event::RECONCILED => {
                    self.on_reconciled(tx, &correlation_id, &intent_digest)
                        .await
                }
                event::COMPENSATED => {
                    self.on_compensated(tx, &correlation_id, &intent_digest)
                        .await
                }
                _ => Err(IcError::forbidden(format!("unknown_event:{event}"))),
            }
            .map_err(|e| ic_to_failure(&e))
        })
    }
}

impl IcInbox {
    /// `ic.intent.v1` on the counterpart plane: insert the B row
    /// (PENDING_ACCEPTANCE) and request the bound acceptance approval —
    /// the scoped service delegation the §14.5 rule requires.
    async fn on_intent(
        &self,
        tx: &DatabaseTransaction,
        payload: &serde_json::Value,
        correlation_id: &str,
        intent_digest: &str,
    ) -> Result<serde_json::Value, IcError> {
        // Tamper check — the delivered intent material must hash to the
        // claimed digest.
        if saga::payload_intent_digest(payload)? != intent_digest {
            return Err(IcError::idempotency_conflict("ic_intent", correlation_id));
        }
        let intent = &payload["intent"];
        let spec = decode_spec(payload, correlation_id)?;
        let origin_entity: Uuid = intent["origin_entity_id"]
            .as_str()
            .and_then(|s| Uuid::parse_str(s).ok())
            .ok_or_else(|| IcError::dependency("origin_entity_decode"))?;
        // Structure checks run identically on the receiving plane — the
        // intent's declared origin must differ from its counterpart, and
        // the intent must actually name THIS entity as its counterpart.
        saga::check_intent_material(&origin_entity, &spec)?;
        if spec.counterpart_entity_id != self.ctx.entity_id() {
            return Err(IcError::forbidden("counterpart_entity_mismatch"));
        }
        let counterpart_tenant: Uuid = payload["origin"]["tenant_id"]
            .as_str()
            .and_then(|s| Uuid::parse_str(s).ok())
            .ok_or_else(|| IcError::dependency("origin_tenant_decode"))?;
        let prepared_by: Uuid = payload["origin"]["prepared_by"]
            .as_str()
            .and_then(|s| Uuid::parse_str(s).ok())
            .unwrap_or_else(|| self.ctx.principal().id());
        let op_id = rows::operation_id(&self.ctx.entity_id(), correlation_id);
        let book_id = match self.ctx.book_id() {
            Some(b) => b,
            None => crate::finance::context::entity::get_entity_profile(tx, self.ctx.entity_id())
                .await
                .map_err(IcError::from)?
                .and_then(|p| p.primary_book_id)
                .ok_or_else(|| IcError::dependency("primary_book_missing"))?,
        };

        // The bound approval — B-side approvers decide B-side authority.
        // It references this row's deterministic identity + row_version 1:
        // the insert below lands the row at exactly that version, already
        // carrying the approval id, so `verify_binding` at accept sees the
        // same fact set the approver bound.
        let bound = service::accept_bound_digest(&self.ctx, correlation_id, intent_digest);
        let outcome = approval::request(
            tx,
            &self.ctx,
            &NewApproval {
                operation: command::COUNTERPART_ACCEPT.to_string(),
                contract_version: CONTRACT_V1 as i32,
                bound_digest: bound,
                source_kind: Some("ic_operations".to_string()),
                source_id: Some(op_id.to_string()),
                source_version: Some(1),
                amount: Some(format_amount(&spec)),
                currency: Some(spec.transaction_currency.clone()),
                beneficiary_id: Some(origin_entity),
                beneficiary_revision: None,
                policy_versions: json!({}),
                approver_spec: json!({
                    "kind": "capability",
                    "capability": capability::JOURNAL_POST,
                    "quorum": 1,
                    "sod": "requester_neq_approver",
                }),
                ttl_secs: None,
                impact_preview: json!({
                    "correlation_id": correlation_id,
                    "operation_kind": "TRANSFER",
                    "counterpart_entity_id": origin_entity.to_string(),
                }),
                proposal_ref: None,
                request_nonce: 1,
                create_work_item: true,
                book_id: Some(book_id),
            },
        )
        .await
        .map_err(IcError::from)?;
        // The row lands carrying the bound approval — a replayed intent
        // dedupes by (entity, correlation) + digest.
        let (operation_id, _) = rows::insert(
            tx,
            &self.ctx.entity_id(),
            &rows::NewOperation {
                correlation_id: correlation_id.to_string(),
                recorded_side: RecordedSide::Counterpart,
                counterpart_entity_id: origin_entity,
                counterpart_tenant_id: counterpart_tenant,
                operation_kind: OperationKind::Transfer,
                transaction_currency: spec.transaction_currency.clone(),
                transaction_amount: spec.transaction_amount,
                accounting_date: spec.accounting_date,
                book_id,
                debit_role: spec.side_b.debit_role.clone(),
                credit_role: spec.side_b.credit_role.clone(),
                rate_version_id: spec.side_b.rate_version_id,
                state: SagaState::PendingAcceptance,
                intent_digest: intent_digest.to_string(),
                prepared_by,
                prepared_command_id: Uuid::nil(),
                approval_id: Some(outcome.approval.approval_id),
                detail: json!({ "intent": intent.clone() }),
            },
        )
        .await?;
        Ok(json!({
            "applied": "intent",
            "operation_id": operation_id.to_string(),
            "state": SagaState::PendingAcceptance.as_str(),
            "approval_id": outcome.approval.approval_id.to_string(),
            "deduplicated_approval": outcome.deduplicated,
        }))
    }

    /// `ic.committed.v1` on the origin plane: counterpart committed —
    /// advance to SIDE_B_COMMITTED and open the reconcile item. Arrival
    /// on a terminal/compensated row is a durable contradiction — file a
    /// conflict work item, never overwrite.
    async fn on_committed(
        &self,
        tx: &DatabaseTransaction,
        payload: &serde_json::Value,
        correlation_id: &str,
        intent_digest: &str,
    ) -> Result<serde_json::Value, IcError> {
        let Some(row) = rows::for_update(tx, &self.ctx.entity_id(), correlation_id).await? else {
            return Ok(json!({"applied": "ignored", "reason": "no_local_row"}));
        };
        if row.intent_digest != intent_digest {
            return Err(IcError::idempotency_conflict("ic_intent", correlation_id));
        }
        match row.state {
            SagaState::SideACommitted => {
                let committed = &payload["committed"];
                let counterpart_journal = committed["journal_id"]
                    .as_str()
                    .and_then(|s| Uuid::parse_str(s).ok())
                    .ok_or_else(|| IcError::dependency("counterpart_journal_decode"))?;
                service::file_work_item(
                    tx,
                    &self.ctx,
                    Some(row.book_id),
                    work::RECONCILE_DUE,
                    row.operation_id,
                    row.row_version + 1,
                    correlation_id,
                    "ic.reconcile_due",
                    None,
                    true,
                )
                .await?;
                rows::transition(
                    tx,
                    &row,
                    SagaState::SideBCommitted,
                    &rows::TransitionPatch {
                        detail_merge: Some(json!({
                            "counterpart": {
                                "journal_id": counterpart_journal.to_string(),
                                "journal_number": committed["journal_number"],
                                "functional_amount": committed["functional_amount"],
                                "functional_currency": committed["functional_currency"],
                                "command_id": committed["command_id"],
                            },
                        })),
                        ..Default::default()
                    },
                )
                .await?;
                Ok(json!({"applied": "committed", "state": "SIDE_B_COMMITTED"}))
            }
            SagaState::SideBCommitted | SagaState::Reconciled => {
                // Duplicate delivery of an already-applied fact.
                Ok(json!({"applied": "duplicate", "state": row.state.as_str()}))
            }
            _ => {
                service::file_work_item(
                    tx,
                    &self.ctx,
                    Some(row.book_id),
                    work::CONFLICT,
                    row.operation_id,
                    row.row_version + 1,
                    correlation_id,
                    "ic.conflict",
                    Some(format!("committed_after_{}", row.state.as_str())),
                    true,
                )
                .await?;
                Ok(json!({
                    "applied": "conflict",
                    "state": row.state.as_str(),
                }))
            }
        }
    }

    /// `ic.rejected.v1` on the origin plane: SIDE_A_COMMITTED →
    /// COMPENSATION_REQUIRED + the required work item.
    async fn on_rejected(
        &self,
        tx: &DatabaseTransaction,
        payload: &serde_json::Value,
        correlation_id: &str,
        intent_digest: &str,
    ) -> Result<serde_json::Value, IcError> {
        let Some(row) = rows::for_update(tx, &self.ctx.entity_id(), correlation_id).await? else {
            return Ok(json!({"applied": "ignored", "reason": "no_local_row"}));
        };
        if row.intent_digest != intent_digest {
            return Err(IcError::idempotency_conflict("ic_intent", correlation_id));
        }
        match row.state {
            SagaState::SideACommitted => {
                let reason = payload["rejection"]["reason"]
                    .as_str()
                    .unwrap_or("counterpart_declined")
                    .to_string();
                service::file_work_item(
                    tx,
                    &self.ctx,
                    Some(row.book_id),
                    work::COMPENSATION_REQUIRED,
                    row.operation_id,
                    row.row_version + 1,
                    correlation_id,
                    "ic.compensation_required",
                    Some(reason.clone()),
                    true,
                )
                .await?;
                rows::transition(
                    tx,
                    &row,
                    SagaState::CompensationRequired,
                    &rows::TransitionPatch {
                        failure_code: Some("counterpart_rejected".to_string()),
                        failure_reason: Some(reason),
                        detail_merge: Some(json!({
                            "rejection": payload["rejection"].clone(),
                        })),
                        ..Default::default()
                    },
                )
                .await?;
                Ok(json!({"applied": "rejected", "state": "COMPENSATION_REQUIRED"}))
            }
            SagaState::CompensationRequired | SagaState::Compensated | SagaState::Rejected => {
                Ok(json!({"applied": "duplicate", "state": row.state.as_str()}))
            }
            // The counterpart cannot both have committed and rejected —
            // the pair arriving means a durable contradiction.
            _ => {
                service::file_work_item(
                    tx,
                    &self.ctx,
                    Some(row.book_id),
                    work::CONFLICT,
                    row.operation_id,
                    row.row_version + 1,
                    correlation_id,
                    "ic.conflict",
                    Some(format!("rejected_while_{}", row.state.as_str())),
                    true,
                )
                .await?;
                Ok(json!({"applied": "conflict", "state": row.state.as_str()}))
            }
        }
    }

    /// `ic.reconciled.v1` on the counterpart plane.
    async fn on_reconciled(
        &self,
        tx: &DatabaseTransaction,
        correlation_id: &str,
        intent_digest: &str,
    ) -> Result<serde_json::Value, IcError> {
        let Some(row) = rows::for_update(tx, &self.ctx.entity_id(), correlation_id).await? else {
            return Ok(json!({"applied": "ignored", "reason": "no_local_row"}));
        };
        if row.intent_digest != intent_digest {
            return Err(IcError::idempotency_conflict("ic_intent", correlation_id));
        }
        match row.state {
            SagaState::SideBCommitted => {
                rows::transition(
                    tx,
                    &row,
                    SagaState::Reconciled,
                    &rows::TransitionPatch {
                        detail_merge: Some(json!({"reconciled": true})),
                        ..Default::default()
                    },
                )
                .await?;
                Ok(json!({"applied": "reconciled", "state": "RECONCILED"}))
            }
            SagaState::Reconciled => Ok(json!({"applied": "duplicate", "state": "RECONCILED"})),
            _ => Err(IcError::forbidden(format!(
                "reconciled_while_{}",
                row.state.as_str()
            ))),
        }
    }

    /// `ic.compensated.v1` on the counterpart plane: the origin unwound —
    /// a still-pending row closes COMPENSATED (the approval it offered is
    /// voided by the fact); a committed counterpart is a bilateral
    /// contradiction → conflict item for operators.
    async fn on_compensated(
        &self,
        tx: &DatabaseTransaction,
        correlation_id: &str,
        intent_digest: &str,
    ) -> Result<serde_json::Value, IcError> {
        let Some(row) = rows::for_update(tx, &self.ctx.entity_id(), correlation_id).await? else {
            return Ok(json!({"applied": "ignored", "reason": "no_local_row"}));
        };
        if row.intent_digest != intent_digest {
            return Err(IcError::idempotency_conflict("ic_intent", correlation_id));
        }
        match row.state {
            SagaState::PendingAcceptance => {
                rows::transition(
                    tx,
                    &row,
                    SagaState::Compensated,
                    &rows::TransitionPatch {
                        detail_merge: Some(json!({"compensated_by_origin": true})),
                        ..Default::default()
                    },
                )
                .await?;
                // The approval the intent filed is moot — resolve its
                // approver queue item so nothing dangles.
                if let Some(approval_id) = row.approval_id {
                    crate::finance::workflow::workitem::resolve_source_items(
                        tx,
                        "approvals",
                        &approval_id.to_string(),
                        "IC_COMPENSATED",
                        Uuid::nil(),
                    )
                    .await
                    .map_err(IcError::from)?;
                }
                Ok(json!({"applied": "compensated", "state": "COMPENSATED"}))
            }
            SagaState::SideBCommitted => {
                service::file_work_item(
                    tx,
                    &self.ctx,
                    Some(row.book_id),
                    work::CONFLICT,
                    row.operation_id,
                    row.row_version + 1,
                    correlation_id,
                    "ic.conflict",
                    Some("compensated_after_side_b_commit".to_string()),
                    true,
                )
                .await?;
                Ok(json!({"applied": "conflict", "state": row.state.as_str()}))
            }
            _ => Ok(json!({"applied": "duplicate", "state": row.state.as_str()})),
        }
    }
}

use crate::finance::authorization::roles::capability;
use crate::render::format_money;

fn format_amount(spec: &PrepareSpec) -> String {
    format_money(&spec.transaction_amount)
}

/// Decode the shared `PrepareSpec` view out of an `ic.intent` payload —
/// the counterpart's read of the same canonical material.
fn decode_spec(payload: &serde_json::Value, correlation_id: &str) -> Result<PrepareSpec, IcError> {
    let intent = &payload["intent"];
    let get = |key: &str| -> Result<String, IcError> {
        intent[key]
            .as_str()
            .map(|s| s.to_string())
            .ok_or_else(|| IcError::dependency(format!("intent_{key}_decode")))
    };
    let side = |k: &str| -> Result<SideTreatment, IcError> {
        let t = &intent[k];
        Ok(SideTreatment {
            debit_role: t["debit_role"]
                .as_str()
                .ok_or_else(|| IcError::dependency("side_role_decode"))?
                .to_string(),
            credit_role: t["credit_role"]
                .as_str()
                .ok_or_else(|| IcError::dependency("side_role_decode"))?
                .to_string(),
            rate_version_id: t["rate_version_id"]
                .as_str()
                .and_then(|s| Uuid::parse_str(s).ok()),
        })
    };
    Ok(PrepareSpec {
        correlation_id: correlation_id.to_string(),
        counterpart_entity_id: Uuid::parse_str(&get("counterpart_entity_id")?)
            .map_err(|_| IcError::dependency("counterpart_entity_decode"))?,
        transaction_currency: get("transaction_currency")?,
        transaction_amount: get("transaction_amount")?
            .parse()
            .map_err(|_| IcError::dependency("transaction_amount_decode"))?,
        accounting_date: crate::finance::context::AccountingDate::parse(&get("accounting_date")?)
            .map_err(IcError::from)?,
        side_a: side("side_a")?,
        side_b: side("side_b")?,
    })
}
