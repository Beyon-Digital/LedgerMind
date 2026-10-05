//! The shared copilot Act gate (HC06).
//!
//! Every copilot-initiated journal write on an activated tenant — an
//! approved run proposal, a manual `tools/invoke` (REST or MCP
//! `tools/call`), or a `command_gate` caller (accept-suggestion,
//! automation runner) — dispatches through this one canonical chain:
//!
//!   lane probe (entity + ACTIVE PRIMARY book)
//!     → `resolve_mcp` (the true copilot channel — MCP-class claims)
//!     → `grounding::journal_intent_for` (payload validated by
//!       `plan::decode` before anything is staged)
//!     → `workflow::request_approval` (the bound approval records the
//!       exact intent digest, approver spec, and acting principal)
//!     → `workflow::decide_approval` (the human decision the run's
//!       proposal resolution already captured is bound into the
//!       canonical chain — `sod:"none"`, quorum 1)
//!     → `grounding::execute` (`journal.post` envelope: mint claim +
//!       verify/consume the bound approval inside the handler tx —
//!       authority is re-resolved and re-checked at the execution fence,
//!       never trusted from staging time)
//!
//! The result maps onto the perimeter's verdict vocabulary so
//! `copilot::tools::ToolInvocation::outcome` reads `Committed`/`Denied`/
//! `Failed`/`Ambiguous` the same way it always has — including
//! `CommittedUnverified` surfacing as *pending* (`Ambiguous`), never a
//! retryable failure.
//!
//! Denials (authorization refused anywhere in the chain, recorded DENIED
//! receipts) and failures (domain/infrastructure errors after dispatch
//! began) are distinct: `denied` is the refuse-without-write case.

use serde_json::Value;
use uuid::Uuid;

use crate::accounting::canonical::{self, LaneScope};
use crate::auth::TenantContext;
use crate::db::{self, DbRegistry};
use crate::errors::PersistenceError;
use crate::finance::authorization::{self, RequestSelection};
use crate::finance::commands::types::ReceiptState;
use crate::finance::commands::uow::Execution;
use crate::finance::context::error as vocab;
use crate::finance::copilot::grounding::{self, BridgedOutcome, ProposalRequest};
use crate::finance::workflow::service as workflow_service;
use crate::finance::workflow::types::ApprovalStepDecision;
use crate::ledger;

/// Semantic verdict of one gated Act dispatch — the same vocabulary
/// `copilot::tools::EffectOutcome` publishes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActVerdict {
    /// `journal.post` committed (or replayed a prior commit).
    Committed,
    /// Refused — failed authority check or a recorded DENIED receipt.
    /// Nothing was written by this dispatch.
    Denied,
    /// Domain failure after dispatch began (plan/decode/closed period).
    Failed,
    /// Reached the command layer with no authoritative verdict —
    /// `CommittedUnverified` ("committed; verification pending") or an
    /// ambiguous receipt state. Surfaces as pending, never as failure.
    Ambiguous,
}

/// The truthful outcome of one gated Act dispatch, with the canonical
/// breadcrumbs (approval/digest/command) attached for the envelope.
#[derive(Debug)]
pub struct ActGateResult {
    pub verdict: ActVerdict,
    /// `committed_version` of the journal.post receipt when known.
    pub aggregate_version: i32,
    /// The denial/failure detail (`code:reason` or a bare reason).
    pub error: Option<String>,
    /// The execute command replayed a prior commit for this dispatch.
    pub deduplicated: bool,
    /// The bound approval minted for this dispatch (`None` when staging
    /// failed before `approval.request` returned).
    pub approval_id: Option<Uuid>,
    /// The exact intent digest the approval binds (`execute` verifies it
    /// verbatim — a changed plan cannot execute under this approval).
    pub bound_digest: Option<String>,
    /// The `journal.post` command receipt id when dispatch reached it.
    pub command_id: Option<Uuid>,
    /// `PENDING_NOTE` when the verdict is committed-but-unverified.
    pub pending_note: Option<String>,
}

