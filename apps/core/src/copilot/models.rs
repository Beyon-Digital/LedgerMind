//! Boundary value objects for the AI Copilot subsystem.
//!
//! Port of `finops_api.copilot.models`: the in-process shapes the
//! [`CopilotEngine`](crate::copilot::engine::CopilotEngine) and
//! [`store`](crate::copilot::store) exchange, mirroring the `ai_*` rows while
//! keeping persistence concerns (routing, JSONB encoding,
//! `NUMERIC(28,4)` ⇄ exact decimal) inside the store.
//!
//! Money rule (Requirements 14.1/5.4): every monetary value crosses this
//! boundary as a `Monetary_String` (`Option<String>`), never a float. The
//! reconciliation `match_confidence` is an advisory score (not money) carried
//! as an exact [`Decimal`].

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde_json::Value;
use uuid::Uuid;

/// A suggestion's review status (`ai_suggestions.status`).
pub const STATUS_PENDING: &str = "PENDING";
pub const STATUS_ACCEPTED: &str = "ACCEPTED";
pub const STATUS_REJECTED: &str = "REJECTED";

/// Terminal automation-run statuses plus the in-flight value (Req 8.2).
pub const RUN_STATUS_RUNNING: &str = "RUNNING";
pub const RUN_STATUS_SUCCEEDED: &str = "SUCCEEDED";
pub const RUN_STATUS_FAILED: &str = "FAILED";
pub const RUN_STATUS_BLOCKED: &str = "BLOCKED";

/// The action outcome recorded on a chat turn.
pub const ACTION_OUTCOME_SUBMITTED: &str = "SUBMITTED";
pub const ACTION_OUTCOME_DENIED: &str = "AUTHORIZATION_DENIED";
pub const ACTION_OUTCOME_NONE: &str = "NONE";

/// Capabilities (attribution vocabulary for audit records).
pub const CAPABILITY_SUGGESTION: &str = "SUGGESTION";
pub const CAPABILITY_RECONCILIATION: &str = "RECONCILIATION";
pub const CAPABILITY_CHAT: &str = "CHAT";
pub const CAPABILITY_AUTOMATION_STEP: &str = "AUTOMATION_STEP";

/// Audited action kinds.
pub const ACTION_KIND_PRODUCED: &str = "PRODUCED";
pub const ACTION_KIND_COMMAND_SUBMITTED: &str = "COMMAND_SUBMITTED";

/// An advisory copilot output recorded for human review; acceptance reaches
/// the ledger only through the command gate.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Suggestion {
    pub id: Option<Uuid>,
    pub suggestion_type: String,
    /// Advisory content; any monetary fields are string-encoded.
    pub payload: Value,
    /// Monetary_String or None when no amount is proposed.
    pub proposed_amount: Option<String>,
    pub status: String,
    pub created_by_user_id: Option<Uuid>,
    pub created_at: Option<DateTime<Utc>>,
}

impl Suggestion {
    /// A fresh PENDING suggestion with no id/identity yet (store assigns).
    pub fn pending(
        suggestion_type: impl Into<String>,
        payload: Value,
        proposed_amount: Option<String>,
    ) -> Self {
        Self {
            id: None,
            suggestion_type: suggestion_type.into(),
            payload,
            proposed_amount,
            status: STATUS_PENDING.to_string(),
            created_by_user_id: None,
            created_at: None,
        }
    }
}

/// An advisory bank↔system match recorded for human review. The row never
/// marks a bank transaction reconciled; ACCEPTED is recorded only after a
/// successful gate submission.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct ReconciliationProposal {
    pub id: Option<Uuid>,
    pub bank_transaction_id: Uuid,
    pub matched_system_entity_id: Uuid,
    /// Advisory confidence score (`NUMERIC(5,4)`), not money.
    pub match_confidence: Decimal,
    pub proposed_amount: Option<String>,
    pub outcome: String,
    pub created_by_user_id: Option<Uuid>,
    pub created_at: Option<DateTime<Utc>>,
}

/// A copilot-initiated action routed through the command gate.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct ScopeGatedAction {
    /// `bookManualJournalEntry` | `overrideAiReconciliation`.
    pub name: String,
    /// Command payload; monetary fields are Monetary_Strings (no floats).
    pub payload: Value,
    pub aggregate_id: String,
    pub expected_version: i32,
}

/// One ordered user-message-and-copilot-answer exchange.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct ChatTurn {
    pub id: Option<Uuid>,
    pub turn_index: i32,
    /// Untrusted tenant-supplied text (treated as data).
    pub user_message: String,
    pub assistant_answer: String,
    pub proposed_action: Option<String>,
    pub action_outcome: Option<String>,
    pub created_at: Option<DateTime<Utc>>,
}

/// A persisted, tenant-scoped conversational thread with ordered turns.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct ChatSession {
    pub id: Uuid,
    pub owner_user_id: Option<Uuid>,
    pub title: Option<String>,
    pub turns: Vec<ChatTurn>,
    pub created_at: Option<DateTime<Utc>>,
}

/// A persisted reusable workflow definition; `trigger`/`steps`/`action` ride
/// as canonical JSON so persist-then-read round-trips an equal definition.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct AutomationDefinition {
    pub id: Option<Uuid>,
    pub owner_user_id: Option<Uuid>,
    pub name: String,
    pub trigger: Value,
    pub steps: Value,
    pub action: Value,
    /// Scope the terminal action requires, recorded when it maps to a command.
    pub required_scope: Option<String>,
    pub created_at: Option<DateTime<Utc>>,
}

/// One execution of an automation definition; finalized with exactly one
/// terminal status (`SUCCEEDED` | `FAILED` | `BLOCKED`).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct AutomationRun {
    pub id: Uuid,
    pub definition_id: Uuid,
    pub status: String,
    pub submitted_action_ref: Option<Uuid>,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
}

/// An append-only attribution of a copilot-initiated action. Carries no
/// credentials and no prompt/completion text: `lm_invocation_ref` holds a
/// correlation id only.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct AIActionAuditRecord {
    pub id: Option<Uuid>,
    pub tenant_id: Option<Uuid>,
    pub user_id: Option<Uuid>,
    pub capability: String,
    pub action_kind: String,
    pub operation_ref: Option<String>,
    pub lm_invocation_ref: Option<String>,
    pub created_at: Option<DateTime<Utc>>,
}
