//! The single outbound write gate for copilot ledger effects.
//!
//! Port of `finops_api.copilot.command_gate` onto the native command path.
//! Every capability may produce advisory records freely, but a LEDGER effect
//! is reachable only by asking [`submit`] to forward a named
//! [`ScopeGatedAction`] — the gate is the one place a copilot-initiated
//! mutation reaches `ledger::commit`.
//!
//! Before forwarding anything, submit:
//!
//! 1. Resolves the required operation scope from [`ACTION_SCOPES`] and DENIES
//!    BY DEFAULT — an absent scope returns a denied [`GateResult`] with no
//!    audit and no submission (Requirement 11.3);
//! 2. Writes a COMMAND_SUBMITTED audit record BEFORE relying on the outcome;
//!    any audit failure blocks with nothing forwarded (fail closed,
//!    Requirement 11.2);
//! 3. Delegates to `ledger::commit` inside the tenant-scoped transaction —
//!    the same native CQRS path the perimeter resolvers use, so monetary
//!    payload fields cross verbatim as Monetary_Strings (no float ever
//!    serializes into the event payload). Journal actions forward to
//!    `finance::copilot::act_gate` unconditionally (HC11/RM-07): the Act
//!    gate itself returns an honest `tenant_not_activated` denial on a
//!    non-migrated tenant — no legacy write path remains.

use sea_orm::{ConnectionTrait, Statement};
use serde_json::Value;
use uuid::Uuid;

use crate::auth::TenantContext;
use crate::copilot::errors::{AuditUnavailableError, CopilotStoreError};
use crate::copilot::models::*;
use crate::copilot::store;
use crate::db::{self, DbRegistry};
use crate::finance::copilot::act_gate::{self, ActVerdict, Origin};
use crate::ledger;

/// The required operation scope per copilot-initiated command action; deny by
/// default for any action absent from this table.
pub const ACTION_SCOPES: [(&str, &str); 3] = [
    ("bookManualJournalEntry", "ledger:write"),
    ("overrideAiReconciliation", "invoice:approve"),
    // Tool-dispatched ledger writes: the `post_taxed_entry` copilot tool
    // expands to a journal entry but is gated on the tax scope.
    ("postTaxedEntry", "tax:write"),
];

/// The required scope for a known gate action, else None.
pub fn required_scope(action: &str) -> Option<&'static str> {
    ACTION_SCOPES
        .iter()
        .find(|(name, _)| *name == action)
        .map(|(_, scope)| *scope)
}

/// The domain command a marker action commits natively (the unified
/// core's single event vocabulary — the gRPC-era `BookManualJournalEntry`
/// label retired with the stub that never wrote events). Journal actions
/// no longer map to an event type — they forward to the canonical Act
/// gate, which posts `journal.post` commands.
fn marker_command_type(action: &str) -> Option<&'static str> {
    match action {
        "overrideAiReconciliation" => Some(crate::ledger::projections::RECONCILIATION_OVERRIDE),
        _ => None,
    }
}

/// What the gate forwarded on a submitted result.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct GateOutcome {
    pub success: bool,
    pub aggregate_version: i32,
    pub error_details: Option<String>,
    /// The commit matched an already-recorded `execution_id` — the prior
    /// effect is the result; nothing new was written.
    pub deduplicated: bool,
}

impl GateOutcome {
    fn from_commit(outcome: ledger::CommitOutcome) -> Self {
        Self {
            success: outcome.success,
            aggregate_version: outcome.dynamic_version,
            error_details: if outcome.tracking_error.is_empty() {
                None
            } else {
                Some(outcome.tracking_error)
            },
            deduplicated: outcome.deduplicated,
        }
    }
}

/// The outcome of asking the gate to submit an action.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct GateResult {
    /// True iff the action was forwarded to the native commit path.
    pub submitted: bool,
    /// True iff refused without writing: either the required scope was
    /// absent from ctx.scopes (nothing audited, nothing forwarded) or the
    /// canonical authority fence denied the dispatch (audited, forwarded,
    /// refused).
    pub authorization_denied: bool,
    /// Forwarding outcome when submitted.
    pub status: Option<GateOutcome>,
    /// Id of the COMMAND_SUBMITTED audit record written before forwarding.
    pub audit_id: Option<Uuid>,
    /// Set when the policy requires a person: nothing was written and the
    /// write waits as an approval (ADR-0011).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub held: Option<GateHeld>,
}

/// A write the policy held for a person's decision.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct GateHeld {
    /// The approval a person decides to release (or reject) the write.
    pub approval_id: Option<Uuid>,
    /// The review-queue item for it.
    pub work_item_id: Option<Uuid>,
    /// `held_for_review:<why>`.
    pub reason: String,
}

