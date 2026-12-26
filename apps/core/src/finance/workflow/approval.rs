//! The §8.2 shared approval kernel — one approval object type per
//! `contracts/v1/approval-binding.md`. An approval is not a vote count; it
//! is the bound authority `CommandEnvelope.approval_id` points at.
//!
//! Binding contract:
//! - the approval binds the *intent digest* — the canonical payload digest
//!   of the would-be command computed with `approval_id = None`;
//! - a different payload digest or a different entity/book scope never
//!   binds (fail closed);
//! - lifecycle (REQUESTED → APPROVED/REJECTED/EXPIRED/REVOKED) is
//!   command-UoW-atomic: request, decide, revoke and the execution-claim
//!   revalidation all run inside the calling command's transaction;
//! - at execution claim (`verify_binding`), the kernel re-checks the
//!   recorded resource version, expiry, and the bound digest — a material
//!   change fails with APPROVAL_STALE;
//! - `approver_spec` is the normalized approver/quorum/SoD requirement the
//!   bound policy decision produced;
//! - steps are append-only and `UNIQUE(approval_id, actor_membership_id)`
//!   — a user cannot decide the same approval twice, and concurrent
//!   decisions serialize on the parent row's `FOR UPDATE` lock.

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use crate::finance::authorization::{
    roles::{self as access, capability},
    Principal, ResolvedExecutionContext,
};
use crate::finance::commands::Invocation;
use crate::finance::evidence::types as ev;
use crate::finance::evidence::{links, objects};

use super::digest;
use super::error::WorkflowError;
use super::rowutil::{opt_json, opt_str, opt_uuid, req_str, req_uuid, stmt, truncate, ts};
use super::types::{
    ApprovalRow, ApprovalState, ApprovalStepDecision, ApprovalStepRow, NewApproval, NewWorkItem,
    ObservedFacts, PolicyDecisionRow, PolicyEffect, MAX_JSON_BYTES, MAX_NAME_LEN, MAX_REASON_LEN,
};

const COLUMNS: &str = "approval_id::text AS approval_id, entity_id::text AS entity_id, \
     book_id::text AS book_id, request_nonce, operation, contract_version, bound_digest, \
     source_kind, source_id, source_version, amount::text AS amount, currency, \
     beneficiary_id::text AS beneficiary_id, beneficiary_revision, \
     policy_versions::text AS policy_versions, approver_spec::text AS approver_spec, \
     expires_at, impact_preview::text AS impact_preview, requester::text AS requester, \
     requester_membership_id::text AS requester_membership_id, requester_auth_version, \
     request_channel, proposal_ref, state::text AS state, decided_at, decision_reason, \
     consumed_command_id::text AS consumed_command_id, \
     work_item_id::text AS work_item_id, evidence_id::text AS evidence_id, \
     created_at, updated_at, row_version";
const STEP_COLUMNS: &str = "step_id::text AS step_id, approval_id::text AS approval_id, seq, \
     actor::text AS actor, actor_membership_id::text AS actor_membership_id, \
     authorization_version, decision::text AS decision, reason, decided_at";

fn decode(row: &sea_orm::QueryResult) -> Result<ApprovalRow, WorkflowError> {
    let i32_col = |col: &str| -> Result<Option<i32>, WorkflowError> {
        row.try_get::<Option<i32>>("", col)
            .map_err(WorkflowError::storage)
    };
    let i64_col = |col: &str| -> Result<Option<i64>, WorkflowError> {
        row.try_get::<Option<i64>>("", col)
            .map_err(WorkflowError::storage)
    };
    Ok(ApprovalRow {
        approval_id: req_uuid(opt_str(row, "approval_id")?, "approval_id")?,
        entity_id: req_uuid(opt_str(row, "entity_id")?, "entity_id")?,
        book_id: opt_uuid(opt_str(row, "book_id")?, "book_id")?,
        request_nonce: i64_col("request_nonce")?.unwrap_or(1),
        operation: req_str(row, "operation")?,
        contract_version: i32_col("contract_version")?.unwrap_or(1),
        bound_digest: req_str(row, "bound_digest")?,
        source_kind: opt_str(row, "source_kind")?,
        source_id: opt_str(row, "source_id")?,
        source_version: i64_col("source_version")?,
        amount: opt_str(row, "amount")?,
        currency: opt_str(row, "currency")?,
        beneficiary_id: opt_uuid(opt_str(row, "beneficiary_id")?, "beneficiary_id")?,
        beneficiary_revision: i64_col("beneficiary_revision")?,
        policy_versions: opt_json(opt_str(row, "policy_versions")?)
            .unwrap_or(serde_json::Value::Null),
        approver_spec: opt_json(opt_str(row, "approver_spec")?).unwrap_or(serde_json::Value::Null),
        expires_at: ts(row, "expires_at"),
        impact_preview: opt_json(opt_str(row, "impact_preview")?)
            .unwrap_or(serde_json::Value::Null),
        requester: opt_json(opt_str(row, "requester")?).unwrap_or(serde_json::Value::Null),
        requester_membership_id: opt_uuid(
            opt_str(row, "requester_membership_id")?,
            "requester_membership_id",
        )?,
        requester_auth_version: i32_col("requester_auth_version")?,
        request_channel: opt_str(row, "request_channel")?,
        proposal_ref: opt_str(row, "proposal_ref")?,
        state: ApprovalState::parse(&req_str(row, "state")?)
            .ok_or_else(|| WorkflowError::dependency("approval_state_decode"))?,
        decided_at: ts(row, "decided_at"),
        decision_reason: opt_str(row, "decision_reason")?,
        consumed_command_id: opt_uuid(opt_str(row, "consumed_command_id")?, "consumed_command_id")?,
        work_item_id: opt_uuid(opt_str(row, "work_item_id")?, "work_item_id")?,
        evidence_id: opt_uuid(opt_str(row, "evidence_id")?, "evidence_id")?,
        created_at: ts(row, "created_at"),
        updated_at: ts(row, "updated_at"),
        row_version: i64_col("row_version")?.unwrap_or(1),
    })
}

fn decode_step(row: &sea_orm::QueryResult) -> Result<ApprovalStepRow, WorkflowError> {
    Ok(ApprovalStepRow {
        step_id: req_uuid(opt_str(row, "step_id")?, "step_id")?,
        approval_id: req_uuid(opt_str(row, "approval_id")?, "approval_id")?,
        seq: row
            .try_get::<Option<i32>>("", "seq")
            .map_err(WorkflowError::storage)?
            .ok_or_else(|| WorkflowError::dependency("seq_missing"))?,
        actor: opt_json(opt_str(row, "actor")?).unwrap_or(serde_json::Value::Null),
        actor_membership_id: req_uuid(opt_str(row, "actor_membership_id")?, "actor_membership_id")?,
        authorization_version: row
            .try_get::<Option<i32>>("", "authorization_version")
            .map_err(WorkflowError::storage)?
            .unwrap_or(0),
        decision: ApprovalStepDecision::parse(&req_str(row, "decision")?)
            .ok_or_else(|| WorkflowError::dependency("step_decision_decode"))?,
        reason: opt_str(row, "reason")?,
        decided_at: ts(row, "decided_at"),
    })
}

fn check_token(s: &str, what: &str, max: usize) -> Result<String, WorkflowError> {
    let trimmed = s.trim();
    if trimmed.is_empty() || trimmed.len() > max {
        return Err(WorkflowError::forbidden(format!("{what}_invalid")));
    }
    Ok(trimmed.to_string())
}

