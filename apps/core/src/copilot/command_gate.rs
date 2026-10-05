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
//!    serializes into the event payload).

use sea_orm::{ConnectionTrait, Statement};
use serde_json::Value;
use uuid::Uuid;

use crate::auth::TenantContext;
use crate::copilot::errors::{AuditUnavailableError, CopilotStoreError};
use crate::copilot::models::*;
use crate::copilot::store;
use crate::db::{self, DbRegistry};
use crate::finance::copilot::act_gate::{self, ActVerdict};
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

/// The domain command each action commits natively (the unified core's single
/// event vocabulary — the gRPC-era `BookManualJournalEntry` label retired with
/// the stub that never wrote events).
fn command_type_for(action: &str) -> Option<&'static str> {
    match action {
        "bookManualJournalEntry" | "postTaxedEntry" => {
            Some(crate::graphql::BOOK_JOURNAL_ENTRY_COMMAND)
        }
        "overrideAiReconciliation" => Some(crate::graphql::RECONCILIATION_OVERRIDE_COMMAND),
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
}

/// What `forward` produced — a legacy/canonical commit outcome plus the two
/// verdict flags `CommitOutcome` cannot express: a canonical *denial* (the
/// authority fence refused; nothing was written) and a canonical *pending*
/// verdict (committed-but-unverifiable — never a retryable failure).
struct ForwardOutcome {
    commit: ledger::CommitOutcome,
    denied: bool,
    ambiguous: bool,
}

impl ForwardOutcome {
    fn from_commit(commit: ledger::CommitOutcome) -> Self {
        Self {
            commit,
            denied: false,
            ambiguous: false,
        }
    }

    fn from_act(result: act_gate::ActGateResult) -> Self {
        Self {
            denied: result.verdict == ActVerdict::Denied,
            ambiguous: result.verdict == ActVerdict::Ambiguous,
            commit: result.to_commit_outcome(),
        }
    }
}

impl GateResult {
    fn denied() -> Self {
        Self {
            submitted: false,
            authorization_denied: true,
            status: None,
            audit_id: None,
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

    let outcome = forward(registry, ctx, action, execution_id).await?;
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
    })
}

async fn forward(
    registry: &DbRegistry,
    ctx: &TenantContext,
    action: ScopeGatedAction,
    execution_id: Option<Uuid>,
) -> Result<ForwardOutcome, CopilotStoreError> {
    let Some(command_type) = command_type_for(&action.name) else {
        return Err(CopilotStoreError::Persistence(
            crate::errors::PersistenceError::Storage(format!(
                "Unknown scope-gated action: {:?}",
                action.name
            )),
        ));
    };
    // HC06: on an activated tenant, journal actions dispatch through the
    // shared Act gate — the TRUE copilot channel (`resolve_mcp`, MCP-class
    // claims) onto `journal_intent → bound approval → decide → journal.post`.
    // The execution id anchors every command's idempotency key so a retried
    // dispatch replays recorded receipts instead of re-staging — the same
    // guarantee the legacy `idx_events_execution_id` dedupe provided.
    let canonical_runtime = crate::accounting::canonical::activated(registry, ctx).await?;
    if canonical_runtime && command_type == ledger::projections::BOOK_JOURNAL_ENTRY {
        let tool = match action.name.as_str() {
            "bookManualJournalEntry" => "submit_journal_entry",
            // `postTaxedEntry` dispatches the already-expanded journal
            // payload (per-line `tax` objects passthrough) under the
            // taxed-entry tool's own authority (`tax:write`).
            "postTaxedEntry" => "post_taxed_entry",
            _ => unreachable!(),
        };
        return act_gate::submit_journal(registry, ctx, tool, &action.payload, execution_id)
            .await
            .map(ForwardOutcome::from_act)
            .map_err(CopilotStoreError::Persistence);
    }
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
        // HC03: marker commands ride either lane; the flag records which
        // runtime appended them and keeps the write inside the post-HC02
        // lane fence on activated tenants.
        canonical_runtime,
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
            Ok(ForwardOutcome::from_commit(
                ledger::CommitOutcome::failure(
                    ledger::EXECUTION_CODE_VALIDATION_ERROR,
                    e.to_string(),
                ),
            ))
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