/// What `forward` produced — a legacy/canonical commit outcome plus the two
/// verdict flags `CommitOutcome` cannot express: a canonical *denial* (the
/// authority fence refused; nothing was written) and a canonical *pending*
/// verdict (committed-but-unverifiable — never a retryable failure).
struct ForwardOutcome {
    commit: ledger::CommitOutcome,
    denied: bool,
    ambiguous: bool,
    held: Option<GateHeld>,
}

impl ForwardOutcome {
    fn from_commit(commit: ledger::CommitOutcome) -> Self {
        Self {
            commit,
            denied: false,
            ambiguous: false,
            held: None,
        }
    }

    fn from_act(result: act_gate::ActGateResult) -> Self {
        let held = (result.verdict == ActVerdict::Held).then(|| GateHeld {
            approval_id: result.approval_id,
            work_item_id: result.work_item_id,
            reason: result.error.clone().unwrap_or_default(),
        });
        Self {
            denied: result.verdict == ActVerdict::Denied,
            // A held write is pending, never a failure and never a success.
            ambiguous: matches!(result.verdict, ActVerdict::Ambiguous | ActVerdict::Held),
            held,
            commit: result.to_commit_outcome(),
        }
    }
}

impl GateResult {
    /// Did this submission post the write? That is what settles an accepted
    /// suggestion. A scope refusal, a policy or authority denial, a failure, a
    /// hold for an approver who is someone else and a committed-but-unconfirmed
    /// result all leave it open: nothing posted, so a person who can must be able
    /// to accept it again.
    pub fn settles_suggestion(&self) -> bool {
        self.submitted
            && !self.authorization_denied
            && self.held.is_none()
            && self.status.as_ref().is_some_and(|s| s.success)
    }

    /// Was the write submitted to the gate and left unposted by a verdict the
    /// gate records as final: refused, failed or held? The gate replays such a
    /// verdict, to its own actor only, instead of judging again, so a retry has
    /// to run under a new execution identity. A committed-but-unconfirmed result
    /// is not final (the write may have landed), nor is a scope refusal, which
    /// recorded nothing.
    pub fn is_final_refusal(&self) -> bool {
        self.submitted
            && !self.settles_suggestion()
            && (self.authorization_denied
                || self.held.is_some()
                || self.status.as_ref().is_some_and(|s| !s.success))
    }

    fn denied() -> Self {
        Self {
            submitted: false,
            authorization_denied: true,
            status: None,
            audit_id: None,
            held: None,
        }
    }
}

/// Reject any binary-float number anywhere in a command payload before
/// submission — monetary/payload values must be exact Monetary_Strings
/// (Requirement 5.4 posture).
pub fn assert_no_float(value: &Value) -> Result<(), String> {
    match value {
        Value::Number(n) => {
            if n.is_f64() {
                Err(format!(
                    "Command payload field contains a binary float ({n}); \
                     values must be exact Monetary_Strings, never float"
                ))
            } else {
                Ok(())
            }
        }
        Value::Array(items) => items.iter().try_for_each(assert_no_float),
        Value::Object(map) => map.values().try_for_each(assert_no_float),
        _ => Ok(()),
    }
}