fn json_bound(v: &serde_json::Value, what: &str) -> Result<String, WorkflowError> {
    let s = v.to_string();
    if s.len() > MAX_JSON_BYTES {
        return Err(WorkflowError::forbidden(format!("{what}_bound")));
    }
    Ok(s)
}

fn principal_json(ctx: &ResolvedExecutionContext) -> serde_json::Value {
    serde_json::json!({
        "kind": ctx.principal().kind_str(),
        "id": ctx.principal().id().to_string(),
        "membership_id": ctx.membership_id().to_string(),
    })
}

// ---------------------------------------------------------------------------
// Fetch
// ---------------------------------------------------------------------------

pub async fn get(
    tx: &DatabaseTransaction,
    approval_id: &Uuid,
) -> Result<Option<ApprovalRow>, WorkflowError> {
    let row = tx
        .query_one(stmt(
            &format!("SELECT {COLUMNS} FROM approvals WHERE approval_id = $1::uuid"),
            vec![approval_id.to_string().into()],
        ))
        .await?;
    row.map(|r| decode(&r)).transpose()
}

pub async fn get_for_update(
    tx: &DatabaseTransaction,
    approval_id: &Uuid,
) -> Result<Option<ApprovalRow>, WorkflowError> {
    let row = tx
        .query_one(stmt(
            &format!("SELECT {COLUMNS} FROM approvals WHERE approval_id = $1::uuid FOR UPDATE"),
            vec![approval_id.to_string().into()],
        ))
        .await?;
    row.map(|r| decode(&r)).transpose()
}

/// The approvals of one entity named in `ids`, in one statement.
pub async fn get_many(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    ids: &[Uuid],
) -> Result<Vec<ApprovalRow>, WorkflowError> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let ids = sea_orm::Value::Array(
        sea_orm::sea_query::ArrayType::String,
        Some(Box::new(
            ids.iter()
                .map(|i| sea_orm::Value::from(i.to_string()))
                .collect(),
        )),
    );
    let rows = tx
        .query_all(stmt(
            &format!(
                "SELECT {COLUMNS} FROM approvals \
                 WHERE entity_id = $1::uuid AND approval_id = ANY($2::uuid[]) \
                 ORDER BY created_at DESC, approval_id"
            ),
            vec![entity_id.to_string().into(), ids],
        ))
        .await?;
    rows.iter().map(decode).collect()
}

pub async fn list(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    state: Option<ApprovalState>,
    limit: i64,
) -> Result<Vec<ApprovalRow>, WorkflowError> {
    let mut sql = format!("SELECT {COLUMNS} FROM approvals WHERE entity_id = $1::uuid");
    let mut params: Vec<sea_orm::Value> = vec![entity_id.to_string().into()];
    if let Some(s) = state {
        params.push(s.as_str().into());
        // state is the `approval_state` PG enum — a text param compares as
        // "operator does not exist: approval_state = text" (surfaced 409).
        sql.push_str(&format!(" AND state = ${}::approval_state", params.len()));
    }
    params.push(limit.clamp(1, 200).into());
    sql.push_str(&format!(
        " ORDER BY created_at DESC, approval_id LIMIT ${}",
        params.len()
    ));
    let rows = tx.query_all(stmt(&sql, params)).await?;
    rows.iter().map(decode).collect()
}

/// The `REQUESTED` approvals a member could still decide: not past their expiry
/// and not already decided by this membership (a quorum approval waits for
/// others after one's own step). Newest first, `limit` capped at 1000. Whether
/// the member is actually eligible is [`eligibility`], applied by the caller.
pub async fn list_open_for_member(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    membership_id: Uuid,
    limit: i64,
) -> Result<Vec<ApprovalRow>, WorkflowError> {
    let rows = tx
        .query_all(stmt(
            &format!(
                "SELECT {COLUMNS} FROM approvals a \
                 WHERE a.entity_id = $1::uuid AND a.state = 'REQUESTED'::approval_state \
                   AND (a.expires_at IS NULL OR a.expires_at > NOW()) \
                   AND NOT EXISTS (SELECT 1 FROM approval_steps s \
                                   WHERE s.approval_id = a.approval_id \
                                     AND s.actor_membership_id = $2::uuid) \
                 ORDER BY a.created_at DESC, a.approval_id LIMIT $3"
            ),
            vec![
                entity_id.to_string().into(),
                membership_id.to_string().into(),
                limit.clamp(1, 1000).into(),
            ],
        ))
        .await?;
    rows.iter().map(decode).collect()
}

pub async fn steps_for(
    tx: &DatabaseTransaction,
    approval_id: &Uuid,
) -> Result<Vec<ApprovalStepRow>, WorkflowError> {
    let rows = tx
        .query_all(stmt(
            &format!(
                "SELECT {STEP_COLUMNS} FROM approval_steps \
                 WHERE approval_id = $1::uuid ORDER BY seq"
            ),
            vec![approval_id.to_string().into()],
        ))
        .await?;
    rows.iter().map(decode_step).collect()
}

// ---------------------------------------------------------------------------
// Request — one approval per (entity, operation, bound digest, nonce)
// ---------------------------------------------------------------------------

/// The outcome of an approval request.
pub struct RequestOutcome {
    pub approval: ApprovalRow,
    /// `true` when a live approval for the same intent already existed —
    /// the request deduped onto it (deterministic identity).
    pub deduplicated: bool,
    pub work_item_id: Option<Uuid>,
    pub evidence_id: Option<Uuid>,
}

