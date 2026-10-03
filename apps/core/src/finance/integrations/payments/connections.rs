//! `psp.connection.*` — provider connection lifecycle. Connections are
//! server-owned tenant mappings (§7.4): a provider payload never carries
//! a tenant id; `(provider, connection_key)` resolves scope.
//!
//! - `open` registers the connection. SANDBOX connections activate
//!   immediately (the only testable path in this lane); LIVE connections
//!   park at PENDING_ACTIVATION until a bound
//!   `psp.connection.activate` approval is consumed.
//! - `request_activation` opens that bound approval
//!   (`payment:approve` quorum, requester≠approver SoD).
//! - `activate` is the approver's decision + consume — only after it does
//!   a live connection's dispatch ungate.

use sea_orm::DatabaseTransaction;
use serde_json::json;
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::Invocation;
use crate::finance::workflow::{approval, workitem, ApprovalStepDecision, NewApproval, NewWorkItem};

use super::digest;
use super::error::ProviderError;
use super::rows;
use super::types::*;

/// `psp.connection.open` handler — insert the connection row. A replayed
/// open under the same key dedupes onto the existing row
/// (`deduplicated: true`) only when the material matches; a different
/// row under the same key is an IDEMPOTENCY_CONFLICT, never an overwrite.
pub async fn open(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    connector_impl: &str,
    spec: &OpenConnectionSpec,
) -> Result<(ConnectionRow, bool), ProviderError> {
    if spec.provider.is_empty() || spec.provider.len() > MAX_PROVIDER_LEN {
        return Err(ProviderError::forbidden("provider_invalid"));
    }
    if spec.connection_key.is_empty() || spec.connection_key.len() > MAX_TOKEN_LEN {
        return Err(ProviderError::forbidden("connection_key_invalid"));
    }
    if spec.webhook_secret.is_empty() || spec.webhook_secret.len() > MAX_KEY_LEN {
        return Err(ProviderError::forbidden("webhook_secret_invalid"));
    }
    let entity = ctx.entity_id();
    if let Some(existing) =
        rows::get_connection_by_key(tx, entity, &spec.provider, &spec.connection_key).await?
    {
        if existing.bank_account_id != spec.bank_account_id
            || existing.mode != spec.mode
            || existing.webhook_secret != spec.webhook_secret
            || existing.connector_impl != connector_impl
        {
            return Err(ProviderError::idempotency_conflict(
                "connection_material_mismatch",
            ));
        }
        return Ok((existing, true));
    }
    let conn = rows::insert_connection(tx, entity, spec, connector_impl, inv.command_id).await?;
    Ok((conn, false))
}

/// The connection's material fingerprint — what an activation approval
/// binds. Row version participates so a material change moves the digest.
fn connection_digest(conn: &ConnectionRow) -> String {
    digest::sha256_bytes_hex(
        format!(
            "{}|{}|{}|{}|{}|{}",
            conn.connection_id,
            conn.provider,
            conn.connection_key,
            conn.mode.as_str(),
            conn.bank_account_id,
            conn.row_version
        )
        .as_bytes(),
    )
}

/// `psp.connection.request_activation` — open the bound approval for a
/// LIVE connection. Re-requesting identical material dedupes onto the
/// live approval (deterministic identity).
pub async fn request_activation(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &RequestActivationSpec,
) -> Result<serde_json::Value, ProviderError> {
    let conn = rows::get_connection_for_update(tx, spec.connection_id)
        .await?
        .filter(|c| c.entity_id == ctx.entity_id())
        .ok_or_else(|| ProviderError::not_found("provider_connections", spec.connection_id))?;
    if conn.mode != ConnectionMode::Live {
        return Err(ProviderError::forbidden("connection_not_live"));
    }
    if conn.status != ConnectionStatus::PendingActivation {
        return Err(ProviderError::forbidden("connection_not_pending"));
    }

    let bound_digest = connection_digest(&conn);
    let outcome = approval::request(
        tx,
        ctx,
        &NewApproval {
            operation: command::CONNECTION_ACTIVATE.to_string(),
            contract_version: CONTRACT_V1,
            bound_digest: bound_digest.clone(),
            source_kind: Some("provider_connections".to_string()),
            source_id: Some(conn.connection_id.to_string()),
            source_version: Some(conn.row_version),
            amount: None,
            currency: None,
            beneficiary_id: None,
            beneficiary_revision: None,
            policy_versions: json!({}),
            approver_spec: json!({
                "kind": "capability",
                "capability": "payment:approve",
                "quorum": 1,
                "sod": "requester_neq_approver",
            }),
            ttl_secs: None,
            impact_preview: json!({
                "connection_id": conn.connection_id.to_string(),
                "provider": conn.provider,
                "connection_key": conn.connection_key,
                "mode": conn.mode.as_str(),
                "requested_by": inv.command_id.to_string(),
            }),
            proposal_ref: None,
            request_nonce: 1,
            create_work_item: true,
            book_id: ctx.book_id(),
        },
    )
    .await
    .map_err(ProviderError::from)?;

    Ok(json!({
        "connection_id": conn.connection_id.to_string(),
        "approval_id": outcome.approval.approval_id.to_string(),
        "bound_digest": bound_digest,
        "status": conn.status.as_str(),
        "deduplicated": outcome.deduplicated,
        "work_item_id": outcome.work_item_id.map(|w| w.to_string()),
    }))
}