impl ActGateResult {
    /// Lift onto `copilot::tools::EffectOutcome` — invoked ≠ committed;
    /// pending ≠ failure.
    pub fn effect_outcome(&self) -> crate::copilot::tools::EffectOutcome {
        use crate::copilot::tools::EffectOutcome;
        match self.verdict {
            ActVerdict::Committed => EffectOutcome::Succeeded,
            ActVerdict::Denied => EffectOutcome::Denied,
            ActVerdict::Failed => EffectOutcome::Failed,
            ActVerdict::Ambiguous => EffectOutcome::Ambiguous,
        }
    }

    /// Map onto the legacy `CommitOutcome` vocabulary `command_gate`
    /// publishes (`GateOutcome::from_commit` consumes it). The denied/
    /// pending distinction is carried on [`Self::verdict`], which the gate
    /// maps onto `authorization_denied`/`status` separately.
    pub fn to_commit_outcome(&self) -> ledger::CommitOutcome {
        ledger::CommitOutcome {
            success: self.verdict == ActVerdict::Committed,
            execution_code: if self.verdict == ActVerdict::Committed {
                0
            } else {
                ledger::EXECUTION_CODE_VALIDATION_ERROR
            },
            dynamic_version: self.aggregate_version,
            tracking_error: self.error.clone().unwrap_or_default(),
            deduplicated: self.deduplicated,
        }
    }
}

fn committed(
    aggregate_version: i32,
    deduplicated: bool,
    handle: &grounding::ProposalHandle,
    command_id: Option<Uuid>,
) -> ActGateResult {
    ActGateResult {
        verdict: ActVerdict::Committed,
        aggregate_version,
        error: None,
        deduplicated,
        approval_id: Some(handle.approval_id),
        bound_digest: Some(handle.bound_digest.clone()),
        command_id,
        pending_note: None,
    }
}

fn denied(
    error: String,
    approval_id: Option<Uuid>,
    bound_digest: Option<String>,
    command_id: Option<Uuid>,
) -> ActGateResult {
    ActGateResult {
        verdict: ActVerdict::Denied,
        aggregate_version: 0,
        error: Some(error),
        deduplicated: false,
        approval_id,
        bound_digest,
        command_id,
        pending_note: None,
    }
}

fn failed(
    error: String,
    approval_id: Option<Uuid>,
    bound_digest: Option<String>,
    command_id: Option<Uuid>,
) -> ActGateResult {
    ActGateResult {
        verdict: ActVerdict::Failed,
        aggregate_version: 0,
        error: Some(error),
        deduplicated: false,
        approval_id,
        bound_digest,
        command_id,
        pending_note: None,
    }
}

fn ambiguous(
    pending_note: Option<String>,
    approval_id: Option<Uuid>,
    bound_digest: Option<String>,
    command_id: Option<Uuid>,
) -> ActGateResult {
    ActGateResult {
        verdict: ActVerdict::Ambiguous,
        aggregate_version: 0,
        error: None,
        deduplicated: false,
        approval_id,
        bound_digest,
        command_id,
        pending_note,
    }
}

/// The refusal-class command codes — refused authority/approval states map
/// to `Denied`; anything else maps to `Failed`.
fn refusal(code: &str) -> bool {
    matches!(
        code,
        vocab::FORBIDDEN
            | vocab::APPROVAL_REQUIRED
            | vocab::APPROVAL_STALE
            | vocab::RESOURCE_NOT_FOUND
    )
}