/// Request an approval for a bound intent. The request is itself a command
/// — the approvals row + the approver WorkItem + the evidence object all
/// commit inside its UoW. Re-requesting the identical intent under the
/// same nonce dedupes onto the live approval; bumping `request_nonce`
/// deliberately re-asks after a terminal state.
pub async fn request(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    input: &NewApproval,
) -> Result<RequestOutcome, WorkflowError> {
    let operation = check_token(&input.operation, "operation", MAX_NAME_LEN)?;
    if input.bound_digest.trim().len() != 64 {
        return Err(WorkflowError::forbidden("bound_digest_invalid"));
    }
    if input.request_nonce < 1 {
        return Err(WorkflowError::forbidden("request_nonce_invalid"));
    }
    let approval_id = digest::approval_identity(
        &ctx.entity_id(),
        &operation,
        &input.bound_digest,
        input.request_nonce,
    );

    // Idempotent creation — an existing row for this exact intent comes
    // back with `deduplicated`; a terminal one blocks re-request under the
    // same nonce.
    if let Some(existing) = get_for_update(tx, &approval_id).await? {
        if existing.state.is_terminal() || existing.consumed_command_id.is_some() {
            return Err(WorkflowError::idempotency_conflict(
                "approvals",
                approval_id,
            ));
        }
        // Whoever asked first set who may decide. A request with other rules is
        // not the same request, so it never takes that one over.
        if existing.approver_spec != input.approver_spec {
            return Err(WorkflowError::idempotency_conflict(
                "approvals",
                approval_id,
            ));
        }
        return Ok(RequestOutcome {
            approval: existing,
            deduplicated: true,
            work_item_id: None,
            evidence_id: None,
        });
    }

    let expires_at = chrono::Utc::now()
        + chrono::Duration::seconds(
            input
                .ttl_secs
                .unwrap_or(super::types::DEFAULT_APPROVAL_TTL_SECS),
        );
    let requester = principal_json(ctx);
    let binding_json = serde_json::json!({
        "approval_id": approval_id.to_string(),
        "entity_id": ctx.entity_id().to_string(),
        "book_id": input.book_id.map(|b| b.to_string()),
        "operation": operation,
        "contract_version": input.contract_version,
        "bound_digest": input.bound_digest,
        "source_kind": input.source_kind,
        "source_id": input.source_id,
        "source_version": input.source_version,
        "amount": input.amount,
        "currency": input.currency,
        "beneficiary_id": input.beneficiary_id.map(|b| b.to_string()),
        "beneficiary_revision": input.beneficiary_revision,
        "policy_versions": input.policy_versions,
        "approver_spec": input.approver_spec,
        "expires_at": expires_at.to_rfc3339(),
        "impact_preview": input.impact_preview,
        "proposal_ref": input.proposal_ref,
        "requester": requester,
        "requester_auth_version": ctx.authorization_version(),
        "request_channel": ctx.channel().as_str(),
        "request_nonce": input.request_nonce,
    });

    // The approval record itself is evidence — the bound authority object
    // is citeable before any command consumes it.
    let evidence = objects::record(
        tx,
        ctx,
        &ev::RecordDocumentInput {
            document_type: "APPROVAL".to_string(),
            origin_channel: ev::OriginChannel::Api,
            received_at: None,
            retention_class: ev::RetentionClass::Accounting,
            book_id: input.book_id,
            source_media_object_id: None,
            source_bucket: "workflow".to_string(),
            source_object_key: format!("approvals/{approval_id}"),
            checksum_sha256: digest::content_digest(&binding_json),
            encryption_status: ev::EncryptionStatus::Unknown,
            detail: binding_json.clone(),
            size_bytes: Some(binding_json.to_string().len() as i64),
            version_media_object_id: None,
        },
    )
    .await?;
    let evidence_id = evidence.object.evidence_id;

    let row = tx
        .query_one(stmt(
            &format!(
                "INSERT INTO approvals (approval_id, entity_id, book_id, request_nonce, \
                 operation, contract_version, bound_digest, source_kind, source_id, \
                 source_version, amount, currency, beneficiary_id, beneficiary_revision, \
                 policy_versions, approver_spec, expires_at, impact_preview, requester, \
                 requester_membership_id, requester_auth_version, request_channel, \
                 proposal_ref, state, evidence_id) \
                 VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5,$6,$7,$8,$9,$10,$11::numeric,$12, \
                 $13::uuid,$14,$15::jsonb,$16::jsonb,$17::timestamptz,$18::jsonb,$19::jsonb, \
                 $20::uuid,$21,$22,$23,'REQUESTED',$24::uuid) \
                 ON CONFLICT (approval_id) DO NOTHING \
                 RETURNING {COLUMNS}"
            ),
            vec![
                approval_id.to_string().into(),
                ctx.entity_id().to_string().into(),
                input.book_id.map(|b| b.to_string()).into(),
                input.request_nonce.into(),
                operation.clone().into(),
                input.contract_version.into(),
                input.bound_digest.clone().into(),
                input.source_kind.clone().into(),
                input.source_id.clone().into(),
                input.source_version.into(),
                input.amount.clone().into(),
                input.currency.clone().into(),
                input.beneficiary_id.map(|b| b.to_string()).into(),
                input.beneficiary_revision.into(),
                json_bound(&input.policy_versions, "policy_versions")?.into(),
                json_bound(&input.approver_spec, "approver_spec")?.into(),
                expires_at.to_rfc3339().into(),
                json_bound(&input.impact_preview, "impact_preview")?.into(),
                json_bound(&requester, "requester")?.into(),
                ctx.membership_id().to_string().into(),
                ctx.authorization_version().into(),
                ctx.channel().as_str().into(),
                input.proposal_ref.clone().into(),
                evidence_id.to_string().into(),
            ],
        ))
        .await?;
    let approval = match row {
        Some(r) => decode(&r)?,
        None => get(tx, &approval_id)
            .await?
            .ok_or_else(|| WorkflowError::dependency("approval_fetch"))?,
    };

    // The approver queue is a WorkItem source — the review task exists the
    // moment the request commits, resolved from the approval's terminal
    // state by `resolve_source_items` when the domain decides.
    let mut work_item_id = None;
    if input.create_work_item {
        let approve_spec = approval.approver_spec.clone();
        let (item, _deduped) = super::workitem::create(
            tx,
            ctx,
            &NewWorkItem {
                item_type: "approval.required".to_string(),
                book_id: approval.book_id,
                source_kind: Some("approvals".to_string()),
                source_id: Some(approval_id.to_string()),
                source_version: Some(approval.row_version),
                title_key: "workitem.approval.required".to_string(),
                safe_parameters: serde_json::json!({
                    "operation": operation,
                    "amount": approval.amount,
                    "currency": approval.currency,
                }),
                reason_code: Some("approval_required".to_string()),
                priority: 80,
                due_at: approval.expires_at,
                queue: "approvals".to_string(),
                available_actions: serde_json::json!([
                    {
                        "action_id": "approval.approve",
                        "command_type": "workflow.approval.decide",
                        "contract_version": 1,
                        "label_key": "workitem.approval.approve",
                        "input_schema": {"approval_id": "uuid", "decision": "APPROVE"},
                        "prefilled": {"approval_id": approval_id.to_string(), "decision": "APPROVE"},
                        "risk_class": "WRITE",
                        "requires_confirmation": true,
                        "requires_approval": false,
                        "approver_spec": approve_spec,
                    },
                    {
                        "action_id": "approval.reject",
                        "command_type": "workflow.approval.decide",
                        "contract_version": 1,
                        "label_key": "workitem.approval.reject",
                        "input_schema": {"approval_id": "uuid", "decision": "REJECT"},
                        "prefilled": {"approval_id": approval_id.to_string(), "decision": "REJECT"},
                        "risk_class": "WRITE",
                        "requires_confirmation": true,
                        "requires_approval": false,
                        "approver_spec": approve_spec,
                    },
                ]),
                blocked_reasons: serde_json::json!([]),
                evidence_refs: serde_json::json!([{
                    "kind": "evidence_object",
                    "id": evidence_id.to_string(),
                }]),
                required: true,
                dedupe_key: format!("approval:{approval_id}"),
            },
        )
        .await?;
        work_item_id = Some(item.work_item_id);
        tx.execute(stmt(
            "UPDATE approvals SET work_item_id = $2::uuid, updated_at = NOW(), \
             row_version = row_version + 1 WHERE approval_id = $1::uuid",
            vec![
                approval_id.to_string().into(),
                item.work_item_id.to_string().into(),
            ],
        ))
        .await?;
    }

    let approval = get(tx, &approval_id)
        .await?
        .ok_or_else(|| WorkflowError::dependency("approval_fetch"))?;
    Ok(RequestOutcome {
        approval,
        deduplicated: false,
        work_item_id,
        evidence_id: Some(evidence_id),
    })
}

// ---------------------------------------------------------------------------
// Decide — append-only steps + terminal transitions under the row lock
// ---------------------------------------------------------------------------

/// The decision outcome inside the UoW.
pub enum DecideOutcome {
    /// The decision landed; the approval's (possibly terminal) state.
    Applied(ApprovalRow),
    /// The request expired before the decision — the row was marked
    /// EXPIRED in-tx; the caller must record a DENIED outcome so the mark
    /// and the denied receipt commit together.
    Expired(ApprovalRow),
}