/// `psp.connection.activate` outcome — the approver's decision plus
/// (when approved) the consumed binding + status flip.
pub struct ActivateOutcome {
    pub result: serde_json::Value,
    pub connection_id: Uuid,
    /// `Some(reason)` ⇒ recorded DENIED receipt (the request already
    /// expired, was rejected, or the binding failed — the underlying
    /// mark still commits with the denial).
    pub denied_reason: Option<String>,
}

/// `psp.connection.activate` — the approver's decision. `decide` then
/// `verify_binding` + `consume_binding` — the activation approval is
/// single-use, consumed by THIS command.
pub async fn activate(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &ActivateSpec,
) -> Result<ActivateOutcome, ProviderError> {
    let conn = rows::get_connection_for_update(tx, spec.connection_id)
        .await?
        .filter(|c| c.entity_id == ctx.entity_id())
        .ok_or_else(|| ProviderError::not_found("provider_connections", spec.connection_id))?;

    let decision = match spec.decision.as_str() {
        "APPROVE" => ApprovalStepDecision::Approve,
        "REJECT" => ApprovalStepDecision::Reject,
        _ => return Err(ProviderError::forbidden("decision_invalid")),
    };
    let outcome = approval::decide(
        tx,
        ctx,
        inv,
        &spec.approval_id,
        decision,
        spec.reason.as_deref(),
    )
    .await
    .map_err(ProviderError::from)?;

    match outcome {
        crate::finance::workflow::DecideOutcome::Expired(_) => {
            // The mark committed — the command records the denial.
            return Ok(ActivateOutcome {
                result: json!({
                    "connection_id": conn.connection_id.to_string(),
                    "status": conn.status.as_str(),
                    "decision": spec.decision,
                    "outcome": "approval_expired",
                }),
                connection_id: conn.connection_id,
                denied_reason: Some("approval_expired".to_string()),
            });
        }
        crate::finance::workflow::DecideOutcome::Applied(row) => {
            if decision != ApprovalStepDecision::Approve || row.state.as_str() != "APPROVED" {
                return Ok(ActivateOutcome {
                    result: json!({
                        "connection_id": conn.connection_id.to_string(),
                        "status": conn.status.as_str(),
                        "decision": spec.decision,
                        "outcome": "rejected",
                    }),
                    connection_id: conn.connection_id,
                    denied_reason: Some("activation_rejected".to_string()),
                });
            }
        }
    }

    if conn.status != ConnectionStatus::PendingActivation {
        return Err(ProviderError::forbidden("connection_not_pending"));
    }
    if conn.mode != ConnectionMode::Live {
        return Err(ProviderError::forbidden("connection_not_live"));
    }

    let bound_digest = connection_digest(&conn);
    let observed = crate::finance::workflow::ObservedFacts {
        source_version: Some(conn.row_version),
        beneficiary_revision: None,
    };
    let approval_row = approval::verify_binding(
        tx,
        ctx,
        inv,
        &spec.approval_id,
        &bound_digest,
        &observed,
    )
    .await
    .map_err(ProviderError::from)?;
    approval::consume_binding(tx, ctx, inv, &approval_row)
        .await
        .map_err(ProviderError::from)?;

    let activated = rows::activate_connection(tx, &conn, spec.approval_id).await?;
    Ok(ActivateOutcome {
        result: json!({
            "connection_id": activated.connection_id.to_string(),
            "status": activated.status.as_str(),
            "approval_id": spec.approval_id.to_string(),
            "decision": "APPROVE",
        }),
        connection_id: activated.connection_id,
        denied_reason: None,
    })
}

/// A parked activation-required WorkItem — surfaced when a live dispatch
/// attempt is denied at the gate.
pub async fn activation_work_item(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    conn: &ConnectionRow,
) -> Result<Uuid, ProviderError> {
    let (wi, _deduped) = workitem::create(
        tx,
        ctx,
        &NewWorkItem {
            item_type: "psp.connection.activation_required".to_string(),
            book_id: ctx.book_id(),
            source_kind: Some("provider_connections".to_string()),
            source_id: Some(conn.connection_id.to_string()),
            source_version: Some(conn.row_version),
            title_key: "workitem.psp.connection_activation_required".to_string(),
            safe_parameters: json!({
                "connection_id": conn.connection_id.to_string(),
                "provider": conn.provider,
                "connection_key": conn.connection_key,
                "mode": conn.mode.as_str(),
            }),
            reason_code: Some("live_dispatch_needs_activation".to_string()),
            priority: 70,
            due_at: None,
            queue: queue::PAYABLES.to_string(),
            available_actions: json!(["psp.connection.request_activation"]),
            blocked_reasons: json!([]),
            evidence_refs: json!([]),
            required: false,
            dedupe_key: digest::work_item_key::activation_required(&conn.connection_id),
        },
    )
    .await
    .map_err(ProviderError::from)?;
    Ok(wi.work_item_id)
}