/// Scope-check, audit, then forward a copilot-initiated command through the
/// native commit path inside the acting tenant's transaction.
///
/// Identity/scopes derive SOLELY from `ctx`; the payload is serialized
/// verbatim (monetary fields stay string-encoded).
#[allow(clippy::too_many_arguments)]
pub async fn submit(
    registry: &DbRegistry,
    ctx: &TenantContext,
    action: ScopeGatedAction,
    capability: &str,
    lm_invocation_ref: Option<String>,
    execution_id: Option<Uuid>,
    origin: Origin,
) -> Result<GateResult, CopilotStoreError> {
    let Some(required) = required_scope(&action.name) else {
        return Err(CopilotStoreError::Persistence(
            crate::errors::PersistenceError::Storage(format!(
                "Unknown scope-gated action: {:?}",
                action.name
            )),
        ));
    };

    // Deny by default BEFORE any audit or submission: no command is forwarded
    // and no ledger write occurs (Requirement 11.3).
    if !ctx.scopes.iter().any(|s| s == required) {
        return Ok(GateResult::denied());
    }

    // Reject floats before anything irreversible (Requirement 5.4).
    if let Err(msg) = assert_no_float(&action.payload) {
        return Err(CopilotStoreError::Persistence(
            crate::errors::PersistenceError::Storage(msg),
        ));
    }

    // Audit BEFORE relying on the outcome; failure blocks the action entirely
    // (Requirement 11.2). Identity derives from ctx inside the store.
    let audit = store::append_audit(
        registry,
        ctx,
        AIActionAuditRecord {
            id: None,
            tenant_id: None,
            user_id: None,
            capability: capability.to_string(),
            action_kind: ACTION_KIND_COMMAND_SUBMITTED.to_string(),
            operation_ref: Some(action.name.clone()),
            lm_invocation_ref: lm_invocation_ref
                .or_else(|| execution_id.map(|id| format!("execution:{id}"))),
            created_at: None,
        },
    )
    .await
    .map_err(|_| AuditUnavailableError::new(&ctx.tenant_id))
    .map_err(|e| {
        CopilotStoreError::Persistence(crate::errors::PersistenceError::Storage(e.to_string()))
    })?;

    let outcome = forward(registry, ctx, action, execution_id, origin).await?;
    Ok(GateResult {
        submitted: true,
        // A canonical-fence refusal is still `authorization_denied` to the
        // caller: the dispatch was refused without writing, the honest
        // verdict the durable settlement records.
        authorization_denied: outcome.denied,
        // Ambiguous (committed-but-unverified) carries no status verdict —
        // the envelope's `submitted`-only shape surfaces `Ambiguous`.
        status: if outcome.ambiguous {
            None
        } else {
            Some(GateOutcome::from_commit(outcome.commit))
        },
        audit_id: audit.id,
        held: outcome.held,
    })
}

/// What `submit_reach` produced: the perimeter's gate result plus the typed gate
/// outcome (business ids, policy decision) for per-tool summaries. `act` is
/// `None` when the scope check refused before anything was audited.
pub struct ReachSubmit {
    pub gate: GateResult,
    pub act: Option<act_gate::ActGateResult>,
}

/// Scope-check, audit, then submit one staged reach command through the
/// governed gate (`act_gate::submit_command`). Mirrors [`submit`]: deny by
/// default BEFORE any audit, audit BEFORE forwarding, and a failed audit write
/// blocks the call.
pub async fn submit_reach(
    registry: &DbRegistry,
    ctx: &TenantContext,
    staged: &crate::finance::copilot::reach::StagedWrite,
    binding: &crate::finance::copilot::reach::ReachBinding,
    execution_id: Option<Uuid>,
    origin: Origin,
) -> Result<ReachSubmit, CopilotStoreError> {
    let required = staged.tool().required_scope();
    if !ctx.scopes.iter().any(|s| s == required) {
        return Ok(ReachSubmit {
            gate: GateResult::denied(),
            act: None,
        });
    }
    let audit = store::append_audit(
        registry,
        ctx,
        AIActionAuditRecord {
            id: None,
            tenant_id: None,
            user_id: None,
            capability: crate::copilot::tools::CAPABILITY_TOOL.to_string(),
            action_kind: ACTION_KIND_COMMAND_SUBMITTED.to_string(),
            operation_ref: Some(staged.tool().name().to_string()),
            lm_invocation_ref: execution_id.map(|id| format!("execution:{id}")),
            created_at: None,
        },
    )
    .await
    .map_err(|_| AuditUnavailableError::new(&ctx.tenant_id))
    .map_err(|e| {
        CopilotStoreError::Persistence(crate::errors::PersistenceError::Storage(e.to_string()))
    })?;
    let act = act_gate::submit_command(registry, ctx, staged, binding, execution_id, origin)
        .await
        .map_err(CopilotStoreError::Persistence)?;
    let gate = gate_result_from_act(&act, audit.id);
    Ok(ReachSubmit {
        gate,
        act: Some(act),
    })
}

/// Fold a typed gate outcome into the perimeter's gate shape. A policy DENY or
/// any other refusal INSIDE the gate is carried in `status` (success=false and
/// the reason), not as a missing scope: `authorization_denied` stays false so a
/// caller never reads it as "scope revoked".
pub fn gate_result_from_act(act: &act_gate::ActGateResult, audit_id: Option<Uuid>) -> GateResult {
    let outcome = ForwardOutcome::from_act(act.clone_for_gate());
    GateResult {
        submitted: true,
        authorization_denied: false,
        status: if outcome.ambiguous {
            None
        } else {
            Some(GateOutcome::from_commit(outcome.commit))
        },
        audit_id,
        held: outcome.held,
    }
}