/// Decide on an approval: FOR UPDATE the parent, validate eligibility,
/// append the step, re-evaluate the outcome under the lock. Two
/// concurrent deciders serialize on the row — the first commit wins the
/// transition; the loser sees the terminal state and is denied
/// `approval_terminal`. A REJECT is terminal immediately (deny
/// precedence); APPROVE reaches terminal when quorum is met.
pub async fn decide(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    approval_id: &Uuid,
    decision: ApprovalStepDecision,
    reason: Option<&str>,
) -> Result<DecideOutcome, WorkflowError> {
    let approval = get_for_update(tx, approval_id)
        .await?
        .ok_or_else(|| WorkflowError::not_found("approvals", approval_id))?;
    if approval.entity_id != ctx.entity_id() {
        return Err(WorkflowError::not_found("approvals", approval_id));
    }

    // Expired requests mark EXPIRED in-tx and surface as a recorded
    // denial — the lifecycle transition is durable.
    if approval.state == ApprovalState::Requested
        && approval
            .expires_at
            .map(|e| e <= chrono::Utc::now())
            .unwrap_or(false)
    {
        let row = tx
            .query_one(stmt(
                &format!(
                    "UPDATE approvals SET state = 'EXPIRED', decided_at = NOW(), \
                     decision_reason = 'expired', updated_at = NOW(), \
                     row_version = row_version + 1 \
                     WHERE approval_id = $1::uuid AND state = 'REQUESTED' \
                     RETURNING {COLUMNS}"
                ),
                vec![approval_id.to_string().into()],
            ))
            .await?
            .ok_or_else(|| WorkflowError::version_conflict("approvals", approval_id))?;
        let updated = decode(&row)?;
        super::workitem::resolve_source_items(
            tx,
            "approvals",
            &approval_id.to_string(),
            "approval_expired",
            inv.command_id,
        )
        .await?;
        return Ok(DecideOutcome::Expired(updated));
    }
    if approval.state != ApprovalState::Requested {
        return Err(WorkflowError::forbidden(format!(
            "approval_terminal:{}",
            approval.state.as_str()
        )));
    }

    let sod_waiver = check_eligibility(ctx, &approval).await?;

    // Double-decision is denied at the row level (UNIQUE backstop) AND
    // reads predictably — the actor already recorded a step.
    let step_id = digest::approval_step_identity(approval_id, &ctx.membership_id());
    let prior = tx
        .query_one(stmt(
            &format!(
                "SELECT {STEP_COLUMNS} FROM approval_steps \
                 WHERE approval_id = $1::uuid AND actor_membership_id = $2::uuid"
            ),
            vec![
                approval_id.to_string().into(),
                ctx.membership_id().to_string().into(),
            ],
        ))
        .await?;
    if prior.is_some() {
        return Err(WorkflowError::forbidden("already_decided"));
    }

    let seq: i32 = {
        let row = tx
            .query_one(stmt(
                "SELECT COALESCE(MAX(seq), 0)::text AS max_seq FROM approval_steps \
                 WHERE approval_id = $1::uuid",
                vec![approval_id.to_string().into()],
            ))
            .await?
            .ok_or_else(|| WorkflowError::dependency("step_seq"))?;
        req_str(&row, "max_seq")?
            .parse::<i32>()
            .map_err(|_| WorkflowError::dependency("step_seq_decode"))?
            + 1
    };

    let mut actor = serde_json::json!({
        "kind": ctx.principal().kind_str(),
        "id": ctx.principal().id().to_string(),
        "membership_id": ctx.membership_id().to_string(),
    });
    if let Some(marker) = &sod_waiver {
        // Append-only evidence: the waiver rides on the immutable step row
        // and on the command's audit event (`audit_detail.sod_waiver`).
        actor["sod_waiver"] = marker.clone();
        crate::finance::commands::uow::record_audit_note("sod_waiver", marker.clone());
        tracing::info!(
            approval_id = %approval_id,
            requester_and_decider = %ctx.principal().id(),
            "approval SoD waived: sole eligible approver"
        );
    }
    tx.execute(stmt(
        "INSERT INTO approval_steps (step_id, approval_id, seq, actor, actor_membership_id, \
         authorization_version, decision, reason) \
         VALUES ($1::uuid,$2::uuid,$3,$4::jsonb,$5::uuid,$6,$7::approval_step_decision,$8)",
        vec![
            step_id.to_string().into(),
            approval_id.to_string().into(),
            seq.into(),
            json_bound(&actor, "actor")?.into(),
            ctx.membership_id().to_string().into(),
            ctx.authorization_version().into(),
            decision.as_str().into(),
            reason.map(|r| truncate(r, MAX_REASON_LEN)).into(),
        ],
    ))
    .await?;

    // Quorum evaluation under the parent lock — REJECT is terminal
    // (deny precedence); APPROVE reaches quorum from recorded steps.
    let (approves, rejects): (i64, i64) = {
        let row = tx
            .query_one(stmt(
                "SELECT \
                   COUNT(*) FILTER (WHERE decision = 'APPROVE')::text AS approves, \
                   COUNT(*) FILTER (WHERE decision = 'REJECT')::text AS rejects \
                 FROM approval_steps WHERE approval_id = $1::uuid",
                vec![approval_id.to_string().into()],
            ))
            .await?
            .ok_or_else(|| WorkflowError::dependency("step_count"))?;
        (
            req_str(&row, "approves")?
                .parse()
                .map_err(|_| WorkflowError::dependency("approves_decode"))?,
            req_str(&row, "rejects")?
                .parse()
                .map_err(|_| WorkflowError::dependency("rejects_decode"))?,
        )
    };
    let quorum = approval
        .approver_spec
        .get("quorum")
        .and_then(|q| q.as_i64())
        .unwrap_or(1)
        .max(1);

    let new_state = if rejects > 0 {
        Some(ApprovalState::Rejected)
    } else if approves >= quorum {
        Some(ApprovalState::Approved)
    } else {
        None
    };

    let final_row = if let Some(state) = new_state {
        let decided_reason = reason
            .map(|r| truncate(r, MAX_REASON_LEN))
            .unwrap_or_else(|| {
                if state == ApprovalState::Rejected {
                    "rejected".to_string()
                } else {
                    "quorum_met".to_string()
                }
            });
        let row = tx
            .query_one(stmt(
                &format!(
                    "UPDATE approvals SET state = $2::approval_state, decided_at = NOW(), \
                     decision_reason = $3, updated_at = NOW(), \
                     row_version = row_version + 1 \
                     WHERE approval_id = $1::uuid AND state = 'REQUESTED' \
                     RETURNING {COLUMNS}"
                ),
                vec![
                    approval_id.to_string().into(),
                    state.as_str().into(),
                    decided_reason.into(),
                ],
            ))
            .await?
            .ok_or_else(|| WorkflowError::version_conflict("approvals", approval_id))?;
        let updated = decode(&row)?;

        // Resolution derives from the committed domain result — the
        // approver queue's WorkItem resolves in the same tx, stamped by
        // the deciding command's receipt.
        super::workitem::resolve_source_items(
            tx,
            "approvals",
            &approval_id.to_string(),
            &format!("approval_{}", state.as_str().to_lowercase()),
            inv.command_id,
        )
        .await?;
        updated
    } else {
        // Still REQUESTED — reload so the caller sees the step recorded.
        get(tx, approval_id)
            .await?
            .ok_or_else(|| WorkflowError::dependency("approval_fetch"))?
    };

    Ok(DecideOutcome::Applied(final_row))
}

