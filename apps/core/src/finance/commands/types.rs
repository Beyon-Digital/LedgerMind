//! Command kernel row/value types (handoff §6.3).
//!
//! `CommandReceipt` mirrors `command_receipts`, `CommandEffect` mirrors
//! `command_effects`, `AuditEvent` mirrors `command_audit_events`. The
//! truthful outcome vocabulary `SUCCEEDED | FAILED | DENIED | AMBIGUOUS` is
//! shared by all three — a recorded outcome is never blurred into transport
//! success/failure.

use chrono::{DateTime, Utc};
use uuid::Uuid;

/// The contract outcome vocabulary (FIN-011). Stored on receipts, effects,
/// and audit rows alike.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutcomeKind {
    Succeeded,
    Failed,
    Denied,
    Ambiguous,
}

impl OutcomeKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Succeeded => "SUCCEEDED",
            Self::Failed => "FAILED",
            Self::Denied => "DENIED",
            Self::Ambiguous => "AMBIGUOUS",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "SUCCEEDED" => Some(Self::Succeeded),
            "FAILED" => Some(Self::Failed),
            "DENIED" => Some(Self::Denied),
            "AMBIGUOUS" => Some(Self::Ambiguous),
            _ => None,
        }
    }
}

/// Receipt lifecycle. `Received` exists only inside the open unit-of-work
/// transaction — a committed receipt is always terminal (the outcome write
/// happens in the same transaction as the rest of the command's work).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiptState {
    Received,
    Succeeded,
    Failed,
    Denied,
    Ambiguous,
}

impl ReceiptState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Received => "RECEIVED",
            Self::Succeeded => "SUCCEEDED",
            Self::Failed => "FAILED",
            Self::Denied => "DENIED",
            Self::Ambiguous => "AMBIGUOUS",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "RECEIVED" => Some(Self::Received),
            "SUCCEEDED" => Some(Self::Succeeded),
            "FAILED" => Some(Self::Failed),
            "DENIED" => Some(Self::Denied),
            "AMBIGUOUS" => Some(Self::Ambiguous),
            _ => None,
        }
    }

    pub fn is_terminal(&self) -> bool {
        !matches!(self, Self::Received)
    }

    pub fn outcome(&self) -> Option<OutcomeKind> {
        OutcomeKind::parse(self.as_str())
    }
}

/// A domain identity produced by the command (e.g. `("journal", uuid)`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BusinessId {
    pub kind: String,
    pub id: String,
}

/// One `command_receipts` row — the durable, byte-stable record of what a
/// command did (or was denied from doing).
#[derive(Debug, Clone)]
pub struct CommandReceipt {
    pub command_id: Uuid,
    pub operation: String,
    pub contract_version: i32,
    pub idempotency_key: String,
    pub payload_digest: String,
    pub principal_kind: String,
    pub principal_id: Uuid,
    pub membership_id: Option<Uuid>,
    pub entity_id: Uuid,
    pub book_id: Option<Uuid>,
    pub claim_id: Option<Uuid>,
    pub channel: String,
    pub state: ReceiptState,
    /// The verbatim recorded outcome payload — replay returns these bytes.
    pub result: Option<serde_json::Value>,
    pub error_code: Option<String>,
    pub error_reason: Option<String>,
    pub business_ids: serde_json::Value,
    pub correlation_id: Option<String>,
    pub causation_id: Option<String>,
    pub created_at: Option<DateTime<Utc>>,
    pub completed_at: Option<DateTime<Utc>>,
}

/// One `command_effects` row — a deterministic identity for an effect the
/// command produced.
#[derive(Debug, Clone)]
pub struct CommandEffect {
    pub effect_id: Uuid,
    pub command_id: Uuid,
    pub ordinal: i32,
    pub effect_kind: String,
    pub effect_key: String,
    pub target_book_id: Option<Uuid>,
    pub target: Option<String>,
    pub request_digest: String,
    pub outcome: OutcomeKind,
    pub result_ref: Option<String>,
    pub created_at: Option<DateTime<Utc>>,
}

/// Handler-supplied effect intent; the kernel assigns `ordinal` (position)
/// and derives `effect_id` from (command_id, effect_key).
#[derive(Debug, Clone)]
pub struct NewEffect {
    pub effect_kind: String,
    /// Explicit effect key — the deterministic identity input (e.g.
    /// `"ledger-event:0"`). Required, never auto-generated.
    pub effect_key: String,
    pub target_book_id: Option<Uuid>,
    pub target: Option<String>,
    /// Digest of the effect's own request material; defaults to the command
    /// payload digest when the effect carries no separate material.
    pub request_digest: Option<String>,
    pub outcome: OutcomeKind,
    /// Opaque reference to the produced row (event id, journal id, receipt).
    pub result_ref: Option<String>,
}

/// What the command's domain handler returns to the UoW — the semantic
/// outcome to record atomically with effects + audit.
#[derive(Debug)]
pub struct HandlerOutcome {
    pub outcome: OutcomeKind,
    /// Verbatim result payload stored on the receipt — replay returns these
    /// exact bytes. Use `null` when there is nothing to hand back.
    pub result: serde_json::Value,
    /// Vocab error code + safe reason when `outcome` is `Failed`/`Denied`.
    pub error_code: Option<String>,
    pub error_reason: Option<String>,
    pub business_ids: Vec<BusinessId>,
    pub effects: Vec<NewEffect>,
    /// Before/after digests of the affected state, for audit completeness.
    pub state_before_digest: Option<String>,
    pub state_after_digest: Option<String>,
    /// Extra redacted detail for the audit row (no secrets, no raw payloads
    /// beyond what the caller already owns).
    pub audit_detail: Option<serde_json::Value>,
}

/// One `command_audit_events` row — who, what scope, claim binding, and
/// before/after digests for an accepted/rejected/replayed command.
#[derive(Debug, Clone)]
pub struct AuditEvent {
    pub audit_id: Uuid,
    pub command_id: Option<Uuid>,
    pub phase: String,
    pub outcome: OutcomeKind,
    pub operation: Option<String>,
    pub idempotency_key: Option<String>,
    pub payload_digest: Option<String>,
    pub principal_kind: Option<String>,
    pub principal_id: Option<Uuid>,
    pub membership_id: Option<Uuid>,
    pub entity_id: Option<Uuid>,
    pub book_id: Option<Uuid>,
    pub tenant_id: Option<Uuid>,
    pub channel: Option<String>,
    pub claim_id: Option<Uuid>,
    pub error_code: Option<String>,
    pub error_reason: Option<String>,
    pub state_before_digest: Option<String>,
    pub state_after_digest: Option<String>,
    pub correlation_id: Option<String>,
    pub causation_id: Option<String>,
    pub detail: Option<serde_json::Value>,
    pub recorded_at: Option<DateTime<Utc>>,
}

/// Audit phases — where in the §6.4 sequence the row was emitted.
pub struct AuditPhase;

impl AuditPhase {
    /// Authorization/execution fence evaluation (claim acceptance, scope
    /// verification).
    pub const AUTHZ: &'static str = "AUTHZ";
    /// Receipt claim / idempotency evaluation (conflicts, cross-actor).
    pub const RECEIPT: &'static str = "RECEIPT";
    /// In-transaction command execution (handler ran).
    pub const EXECUTION: &'static str = "EXECUTION";
    /// An existing terminal receipt returned verbatim — no re-execution.
    pub const REPLAY: &'static str = "REPLAY";
    /// Uncertain-commit resolution from a fresh connection (§6.4 step 12).
    pub const RECOVERY: &'static str = "RECOVERY";
}