/// Submit one copilot journal tool payload through the canonical chain.
///
/// `tool` is the registry name that dispatched (`submit_journal_entry` or
/// `post_taxed_entry`) — the bound-approval authority check runs under the
/// tool's own required scope. `payload` is the wire journal object
/// (`{description, value_date, lines:[...]}` — `accounting::journal_payload`
/// output, `tax` objects passthrough).
///
/// `execution_id` anchors idempotency: every command in the chain derives
/// its key from it, so a retried dispatch of the same durable execution
/// replays the recorded receipts instead of re-staging. Without an
/// execution (manual invoke) each call mints a fresh anchor — an honest
/// new dispatch.
///
/// Returns `Err` only for infrastructure failures; every refused or failed
/// dispatch returns a typed [`ActGateResult`].
pub async fn submit_journal(
    registry: &DbRegistry,
    ctx: &TenantContext,
    tool: &str,
    payload: &Value,
    execution_id: Option<Uuid>,
) -> Result<ActGateResult, PersistenceError> {
    // Lane probe (tenant-scoped): the activated profile's entity + ACTIVE
    // PRIMARY book must be known before the adapter resolves, because the
    // claim layer requires the resolved context's bound book to equal the
    // claim's bound book (LM-PAR-02).
    let target = db::routing::resolve_target(registry, ctx).await?;
    let lane = db::with_tenant_connection(registry, target, |tx| {
        Box::pin(async move { canonical::scope(tx).await.map_err(PersistenceError::from) })
    })
    .await?;
    let (entity_id, book_id) = match lane {
        LaneScope::Canonical { entity_id, book_id } => (entity_id, book_id),
        LaneScope::Legacy => {
            return Ok(failed(
                "tenant_not_activated:canonical lane absent".to_string(),
                None,
                None,
                None,
            ));
        }
    };
    let Some(book_id) = book_id else {
        return Ok(failed(
            "canonical_book_unresolved:no ACTIVE PRIMARY book".to_string(),
            None,
            None,
            None,
        ));
    };

    // The true copilot channel: MCP-class claims. Principal derives solely
    // from ctx — a non-catalog identity fails closed here.
    let selection = RequestSelection {
        entity_id: Some(entity_id),
        book_id: Some(book_id),
        ..RequestSelection::default()
    };
    let fctx = match authorization::resolve_mcp(registry, ctx, &selection).await {
        Ok(fctx) => fctx,
        Err(e) => {
            return Ok(denied(
                format!("{}:{}", e.code(), e.reason()),
                None,
                None,
                None,
            ))
        }
    };
    if fctx.entity_id() != entity_id {
        return Ok(failed("entity_mismatch".to_string(), None, None, None));
    }

    // Intent material — plan::decode validation happens inside, before any
    // approval is staged (identical rejection the posting handler emits).
    let intent = match grounding::journal_intent_for(registry, &fctx, tool, payload).await {
        Ok(intent) => intent,
        Err(e) => return Ok(failed(format!("intent:{e}"), None, None, None)),
    };

    // The dispatch anchor: a durable execution when bound, else a fresh id —
    // command idempotency keys derive from it, so replayed dispatches of the
    // same execution replay receipts instead of re-staging.
    let anchor = execution_id
        .map(|e| e.to_string())
        .unwrap_or_else(|| Uuid::new_v4().to_string());
    let handle = match grounding::propose(
        registry,
        &fctx,
        ProposalRequest {
            intent: intent.clone(),
            // The human decision was already captured at the run proposal
            // (or the explicit invoke); the minted approval binds the exact
            // intent digest to this dispatch — quorum 1, no SoD split.
            approver_spec: serde_json::json!({
                "kind": "any_member",
                "quorum": 1,
                "sod": "none",
            }),
            policy_versions: serde_json::json!({}),
            impact_preview: serde_json::json!({}),
            proposal_ref: Some(format!("copilot:{anchor}")),
            request_nonce: 1,
            ttl_secs: None,
            create_work_item: false,
            idempotency_key: format!("copilot-act:{anchor}:request"),
        },
    )
    .await
    {
        Ok(handle) => handle,
        Err(e) if refusal(e.code()) => {
            return Ok(denied(
                format!("{}:{}", e.code(), e.reason()),
                None,
                None,
                None,
            ));
        }
        Err(e) => {
            return Ok(failed(
                format!("{}:{}", e.code(), e.reason()),
                None,
                None,
                None,
            ));
        }
    };

    // Decide the minted approval — binds the exact plan + approver identity
    // durably before execution. An expired/stale/insufficient approval
    // lands here as a recorded denial, not a rollback.
    let decide = match workflow_service::decide_approval(
        registry,
        &fctx,
        &format!("copilot-act:{anchor}:decide"),
        handle.approval_id,
        ApprovalStepDecision::Approve,
        Some("copilot dispatch approved".to_string()),
    )
    .await
    {
        Ok(execution) => execution,
        Err(e) if refusal(e.code()) => {
            return Ok(denied(
                format!("{}:{}", e.code(), e.reason()),
                Some(handle.approval_id),
                Some(handle.bound_digest.clone()),
                None,
            ));
        }
        Err(e) => {
            return Ok(failed(
                format!("{}:{}", e.code(), e.reason()),
                Some(handle.approval_id),
                Some(handle.bound_digest.clone()),
                None,
            ));
        }
    };
    let decide_receipt = match decide {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    if decide_receipt.state != ReceiptState::Succeeded {
        return Ok(denied(
            format!(
                "{}:{}",
                decide_receipt.error_code.as_deref().unwrap_or("denied"),
                decide_receipt.error_reason.as_deref().unwrap_or("")
            ),
            Some(handle.approval_id),
            Some(handle.bound_digest),
            None,
        ));
    }
    let approval_state = decide_receipt
        .result
        .as_ref()
        .and_then(|r| r.get("state"))
        .and_then(|s| s.as_str())
        .unwrap_or("");
    if approval_state != "APPROVED" {
        return Ok(failed(
            format!("approval_state:{approval_state}"),
            Some(handle.approval_id),
            Some(handle.bound_digest),
            None,
        ));
    }

    // Execute `journal.post` under the bound approval — the handler verifies
    // + consumes the binding inside the same tx; authority is re-checked at
    // the fence, never trusted from staging time.
    let post = match grounding::execute(
        registry,
        &fctx,
        handle.approval_id,
        &format!("copilot-act:{anchor}:post"),
        &intent,
    )
    .await
    {
        Ok(execution) => execution,
        Err(e) if refusal(e.code()) => {
            return Ok(denied(
                format!("{}:{}", e.code(), e.reason()),
                Some(handle.approval_id),
                Some(handle.bound_digest),
                None,
            ));
        }
        Err(e) => {
            return Ok(failed(
                format!("{}:{}", e.code(), e.reason()),
                Some(handle.approval_id),
                Some(handle.bound_digest),
                None,
            ));
        }
    };
    Ok(match BridgedOutcome::from_execution(post) {
        BridgedOutcome::Committed { receipt, .. } => committed(
            committed_version(&receipt),
            false,
            &handle,
            Some(receipt.command_id),
        ),
        BridgedOutcome::Replay { receipt, .. } => committed(
            committed_version(&receipt),
            true,
            &handle,
            Some(receipt.command_id),
        ),
        BridgedOutcome::Denied {
            command_id,
            code,
            reason,
        } => denied(
            format!("{code}:{reason}"),
            Some(handle.approval_id),
            Some(handle.bound_digest),
            Some(command_id),
        ),
        BridgedOutcome::Failed {
            command_id,
            code,
            reason,
        } => failed(
            format!("{code}:{reason}"),
            Some(handle.approval_id),
            Some(handle.bound_digest),
            Some(command_id),
        ),
        // Committed but not verifiable in this scope — pending, never a
        // retryable failure (§16.3).
        BridgedOutcome::CommittedUnverified { receipt, .. } => ambiguous(
            Some(grounding::types::PENDING_NOTE.to_string()),
            Some(handle.approval_id),
            Some(handle.bound_digest.clone()),
            Some(receipt.command_id),
        ),
        // `from_execution` cannot produce Unknown; keep the verdict honest
        // anyway — no readable receipt is pending, not failure.
        BridgedOutcome::Unknown => ambiguous(
            Some(grounding::types::PENDING_NOTE.to_string()),
            Some(handle.approval_id),
            Some(handle.bound_digest),
            None,
        ),
    })
}

fn committed_version(receipt: &crate::finance::commands::types::CommandReceipt) -> i32 {
    receipt
        .result
        .as_ref()
        .and_then(|r| r.get("committed_version"))
        .and_then(|v| v.as_i64())
        .unwrap_or(0) as i32
}