/// Approve a request on behalf of the policy engine (ADR-0011 verdict ALLOW).
///
/// The decider of record is the recorded policy decision, never the principal
/// that requested the write. Refuses unless the decision is an ALLOW for this
/// exact operation and payload digest in this entity, so a decision for one
/// write can never release another. Everything downstream (binding, expiry,
/// single-use consumption, the execution fence) is unchanged.
pub async fn decide_by_policy(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    approval_id: &Uuid,
    decision: &PolicyDecisionRow,
) -> Result<ApprovalRow, WorkflowError> {
    let approval = get_for_update(tx, approval_id)
        .await?
        .ok_or_else(|| WorkflowError::not_found("approvals", approval_id))?;
    if approval.entity_id != ctx.entity_id() || decision.entity_id != ctx.entity_id() {
        return Err(WorkflowError::not_found("approvals", approval_id));
    }
    if decision.outcome != PolicyEffect::Allow
        || decision.command_type != approval.operation
        || decision.payload_digest != approval.bound_digest
    {
        return Err(WorkflowError::forbidden("policy_decision_mismatch"));
    }
    if approval.state != ApprovalState::Requested {
        return Err(WorkflowError::forbidden(format!(
            "approval_terminal:{}",
            approval.state.as_str()
        )));
    }
    if approval
        .expires_at
        .map(|e| e <= chrono::Utc::now())
        .unwrap_or(false)
    {
        return Err(WorkflowError::forbidden("approval_expired"));
    }

    let actor_membership = digest::policy_actor_identity(&decision.decision_id);
    let step_id = digest::approval_step_identity(approval_id, &actor_membership);
    let actor = serde_json::json!({
        "kind": "POLICY",
        "decision_id": decision.decision_id.to_string(),
        "policy_set_id": decision.policy_set_id.map(|s| s.to_string()),
        "policy_revision": decision.policy_revision,
        "requested_by": principal_json(ctx),
    });
    tx.execute(stmt(
        "INSERT INTO approval_steps (step_id, approval_id, seq, actor, actor_membership_id, \
         authorization_version, decision, reason) \
         VALUES ($1::uuid,$2::uuid,1,$3::jsonb,$4::uuid,$5,'APPROVE'::approval_step_decision,$6)",
        vec![
            step_id.to_string().into(),
            approval_id.to_string().into(),
            json_bound(&actor, "actor")?.into(),
            actor_membership.to_string().into(),
            ctx.authorization_version().into(),
            truncate(
                &format!("policy {} allowed", decision.policy_revision),
                MAX_REASON_LEN,
            )
            .into(),
        ],
    ))
    .await?;

    let row = tx
        .query_one(stmt(
            &format!(
                "UPDATE approvals SET state = 'APPROVED'::approval_state, decided_at = NOW(), \
                 decision_reason = 'policy_allow', updated_at = NOW(), \
                 row_version = row_version + 1 \
                 WHERE approval_id = $1::uuid AND state = 'REQUESTED' \
                 RETURNING {COLUMNS}"
            ),
            vec![approval_id.to_string().into()],
        ))
        .await?
        .ok_or_else(|| WorkflowError::version_conflict("approvals", approval_id))?;
    let updated = decode(&row)?;
    super::workitem::resolve_source_items(
        tx,
        "approvals",
        &approval_id.to_string(),
        "approval_approved",
        inv.command_id,
    )
    .await?;
    Ok(updated)
}

/// The `sod` value that forbids a requester from deciding their own request.
pub const SOD_REQUESTER_NEQ_APPROVER: &str = "requester_neq_approver";

/// Verdict of the self-approval (separation-of-duties) gate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SodVerdict {
    /// The rule does not bar this decider.
    Allowed,
    /// The requester decides their own request because they are the only
    /// eligible approver in the workspace (see the contract note
    /// "Sole-approver waiver"); the decision carries an audit marker.
    Waived { eligible_count: usize },
    /// Denied: another eligible approver must decide.
    SelfApproval,
}

/// Pure self-approval decision.
///
/// - `eligible_user_ids`: the ACTIVE *user* principals eligible to decide
///   this approval (service principals are never passed and never counted).
/// - The waiver applies only when the decider is the requester, the rule
///   is `requester_neq_approver`, the waiver is enabled, the decider is a
///   user, quorum is at most 1, and the decider is the one and only
///   distinct eligible approver.
pub fn sod_verdict(
    sod: &str,
    requester_id: Option<Uuid>,
    decider_id: Uuid,
    decider_is_user: bool,
    eligible_user_ids: &[Uuid],
    quorum: i64,
    waiver_enabled: bool,
) -> SodVerdict {
    if sod != SOD_REQUESTER_NEQ_APPROVER || requester_id != Some(decider_id) {
        return SodVerdict::Allowed;
    }
    if !waiver_enabled || !decider_is_user || quorum > 1 {
        return SodVerdict::SelfApproval;
    }
    let mut distinct: Vec<Uuid> = eligible_user_ids.to_vec();
    distinct.sort_unstable();
    distinct.dedup();
    if distinct.len() == 1 && distinct[0] == decider_id {
        SodVerdict::Waived { eligible_count: 1 }
    } else {
        SodVerdict::SelfApproval
    }
}

/// The machine-readable audit marker recorded with a waived decision.
pub fn sod_waiver_marker(eligible_count: usize) -> serde_json::Value {
    serde_json::json!({
        "rule": SOD_REQUESTER_NEQ_APPROVER,
        "reason": "sole_eligible_approver",
        "eligible_count": eligible_count,
    })
}

/// One ACTIVE membership of the entity, as read from the catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityMember {
    pub membership_id: Uuid,
    /// `None` for service-principal memberships.
    pub user_id: Option<Uuid>,
    /// The built-in role, or the role the workspace defined.
    pub access: access::Source,
    pub granted_scopes: Vec<String>,
}

/// The distinct ACTIVE user principals eligible to decide an approval with
/// this `approver_spec`, applying the same rules as the eligibility switch
/// in [`check_eligibility`]. Service-principal memberships never count.
pub fn eligible_user_ids(spec: &serde_json::Value, members: &[EntityMember]) -> Vec<Uuid> {
    let kind = spec
        .get("kind")
        .and_then(|k| k.as_str())
        .unwrap_or("any_member");
    let mut out: Vec<Uuid> = members
        .iter()
        .filter(|m| match kind {
            "memberships" => spec
                .get("membership_ids")
                .and_then(|v| v.as_array())
                .map(|ids| {
                    let mine = m.membership_id.to_string();
                    ids.iter().any(|v| v.as_str() == Some(mine.as_str()))
                })
                .unwrap_or(false),
            "capability" => spec
                .get("capability")
                .and_then(|c| c.as_str())
                .map(|cap| {
                    m.access
                        .capabilities(&m.granted_scopes)
                        .iter()
                        .any(|c| c == cap)
                })
                .unwrap_or(false),
            "any_member" => true,
            _ => false,
        })
        .filter_map(|m| m.user_id)
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// Read the entity's ACTIVE memberships from the catalog in ONE statement
/// (a single consistent snapshot). Platform-deactivated users hold no
/// authority, mirroring the context resolver's gate.
pub async fn load_entity_members(
    catalog: &sea_orm::DatabaseConnection,
    entity_id: Uuid,
) -> Result<Vec<EntityMember>, WorkflowError> {
    let rows = catalog
        .query_all(stmt(
            &format!(
                "SELECT m.id::text AS membership_id, m.user_id::text AS user_id, \
                        m.granted_scopes AS granted_scopes, {} \
                 FROM global_catalog.entity_memberships m {} \
                 WHERE m.entity_id = $1::uuid AND m.status = 'ACTIVE' \
                   AND (m.user_id IS NULL OR COALESCE( \
                        (SELECT u.is_active FROM global_catalog.users u WHERE u.id = m.user_id), \
                        TRUE))",
                access::SOURCE_COLUMNS,
                access::SOURCE_JOINS,
            ),
            vec![entity_id.to_string().into()],
        ))
        .await
        .map_err(WorkflowError::storage)?;
    rows.iter()
        .map(|row| {
            Ok(EntityMember {
                membership_id: req_uuid(opt_str(row, "membership_id")?, "membership_id")?,
                user_id: opt_uuid(opt_str(row, "user_id")?, "user_id")?,
                access: access::Source::from_row(row).map_err(WorkflowError::storage)?,
                granted_scopes: row
                    .try_get::<Vec<String>>("", "granted_scopes")
                    .map_err(WorkflowError::storage)?,
            })
        })
        .collect()
}

/// The reference prefix the governed AI gate writes on every approval it
/// requests (`copilot:{anchor}`).
pub const AI_PROPOSAL_REF_PREFIX: &str = "copilot:";

/// Is this a held AI approval: an AI write the policy (or a floor, or a
/// separation-of-duties rule) put in front of a person, still `REQUESTED`?
/// Nothing runs the write when such an approval is approved (the executor of
/// `design-2b.md` T16 does not exist), so it is never offered for approval:
/// `workflow.approval.decide` refuses an APPROVE of it, and Needs you shows it
/// with Reject only. The reference alone decides, not the channel: a requester
/// can write any reference, and a request that borrows the AI prefix is only
/// ever made un-approvable, never approvable.
pub fn is_held_ai(approval: &ApprovalRow) -> bool {
    approval.state == ApprovalState::Requested
        && approval
            .proposal_ref
            .as_deref()
            .is_some_and(|r| r.starts_with(AI_PROPOSAL_REF_PREFIX))
}

/// Whether a caller may decide an approval, by the one rule the decision
/// command and the Needs you read share.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Eligibility {
    /// The `approver_spec` admits the caller and separation of duties does not
    /// bar them. `waiver` carries the audit marker when the sole-approver
    /// waiver is what let a requester decide their own request.
    Eligible { waiver: Option<serde_json::Value> },
    /// The caller is an eligible approver but is the requester under a
    /// separation-of-duties rule with no waiver: another person must decide.
    SodBlocked,
    /// The `approver_spec` does not admit the caller.
    NotEligible,
}