async fn forward(
    registry: &DbRegistry,
    ctx: &TenantContext,
    action: ScopeGatedAction,
    execution_id: Option<Uuid>,
    origin: Origin,
) -> Result<ForwardOutcome, CopilotStoreError> {
    // HC11/RM-07: journal actions ALWAYS dispatch through the shared Act
    // gate — the TRUE copilot channel (`resolve_mcp`, MCP-class claims)
    // onto `journal_intent → bound approval → decide → journal.post`. The
    // Act gate itself answers `tenant_not_activated` on an unmigrated
    // tenant; no legacy ledger write survives here. The execution id
    // anchors every command's idempotency key so a retried dispatch
    // replays recorded receipts instead of re-staging — the same
    // guarantee the `idx_events_execution_id` dedupe provides.
    let tool = match action.name.as_str() {
        "bookManualJournalEntry" => Some("submit_journal_entry"),
        // `postTaxedEntry` dispatches the already-expanded journal payload
        // (per-line `tax` objects passthrough) under the taxed-entry
        // tool's own authority (`tax:write`).
        "postTaxedEntry" => Some("post_taxed_entry"),
        _ => None,
    };
    if let Some(tool) = tool {
        return act_gate::submit_journal(
            registry,
            ctx,
            tool,
            &action.payload,
            execution_id,
            origin,
        )
        .await
        .map(ForwardOutcome::from_act)
        .map_err(CopilotStoreError::Persistence);
    }
    let Some(command_type) = marker_command_type(&action.name) else {
        return Err(CopilotStoreError::Persistence(
            crate::errors::PersistenceError::Storage(format!(
                "Unknown scope-gated action: {:?}",
                action.name
            )),
        ));
    };
    let target = db::routing::resolve_target(registry, ctx).await?;
    let cmd = ledger::CommitCommand {
        user_id: ctx.user_id.clone(),
        command_type: command_type.to_string(),
        // An execution-bound dispatch anchors on the execution identity: the
        // aggregate stays stable across retries, and the event metadata
        // dedupe makes a replayed commit a no-op.
        aggregate_id: Uuid::parse_str(&action.aggregate_id)
            .unwrap_or_else(|_| execution_id.unwrap_or_else(Uuid::new_v4)),
        expected_version: action.expected_version,
        raw_json_payload: action.payload.to_string(),
        execution_id,
    };
    let result = db::with_tenant_connection(registry, target, |tx| {
        Box::pin(async move {
            ledger::commit(tx, cmd)
                .await
                .map_err(crate::errors::PersistenceError::from)
        })
    })
    .await;
    match result {
        Ok(outcome) => Ok(ForwardOutcome::from_commit(outcome)),
        Err(e) => {
            // A concurrent same-execution dispatch may have committed while
            // this transaction aborted on `idx_events_execution_id` — the
            // event store is the authority: an existing row means the effect
            // landed exactly once (deduplicated), not a failure.
            if let Some(execution_id) = execution_id {
                if let Ok(Some(version)) =
                    committed_execution_version(registry, ctx, execution_id).await
                {
                    return Ok(ForwardOutcome::from_commit(
                        ledger::CommitOutcome::deduplicated(version),
                    ));
                }
            }
            // Degrade-don't-raise parity with the perimeter resolvers:
            // downstream failures become a failure OUTCOME, never a raised
            // error.
            Ok(ForwardOutcome::from_commit(ledger::CommitOutcome::failure(
                ledger::EXECUTION_CODE_VALIDATION_ERROR,
                e.to_string(),
            )))
        }
    }
}

/// Fresh-connection read: was an event already committed for this execution?
/// (The failed `forward` transaction cannot be reused — Postgres aborts it.)
async fn committed_execution_version(
    registry: &DbRegistry,
    ctx: &TenantContext,
    execution_id: Uuid,
) -> Result<Option<i32>, CopilotStoreError> {
    let target = db::routing::resolve_target(registry, ctx).await?;
    db::with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move {
            let row = tx
                .query_one(Statement::from_sql_and_values(
                    sea_orm::DbBackend::Postgres,
                    "SELECT version::text AS version FROM events \
                     WHERE metadata->>'execution_id' = $1",
                    [execution_id.to_string().into()],
                ))
                .await
                .map_err(crate::errors::PersistenceError::from)?;
            row.map(|r| {
                r.try_get::<String>("", "version")
                    .map_err(crate::errors::PersistenceError::from)
                    .and_then(|s| {
                        s.parse::<i32>()
                            .map_err(|e| crate::errors::PersistenceError::Storage(e.to_string()))
                    })
            })
            .transpose()
        })
    })
    .await
    .map_err(CopilotStoreError::Persistence)
}

#[cfg(test)]
mod tests;
