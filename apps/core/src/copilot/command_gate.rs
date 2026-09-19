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

use serde_json::Value;
use uuid::Uuid;

use crate::auth::TenantContext;
use crate::copilot::errors::{AuditUnavailableError, CopilotStoreError};
use crate::copilot::models::*;
use crate::copilot::store;
use crate::db::{self, DbRegistry};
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
        }
    }
}

/// The outcome of asking the gate to submit an action.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct GateResult {
    /// True iff the action was forwarded to the native commit path.
    pub submitted: bool,
    /// True iff denied because the required scope was absent from ctx.scopes
    /// (nothing audited, nothing forwarded).
    pub authorization_denied: bool,
    /// Forwarding outcome when submitted.
    pub status: Option<GateOutcome>,
    /// Id of the COMMAND_SUBMITTED audit record written before forwarding.
    pub audit_id: Option<Uuid>,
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
            lm_invocation_ref,
            created_at: None,
        },
    )
    .await
    .map_err(|_| AuditUnavailableError::new(&ctx.tenant_id))
    .map_err(|e| CopilotStoreError::Persistence(
        crate::errors::PersistenceError::Storage(e.to_string()),
    ))?;

    let outcome = forward(registry, ctx, action).await?;
    Ok(GateResult {
        submitted: true,
        authorization_denied: false,
        status: Some(GateOutcome::from_commit(outcome)),
        audit_id: audit.id,
    })
}

async fn forward(
    registry: &DbRegistry,
    ctx: &TenantContext,
    action: ScopeGatedAction,
) -> Result<ledger::CommitOutcome, CopilotStoreError> {
    let Some(command_type) = command_type_for(&action.name) else {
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
        aggregate_id: Uuid::parse_str(&action.aggregate_id)
            .unwrap_or_else(|_| Uuid::new_v4()),
        expected_version: action.expected_version,
        raw_json_payload: action.payload.to_string(),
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
        Ok(outcome) => Ok(outcome),
        // Degrade-don't-raise parity with the perimeter resolvers: downstream
        // failures become a failure OUTCOME, never a raised error.
        Err(e) => Ok(ledger::CommitOutcome::failure(
            ledger::EXECUTION_CODE_VALIDATION_ERROR,
            e.to_string(),
        )),
    }
}