/// Does `eligibility` need the workspace's active members to answer? Only the
/// narrow sole-approver waiver does: the caller is the requester under
/// `requester_neq_approver`, the waiver is on, they are a user, and quorum is
/// at most one. Every other answer is read from the approval and the caller.
pub fn waiver_needs_members(ctx: &ResolvedExecutionContext, approval: &ApprovalRow) -> bool {
    waiver_needs_members_with(ctx, approval, crate::config::solo_sod_waiver_enabled())
}

fn requester_of(approval: &ApprovalRow) -> Option<Uuid> {
    approval
        .requester
        .get("id")
        .and_then(|v| v.as_str())
        .and_then(|s| Uuid::parse_str(s).ok())
}

fn quorum_of(spec: &serde_json::Value) -> i64 {
    spec.get("quorum")
        .and_then(|q| q.as_i64())
        .unwrap_or(1)
        .max(1)
}

fn sod_of(spec: &serde_json::Value) -> &str {
    spec.get("sod").and_then(|s| s.as_str()).unwrap_or("none")
}

/// Set to `false` on an approval whose requester chose who may decide it, so
/// that naming only oneself is not being the only person who could.
const SOLE_APPROVER_WAIVER: &str = "sole_approver_waiver";

/// The approver rules of a request that came from outside the server. The
/// requester may say how many must approve and narrow who, but not that they may
/// approve it themselves: a second person decides, unless anybody may and the
/// workspace has one member.
pub fn caller_spec(spec: serde_json::Value) -> serde_json::Value {
    let mut rules = match spec {
        serde_json::Value::Object(rules) => rules,
        _ => serde_json::Map::new(),
    };
    // Only the policy engine records itself as the one that decides.
    rules.remove("decider");
    rules.remove(SOLE_APPROVER_WAIVER);
    rules.insert("sod".into(), SOD_REQUESTER_NEQ_APPROVER.into());
    let anybody = rules
        .get("kind")
        .is_none_or(|kind| kind.as_str() == Some("any_member"));
    if !anybody {
        rules.insert(SOLE_APPROVER_WAIVER.into(), false.into());
    }
    serde_json::Value::Object(rules)
}

/// [`waiver_needs_members`] with the waiver switch passed in.
pub fn waiver_needs_members_with(
    ctx: &ResolvedExecutionContext,
    approval: &ApprovalRow,
    waiver_enabled: bool,
) -> bool {
    let spec = &approval.approver_spec;
    sod_of(spec) == SOD_REQUESTER_NEQ_APPROVER
        && requester_of(approval) == Some(ctx.principal().id())
        && waiver_enabled
        && spec.get(SOLE_APPROVER_WAIVER) != Some(&serde_json::Value::Bool(false))
        && matches!(ctx.principal(), Principal::User(_))
        && quorum_of(spec) <= 1
}

/// Eligibility + separation of duties, as a pure function of the caller, the
/// approval and (only for the waiver, see [`waiver_needs_members`]) the
/// workspace's active members. `kind`: "memberships" (explicit membership
/// set), "capability" (a capability token any holder satisfies), or
/// "any_member" (any ACTIVE membership). SoD `requester_neq_approver` bars a
/// requester from deciding their own request, except for the narrow
/// sole-approver waiver (see [`sod_verdict`]).
pub fn eligibility(
    ctx: &ResolvedExecutionContext,
    approval: &ApprovalRow,
    members: &[EntityMember],
) -> Eligibility {
    eligibility_with(
        ctx,
        approval,
        members,
        crate::config::solo_sod_waiver_enabled(),
    )
}

/// [`eligibility`] with the waiver switch passed in, so tests need not depend
/// on the process environment.
pub fn eligibility_with(
    ctx: &ResolvedExecutionContext,
    approval: &ApprovalRow,
    members: &[EntityMember],
    waiver_enabled: bool,
) -> Eligibility {
    let spec = &approval.approver_spec;
    let kind = spec
        .get("kind")
        .and_then(|k| k.as_str())
        .unwrap_or("any_member");

    let admitted = match kind {
        "memberships" => spec
            .get("membership_ids")
            .and_then(|v| v.as_array())
            .map(|ids| {
                let mine = ctx.membership_id().to_string();
                ids.iter().any(|v| v.as_str() == Some(mine.as_str()))
            })
            .unwrap_or(false),
        "capability" => spec
            .get("capability")
            .and_then(|c| c.as_str())
            .map(|cap| ctx.has_capability(cap))
            .unwrap_or(false),
        "any_member" => true,
        _ => false,
    };
    if !admitted {
        return Eligibility::NotEligible;
    }

    let eligible_users = if waiver_needs_members_with(ctx, approval, waiver_enabled) {
        eligible_user_ids(spec, members)
    } else {
        Vec::new()
    };
    match sod_verdict(
        sod_of(spec),
        requester_of(approval),
        ctx.principal().id(),
        matches!(ctx.principal(), Principal::User(_)),
        &eligible_users,
        quorum_of(spec),
        waiver_enabled,
    ) {
        SodVerdict::Allowed => Eligibility::Eligible { waiver: None },
        SodVerdict::Waived { eligible_count } => Eligibility::Eligible {
            waiver: Some(sod_waiver_marker(eligible_count)),
        },
        SodVerdict::SelfApproval => Eligibility::SodBlocked,
    }
}

/// The decision command's eligibility check: [`eligibility`] over the members
/// the waiver needs, refused as `not_an_approver` or `self_approval`. A waived
/// decision returns the audit marker the caller records.
async fn check_eligibility(
    ctx: &ResolvedExecutionContext,
    approval: &ApprovalRow,
) -> Result<Option<serde_json::Value>, WorkflowError> {
    // The membership snapshot is only read when a waiver is actually
    // possible; every other decision never touches the catalog.
    let members = if waiver_needs_members(ctx, approval) {
        match crate::finance::commands::uow::ambient_catalog() {
            Some(catalog) => load_entity_members(&catalog, ctx.entity_id()).await?,
            // No catalog handle (called outside a unit of work): the waiver
            // cannot be proven, so the strict rule applies.
            None => Vec::new(),
        }
    } else {
        Vec::new()
    };
    match eligibility(ctx, approval, &members) {
        Eligibility::Eligible { waiver } => Ok(waiver),
        Eligibility::SodBlocked => Err(WorkflowError::self_approval()),
        Eligibility::NotEligible => Err(WorkflowError::forbidden("not_an_approver")),
    }
}

// ---------------------------------------------------------------------------
// Verify binding — the execution-claim revalidation (§8.2)
// ---------------------------------------------------------------------------

/// Revalidate the bound approval inside the consuming command's UoW.
/// Fail-closed classes:
/// - `Err(FORBIDDEN)` — the approval exists but never bound this command
///   (digest/scope mismatch), or the actor lacks authority;
/// - `Err(APPROVAL_REQUIRED)` — the approval is REQUESTED/REJECTED — the
///   command has no valid approval;
/// - `Err(APPROVAL_STALE)` — the bound facts moved: expiry, revocation,
///   consumption by another command, or an observed version/revision
///   drift;
/// - `Ok(row)` — the approval binds this command; `consume_binding`
///   stamps consumption once every other gate has passed.
///
/// `observed` carries the resource facts the handler re-read under the
/// same locks (the material-change check).
pub async fn verify_binding(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    approval_id: &Uuid,
    bound_digest: &str,
    observed: &ObservedFacts,
) -> Result<ApprovalRow, WorkflowError> {
    let approval = get_for_update(tx, approval_id)
        .await?
        .ok_or_else(|| WorkflowError::forbidden("approval_ref_invalid"))?;

    // Scope — an approval for a different entity/book never binds.
    if approval.entity_id != ctx.entity_id() || approval.book_id != ctx.book_id() {
        return Err(WorkflowError::forbidden("approval_scope_mismatch"));
    }
    // Bound digest — the exact intent, fail closed on any drift.
    if approval.bound_digest != bound_digest {
        return Err(WorkflowError::forbidden("approval_digest_mismatch"));
    }
    // State.
    match approval.state {
        ApprovalState::Requested => {
            return Err(WorkflowError::approval_required("approval_pending"))
        }
        ApprovalState::Rejected => {
            return Err(WorkflowError::approval_required("approval_rejected"))
        }
        ApprovalState::Expired => return Err(WorkflowError::approval_stale("approval_expired")),
        ApprovalState::Revoked => return Err(WorkflowError::approval_stale("approval_revoked")),
        ApprovalState::Approved => {}
    }
    // TTL — an approval past expiry at claim time transitions to EXPIRED
    // inside this tx (the mark persists iff the caller records the denial;
    // the rejection itself is what must fail closed either way).
    if approval
        .expires_at
        .map(|e| e <= chrono::Utc::now())
        .unwrap_or(false)
    {
        tx.execute(stmt(
            "UPDATE approvals SET state = 'EXPIRED', decided_at = NOW(), \
             decision_reason = 'expired', updated_at = NOW(), \
             row_version = row_version + 1 \
             WHERE approval_id = $1::uuid AND state = 'APPROVED'",
            vec![approval_id.to_string().into()],
        ))
        .await?;
        return Err(WorkflowError::approval_stale("approval_expired"));
    }
    // Single-use — a different command id consuming the same approval is a
    // replayable intent a second command must not ride on.
    match approval.consumed_command_id {
        Some(c) if c != inv.command_id => {
            return Err(WorkflowError::approval_stale("approval_consumed"))
        }
        _ => {}
    }
    // Bound resource version — material change invalidates (§8.2).
    if let (Some(bound), Some(observed_v)) = (approval.source_version, observed.source_version) {
        if bound != observed_v {
            return Err(WorkflowError::approval_stale("source_version_moved"));
        }
    }
    // Payee bank-detail change invalidates a payment approval.
    if let (Some(bound), Some(observed_r)) =
        (approval.beneficiary_revision, observed.beneficiary_revision)
    {
        if bound != observed_r {
            return Err(WorkflowError::approval_stale("beneficiary_moved"));
        }
    }

    Ok(approval)
}

/// Consume a checked binding — the bound command's identity is stamped
/// atomically and the APPROVED_BY evidence edge lands on the executing
/// command's receipt (in-scope in the same tx). Called only after every
/// other gate passed so a denied command never consumes authority.
pub async fn consume_binding(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    approval: &ApprovalRow,
) -> Result<ApprovalRow, WorkflowError> {
    tx.execute(stmt(
        "UPDATE approvals SET consumed_command_id = $2::uuid, updated_at = NOW(), \
         row_version = row_version + 1 \
         WHERE approval_id = $1::uuid AND state = 'APPROVED' \
         AND (consumed_command_id IS NULL OR consumed_command_id = $2::uuid)",
        vec![
            approval.approval_id.to_string().into(),
            inv.command_id.to_string().into(),
        ],
    ))
    .await?;

    if let Some(evidence_id) = approval.evidence_id {
        links::append(
            tx,
            ctx,
            &ev::LinkInput {
                evidence_id,
                link_kind: ev::LinkKind::ApprovedBy,
                target_kind: ev::TargetKind::CommandReceipt,
                target_id: inv.command_id,
                effect_index: None,
                detail: serde_json::json!({
                    "approval_id": approval.approval_id.to_string(),
                    "operation": approval.operation,
                    "bound_digest": approval.bound_digest,
                }),
            },
        )
        .await?;
    }

    get(tx, &approval.approval_id)
        .await?
        .ok_or_else(|| WorkflowError::dependency("approval_fetch"))
}

// ---------------------------------------------------------------------------
// Revocation + expiry sweep
// ---------------------------------------------------------------------------

/// Revoke a live approval — the requester or a holder of the
/// `policy.manage` capability. Committed effects remain facts; the revoked
/// authority can no longer bind a command.
pub async fn revoke(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    approval_id: &Uuid,
    reason: Option<&str>,
) -> Result<ApprovalRow, WorkflowError> {
    let approval = get_for_update(tx, approval_id)
        .await?
        .ok_or_else(|| WorkflowError::not_found("approvals", approval_id))?;
    if approval.entity_id != ctx.entity_id() {
        return Err(WorkflowError::not_found("approvals", approval_id));
    }
    if approval.consumed_command_id.is_some() {
        return Err(WorkflowError::forbidden("approval_consumed"));
    }
    if !matches!(
        approval.state,
        ApprovalState::Requested | ApprovalState::Approved
    ) {
        return Err(WorkflowError::forbidden(format!(
            "approval_terminal:{}",
            approval.state.as_str()
        )));
    }
    let requester_id = approval
        .requester
        .get("id")
        .and_then(|v| v.as_str())
        .and_then(|s| Uuid::parse_str(s).ok());
    let authorized =
        requester_id == Some(ctx.principal().id()) || ctx.has_capability(capability::POLICY_MANAGE);
    if !authorized {
        return Err(WorkflowError::forbidden("revoke_forbidden"));
    }
    let row = tx
        .query_one(stmt(
            &format!(
                "UPDATE approvals SET state = 'REVOKED', decided_at = NOW(), \
                 decision_reason = $2, updated_at = NOW(), row_version = row_version + 1 \
                 WHERE approval_id = $1::uuid AND state IN ('REQUESTED','APPROVED') \
                 RETURNING {COLUMNS}"
            ),
            vec![
                approval_id.to_string().into(),
                reason
                    .map(|r| truncate(r, MAX_REASON_LEN))
                    .unwrap_or_else(|| "revoked".to_string())
                    .into(),
            ],
        ))
        .await?
        .ok_or_else(|| WorkflowError::version_conflict("approvals", approval_id))?;
    let updated = decode(&row)?;
    super::workitem::resolve_source_items(
        tx,
        "approvals",
        &approval_id.to_string(),
        "approval_revoked",
        inv.command_id,
    )
    .await?;
    Ok(updated)
}

/// Mark overdue REQUESTED rows EXPIRED — the lazy-transition sweep a
/// scheduled worker or the verify path calls inside its UoW.
pub async fn expire_overdue(tx: &DatabaseTransaction) -> Result<i64, WorkflowError> {
    let result = tx
        .execute(stmt(
            "UPDATE approvals SET state = 'EXPIRED', decided_at = NOW(), \
             decision_reason = 'expired', updated_at = NOW(), row_version = row_version + 1 \
             WHERE state = 'REQUESTED' AND expires_at <= NOW()",
            vec![],
        ))
        .await?;
    Ok(result.rows_affected() as i64)
}

#[cfg(test)]
mod sod_tests {
    use super::*;
    use serde_json::json;

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    const RULE: &str = SOD_REQUESTER_NEQ_APPROVER;

    fn verdict(
        sod: &str,
        requester: Option<Uuid>,
        decider: Uuid,
        is_user: bool,
        eligible: &[Uuid],
        quorum: i64,
        enabled: bool,
    ) -> SodVerdict {
        sod_verdict(sod, requester, decider, is_user, eligible, quorum, enabled)
    }

    #[test]
    fn multi_person_self_approval_is_denied() {
        let a = id(1);
        let b = id(2);
        assert_eq!(
            verdict(RULE, Some(a), a, true, &[a, b], 1, true),
            SodVerdict::SelfApproval
        );
    }

    #[test]
    fn sole_eligible_approver_is_waived_with_count_one() {
        let a = id(1);
        assert_eq!(
            verdict(RULE, Some(a), a, true, &[a], 1, true),
            SodVerdict::Waived { eligible_count: 1 }
        );
        // Duplicates collapse: still one distinct principal.
        assert_eq!(
            verdict(RULE, Some(a), a, true, &[a, a], 1, true),
            SodVerdict::Waived { eligible_count: 1 }
        );
    }

    #[test]
    fn quorum_above_one_is_never_waived() {
        let a = id(1);
        assert_eq!(
            verdict(RULE, Some(a), a, true, &[a], 2, true),
            SodVerdict::SelfApproval
        );
    }

    #[test]
    fn requester_other_than_decider_is_unaffected() {
        let a = id(1);
        let b = id(2);
        assert_eq!(
            verdict(RULE, Some(a), b, true, &[a, b], 1, true),
            SodVerdict::Allowed
        );
        assert_eq!(
            verdict(RULE, None, b, true, &[b], 1, true),
            SodVerdict::Allowed
        );
        // The other rule values never block.
        assert_eq!(
            verdict("none", Some(a), a, true, &[a, b], 1, true),
            SodVerdict::Allowed
        );
    }

    #[test]
    fn kill_switch_off_restores_strict_denial() {
        let a = id(1);
        assert_eq!(
            verdict(RULE, Some(a), a, true, &[a], 1, false),
            SodVerdict::SelfApproval
        );
    }

    #[test]
    fn service_principal_is_never_waived() {
        let sp = id(9);
        assert_eq!(
            verdict(RULE, Some(sp), sp, false, &[sp], 1, true),
            SodVerdict::SelfApproval
        );
    }

    #[test]
    fn empty_or_foreign_eligible_sets_are_not_waived() {
        let a = id(1);
        let b = id(2);
        assert_eq!(
            verdict(RULE, Some(a), a, true, &[], 1, true),
            SodVerdict::SelfApproval
        );
        assert_eq!(
            verdict(RULE, Some(a), a, true, &[b], 1, true),
            SodVerdict::SelfApproval
        );
    }

    #[test]
    fn marker_is_machine_readable() {
        assert_eq!(
            sod_waiver_marker(1),
            json!({
                "rule": "requester_neq_approver",
                "reason": "sole_eligible_approver",
                "eligible_count": 1
            })
        );
    }

    fn member(n: u128, user: Option<u128>, role: &str, scopes: &[&str]) -> EntityMember {
        EntityMember {
            membership_id: id(n),
            user_id: user.map(id),
            access: access::Source::BuiltIn(role.to_string()),
            granted_scopes: scopes.iter().map(|s| s.to_string()).collect(),
        }
    }

    const ALL_SCOPES: &[&str] = &["ledger:read", "ledger:write", "invoice:approve"];

    #[test]
    fn memberships_kind_counts_only_listed_active_user_members() {
        let members = vec![
            member(10, Some(1), "COMPANY_OWNER", ALL_SCOPES),
            member(11, Some(2), "DATA_ENTRY", &[]),
            member(12, None, "COMPANY_OWNER", ALL_SCOPES), // service principal
        ];
        let spec = json!({"kind": "memberships", "membership_ids": [id(10).to_string(), id(12).to_string()]});
        // The service principal's membership is listed but never counts.
        assert_eq!(eligible_user_ids(&spec, &members), vec![id(1)]);
        // A listed id that is not an ACTIVE entity membership is ignored.
        let spec = json!({"kind": "memberships", "membership_ids": [id(99).to_string()]});
        assert!(eligible_user_ids(&spec, &members).is_empty());
    }

    #[test]
    fn capability_kind_uses_role_and_granted_scopes() {
        let members = vec![
            member(10, Some(1), "COMPANY_OWNER", ALL_SCOPES),
            // Right role, but scope not granted: capability is gated off.
            member(11, Some(2), "FINANCE_MANAGER", &["ledger:read"]),
            member(12, Some(3), "FINANCE_MANAGER", ALL_SCOPES),
            member(13, Some(4), "EXTERNAL_AUDITOR", ALL_SCOPES),
        ];
        let spec = json!({"kind": "capability", "capability": "bill:approve"});
        assert_eq!(eligible_user_ids(&spec, &members), vec![id(1), id(3)]);
        let solo = vec![member(10, Some(1), "COMPANY_OWNER", ALL_SCOPES)];
        assert_eq!(eligible_user_ids(&spec, &solo), vec![id(1)]);
    }

    #[test]
    fn any_member_and_unknown_kinds() {
        let members = vec![
            member(10, Some(1), "DATA_ENTRY", &[]),
            member(11, Some(1), "COMPANY_OWNER", ALL_SCOPES), // same user twice
            member(12, None, "COMPANY_OWNER", ALL_SCOPES),
        ];
        assert_eq!(
            eligible_user_ids(&json!({"kind": "any_member"}), &members),
            vec![id(1)]
        );
        assert_eq!(eligible_user_ids(&json!({}), &members), vec![id(1)]);
        assert!(eligible_user_ids(&json!({"kind": "bogus"}), &members).is_empty());
    }

    #[test]
    fn self_approval_error_keeps_stable_code_and_reason() {
        let e = WorkflowError::self_approval();
        assert_eq!(e.code(), "FORBIDDEN");
        assert_eq!(e.reason(), "self_approval");
        assert_eq!(
            e.next_action(),
            "another eligible approver must decide this request"
        );
    }
}
