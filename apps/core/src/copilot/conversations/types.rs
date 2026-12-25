//! Durable Copilot conversation/run domain types (Task 7A).
//!
//! Every type mirrors one `ai_*` row 1:1 — wire shape is the row shape.
//! Status/mode vocabularies serialize lowercase, matching the VARCHAR
//! check-free conventions the migration DDL uses.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

/// Run intent — which capabilities the model may reach for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RunMode {
    /// Conversational answer; read-only tools only.
    Ask,
    /// Deeper multi-tool investigation; read-only tools, larger budgets.
    Analyze,
    /// Analysis plus structured write proposals (approval-gated).
    Act,
}

impl RunMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            RunMode::Ask => "ask",
            RunMode::Analyze => "analyze",
            RunMode::Act => "act",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "ask" => Some(RunMode::Ask),
            "analyze" => Some(RunMode::Analyze),
            "act" => Some(RunMode::Act),
            _ => None,
        }
    }
}

/// Where a run came from. A chat run starts from a person's message and its
/// continuations are driven by the API process that handled the click; a
/// trigger run is started by the platform and every model turn of it runs in
/// the worker (Phase 2c).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RunOrigin {
    Chat,
    Trigger,
}

impl RunOrigin {
    pub fn as_str(&self) -> &'static str {
        match self {
            RunOrigin::Chat => "chat",
            RunOrigin::Trigger => "trigger",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "chat" => Some(RunOrigin::Chat),
            "trigger" => Some(RunOrigin::Trigger),
            _ => None,
        }
    }
}

/// What started a trigger run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TriggerKind {
    /// A document was parsed into a supplier bill or receipt.
    DocumentRegistered,
    /// A bank import committed.
    BankImportCommitted,
    /// The daily sweep of overdue and aging work.
    DailySweep,
    /// The GST return operator: the daily pass, and each return it prepares.
    TaxReturnPrep,
}

impl TriggerKind {
    pub const ALL: [TriggerKind; 4] = [
        TriggerKind::DocumentRegistered,
        TriggerKind::BankImportCommitted,
        TriggerKind::DailySweep,
        TriggerKind::TaxReturnPrep,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            TriggerKind::DocumentRegistered => "DOCUMENT_REGISTERED",
            TriggerKind::BankImportCommitted => "BANK_IMPORT_COMMITTED",
            TriggerKind::DailySweep => "DAILY_SWEEP",
            TriggerKind::TaxReturnPrep => "TAX_RETURN_PREP",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "DOCUMENT_REGISTERED" => Some(TriggerKind::DocumentRegistered),
            "BANK_IMPORT_COMMITTED" => Some(TriggerKind::BankImportCommitted),
            "DAILY_SWEEP" => Some(TriggerKind::DailySweep),
            "TAX_RETURN_PREP" => Some(TriggerKind::TaxReturnPrep),
            _ => None,
        }
    }
}

/// Durable run lifecycle. A run is terminal iff `finished_at` is set;
/// `status` mirrors that rule (terminal vocab below).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Queued,
    Running,
    AwaitingApproval,
    /// Parked on a machine tool call that a paired device must answer
    /// (ADR-0016). Chat runs only.
    ClientToolPending,
    /// An approved write is dispatching — cancellation cannot claim the run
    /// is cancelled; it records `cancellation_requested_at` instead and the
    /// settle path honors it once the write's receipt is durable.
    Executing,
    Completed,
    Failed,
    Cancelled,
}

impl RunStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            RunStatus::Queued => "queued",
            RunStatus::Running => "running",
            RunStatus::AwaitingApproval => "awaiting_approval",
            RunStatus::ClientToolPending => "client_tool_pending",
            RunStatus::Executing => "executing",
            RunStatus::Completed => "completed",
            RunStatus::Failed => "failed",
            RunStatus::Cancelled => "cancelled",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "queued" => Some(RunStatus::Queued),
            "running" => Some(RunStatus::Running),
            "awaiting_approval" => Some(RunStatus::AwaitingApproval),
            "client_tool_pending" => Some(RunStatus::ClientToolPending),
            "executing" => Some(RunStatus::Executing),
            "completed" => Some(RunStatus::Completed),
            "failed" => Some(RunStatus::Failed),
            "cancelled" => Some(RunStatus::Cancelled),
            _ => None,
        }
    }

    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            RunStatus::Completed | RunStatus::Failed | RunStatus::Cancelled
        )
    }

    /// Statuses a live run may still transition FROM. `Executing` is live
    /// but never a plain-cancel source — `cancel_run` handles it before
    /// consulting this set.
    pub fn live() -> &'static [RunStatus] {
        &[
            RunStatus::Queued,
            RunStatus::Running,
            RunStatus::AwaitingApproval,
            RunStatus::ClientToolPending,
            RunStatus::Executing,
        ]
    }

    /// Statuses cancel may convert directly to `cancelled`.
    pub fn cancellable() -> &'static [RunStatus] {
        &[
            RunStatus::Queued,
            RunStatus::Running,
            RunStatus::AwaitingApproval,
            RunStatus::ClientToolPending,
        ]
    }
}

/// Write-proposal lifecycle — `pending` is the only resolvable state; every
/// resolve is a compare-and-set on exactly that status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProposalStatus {
    Pending,
    Approved,
    Rejected,
    /// Execution was claimed — a dispatch (and its receipt row) exists;
    /// only `record_execution` may move it from here.
    Executing,
    Executed,
    Stale,
    Expired,
    Failed,
    /// The process lost the race between effect and receipt — the write
    /// MAY have committed and cannot be proven either way; requires
    /// operator reconciliation, never a blind retry.
    ExecutionUnknown,
}

impl ProposalStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            ProposalStatus::Pending => "pending",
            ProposalStatus::Approved => "approved",
            ProposalStatus::Rejected => "rejected",
            ProposalStatus::Executing => "executing",
            ProposalStatus::Executed => "executed",
            ProposalStatus::Stale => "stale",
            ProposalStatus::Expired => "expired",
            ProposalStatus::Failed => "failed",
            ProposalStatus::ExecutionUnknown => "execution_unknown",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "pending" => Some(ProposalStatus::Pending),
            "approved" => Some(ProposalStatus::Approved),
            "rejected" => Some(ProposalStatus::Rejected),
            "executing" => Some(ProposalStatus::Executing),
            "executed" => Some(ProposalStatus::Executed),
            "stale" => Some(ProposalStatus::Stale),
            "expired" => Some(ProposalStatus::Expired),
            "failed" => Some(ProposalStatus::Failed),
            "execution_unknown" => Some(ProposalStatus::ExecutionUnknown),
            _ => None,
        }
    }
}

/// What a tool call may touch — drives whether a run may execute it inline
/// or must stage a write proposal instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ToolEffect {
    /// No mutation — safe to execute inside a run in any mode.
    ReadOnly,
    /// Touches tenant state — requires a write proposal + human approval.
    Mutation,
    /// Reaches an external side effect — same approval posture as Mutation.
    ExternalEffect,
}

/// `ai_conversations` row.
#[derive(Debug, Clone, Serialize)]
pub struct Conversation {
    pub id: Uuid,
    pub owner_user_id: Uuid,
    pub title: Option<String>,
    pub status: String,
    pub summary: Option<String>,
    /// Internal fold cursor — the last message covered by `summary`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary_through_message_id: Option<Uuid>,
    pub archived_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// A client-supplied grounding reference attached to a user message.
///
/// CONTRACT: every ref is validated for shape and bounds and persisted on the
/// message. Refs of a resolvable kind (`invoice`, `bill`, `party`, `item`,
/// `bank_line`, `gst_return`, `ai_action`, see `record_context`) are also
/// resolved: before the run starts the record must exist in the active
/// workspace and the caller must be allowed to read it, and the run's model then
/// reads it as a quoted data block in the user-role context turn. Refs of any
/// other kind stay audit-only: stored, never resolved and never shown to the
/// model. A resolved ref is read-only grounding; it never selects a tool or
/// changes the run's mode or profile.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ContextRef {
    /// What is referenced: a resolvable kind (see above), or any other label an
    /// audit trail wants, e.g. "media" or "evidence_version".
    pub kind: String,
    /// Identifier inside the referenced domain. For a `gst_return`, `YYYY-MM`
    /// with an optional `:GSTIN`; otherwise the record's id.
    pub id: String,
    /// Optional display label for audit/UI echo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// `ai_messages` row.
#[derive(Debug, Clone, Serialize)]
pub struct Message {
    pub id: Uuid,
    pub conversation_id: Uuid,
    pub run_id: Option<Uuid>,
    pub role: String,
    pub content: Value,
    pub context_refs: Value,
    pub attachment_ids: Value,
    pub model_id: Option<String>,
    pub created_at: DateTime<Utc>,
}

/// `ai_runs` row.
#[derive(Debug, Clone, Serialize)]
pub struct Run {
    pub id: Uuid,
    pub conversation_id: Uuid,
    pub status: RunStatus,
    pub mode: RunMode,
    pub provider_id: Option<String>,
    pub model_id: Option<String>,
    pub last_sequence: i64,
    pub step_budget: i32,
    pub tool_call_budget: i32,
    pub token_budget: Option<i64>,
    /// Accumulated model tokens consumed across the whole run (resumes
    /// included) — the durable side of the token budget.
    pub tokens_used: i64,
    /// Model turns taken so far — one per completion call (a single turn can
    /// emit several tool-call messages, so this is counted explicitly rather
    /// than derived from ai_messages).
    pub steps_used: i32,
    pub deadline: Option<DateTime<Utc>>,
    pub error: Option<Value>,
    pub idempotency_key: Option<String>,
    pub proposed_by_user_id: Uuid,
    /// Where the run came from. Decides who drives its continuations: the API
    /// process for chat, the worker (through an `agent.run` job) for trigger.
    pub origin: RunOrigin,
    /// The automation row that authorised a trigger run; `None` for chat.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub automation_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trigger_kind: Option<TriggerKind>,
    /// The entity a trigger run is scoped to (the job's entity).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trigger_entity_id: Option<Uuid>,
    /// The ids the trigger pinned (for example the evidence version and the
    /// parser's extraction run). Never model output.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trigger_subject: Option<Value>,
    /// The agent profile this run executes under (Phase 2b). Chosen when the
    /// run starts, persisted, and the only source reach tools are offered,
    /// staged, approved and executed against. `None` = no reach tools.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// The paired computer this run may act on; the only source machine tools
    /// are offered from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_id: Option<Uuid>,
    /// The device schedule that started the run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_schedule_id: Option<Uuid>,
    /// The provider that actually served the run (requirement 5.1): the admin
    /// console's provider code, the provider kind, `override` for an engine
    /// given its LM directly, or `none` when no settings resolved. Unlike
    /// `provider_id` and `model_id` (the client's selector, re-read on every
    /// execution), the effective columns are accounting only and first-writer:
    /// a resume after the default provider changed keeps the first turn's
    /// values. Per-turn truth is each assistant message's `model_id`.
    pub effective_provider_id: Option<String>,
    /// The model that actually served the run (`lm.model`); `None` until a
    /// model was built.
    pub effective_model_id: Option<String>,
    /// Prompt (input) tokens across the run, summary folds included.
    pub prompt_tokens: i64,
    /// Completion (output) tokens across the run, summary folds included.
    pub completion_tokens: i64,
    /// Set when a cancel arrived while an approved write was dispatching —
    /// the run stays `executing` until the write settles, then honours it.
    pub cancellation_requested_at: Option<DateTime<Utc>>,
    /// The user message this run answers (`None` for a trigger run, which has no
    /// person's message). A retry run shares the message of the run it retries.
    pub user_message_id: Option<Uuid>,
    /// The run this one re-answers; `None` unless it was started as a retry.
    pub retry_of_run_id: Option<Uuid>,
    /// Credits the run was charged (decimal string, six places), or `None` while
    /// it is running or not yet billed. Not a column of `ai_runs`: the API fills
    /// it from the global-catalog ledger when it serialises a finished run.
    pub credits_charged: Option<String>,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
    pub updated_at: DateTime<Utc>,
}

/// Why a retry of a run is refused, or `None` when it may go ahead. A retry
/// regenerates the answer to the conversation's newest question, so the source
/// run must have ended and must be the conversation's latest run.
pub fn retry_block_reason(status: RunStatus, is_latest_run: bool) -> Option<&'static str> {
    if !status.is_terminal() {
        Some("the run is still in progress; wait for it to finish before retrying")
    } else if !is_latest_run {
        Some("only the latest answer in a conversation can be retried")
    } else {
        None
    }
}

/// `ai_run_events` row — replay unit for SSE/resume.
#[derive(Debug, Clone, Serialize)]
pub struct RunEvent {
    pub run_id: Uuid,
    pub sequence: i64,
    pub event_type: String,
    pub data: Value,
    pub created_at: DateTime<Utc>,
}

/// `ai_tool_calls` row.
#[derive(Debug, Clone, Serialize)]
pub struct ToolCallRow {
    pub id: Uuid,
    pub run_id: Uuid,
    pub name: String,
    /// The provider-side call id, so a post-approval resume can emit a legal
    /// tool_result turn even when the approval ran in another process.
    pub provider_call_id: Option<String>,
    pub arguments: Value,
    /// `running`; `awaiting_approval` while a person decides on a write and
    /// `client_pending` while their device answers; then `completed`, `failed`,
    /// `denied`, `expired` or `cancelled`.
    pub status: String,
    pub result: Option<Value>,
    pub audit_id: Option<Uuid>,
    pub error_code: Option<String>,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

/// `ai_write_proposals` row.
#[derive(Debug, Clone, Serialize)]
pub struct WriteProposal {
    pub id: Uuid,
    pub run_id: Uuid,
    pub tool_call_id: Uuid,
    pub tool: String,
    pub payload: Value,
    pub target: Option<Value>,
    pub status: ProposalStatus,
    pub proposed_by_user_id: Uuid,
    pub resolved_by_user_id: Option<Uuid>,
    pub resolved_at: Option<DateTime<Utc>>,
    pub expires_at: Option<DateTime<Utc>>,
    pub execution_audit_id: Option<Uuid>,
    /// `ai_executions.id` once execution is claimed (= proposal id).
    pub execution_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// The newest write proposal of a trigger run, as the review list shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TriggerRunProposal {
    pub id: Uuid,
    pub status: ProposalStatus,
    /// The readable headline the tool wrote for its preview (for example
    /// "Draft a bill for Acme"); `None` when the write carries no preview.
    pub headline: Option<String>,
    pub expires_at: Option<DateTime<Utc>>,
}

/// One trigger-origin run in the owner's review list. It carries only what the
/// platform recorded (the kind, the ids the trigger pinned, the run's status,
/// the failure code and the newest proposal), never model text beyond the
/// preview headline a tool built from its own payload.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TriggerRunItem {
    pub run_id: Uuid,
    pub conversation_id: Uuid,
    pub kind: TriggerKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subject: Option<Value>,
    pub status: RunStatus,
    pub created_at: DateTime<Utc>,
    /// When the run last changed state: the failure time of a failed run, the
    /// moment a parked run was parked.
    pub updated_at: DateTime<Utc>,
    /// The `code` of a failed run's error (`provider_unavailable`,
    /// `deadline_exceeded`, ...); never its message.
    pub error_code: Option<String>,
    pub proposal: Option<TriggerRunProposal>,
}

/// What [`crate::copilot::conversations::store::list_trigger_runs`] may filter
/// on. Every field narrows; none widens beyond the caller's own runs.
#[derive(Debug, Clone, Copy, Default)]
pub struct TriggerRunFilter {
    /// Only runs in this status.
    pub status: Option<RunStatus>,
    /// Only runs whose newest proposal is in this status.
    pub proposal_status: Option<ProposalStatus>,
    /// Only runs that last changed at or after this instant.
    pub since: Option<DateTime<Utc>>,
}

/// `ai_executions` row — the durable receipt of one effect dispatch.
#[derive(Debug, Clone, Serialize)]
pub struct Execution {
    /// Stable execution identity — always equal to `proposal_id`.
    pub id: Uuid,
    pub proposal_id: Uuid,
    pub run_id: Uuid,
    pub tool_call_id: Uuid,
    pub tool: String,
    /// 'gate' | 'internal' | 'external' — drives the recovery disposition.
    pub effect_kind: String,
    /// 'dispatched' | 'committed' | 'failed' | 'ambiguous'.
    pub state: String,
    pub idempotency_key: String,
    pub attempt_count: i32,
    pub started_at: DateTime<Utc>,
    pub completed_at: Option<DateTime<Utc>>,
    pub result: Option<Value>,
    pub audit_id: Option<Uuid>,
    pub provider_reference: Option<String>,
    pub error: Option<Value>,
    /// 'retry_safe' | 'ambiguous' for a stranded dispatched row.
    pub recovery_disposition: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Run event type vocabulary (durable wire contract — never rename).
pub mod event {
    pub const RUN_STARTED: &str = "run.started";
    pub const MESSAGE_DELTA: &str = "message.delta";
    pub const MESSAGE_COMPLETED: &str = "message.completed";
    pub const TOOL_STARTED: &str = "tool.started";
    pub const TOOL_COMPLETED: &str = "tool.completed";
    pub const TOOL_DENIED: &str = "tool.denied";
    pub const APPROVAL_REQUIRED: &str = "tool.approval_required";
    pub const RUN_AWAITING: &str = "run.awaiting_approval";
    /// A machine tool call is waiting on the run's device.
    pub const CLIENT_TOOL_REQUESTED: &str = "client_tool.requested";
    pub const RUN_CLIENT_PENDING: &str = "run.client_tool_pending";
    /// The person's decision on a machine tool call.
    pub const CLIENT_TOOL_APPROVED: &str = "client_tool.approved";
    pub const CLIENT_TOOL_DENIED: &str = "client_tool.denied";
    pub const RUN_RESUMED: &str = "run.resumed";
    pub const PROPOSAL_APPROVED: &str = "proposal.approved";
    pub const PROPOSAL_REJECTED: &str = "proposal.rejected";
    pub const PROPOSAL_EXECUTED: &str = "proposal.executed";
    /// Cancel requested while a write was in flight — not terminal; the
    /// run cancels after the write's receipt lands.
    pub const CANCELLATION_REQUESTED: &str = "run.cancellation_requested";
    /// A pending/approved proposal outlived `expires_at`.
    pub const PROPOSAL_EXPIRED: &str = "proposal.expired";
    pub const RUN_COMPLETED: &str = "run.completed";
    pub const RUN_FAILED: &str = "run.failed";
    pub const RUN_CANCELLED: &str = "run.cancelled";

    /// Terminal event types — an SSE stream ends after emitting one.
    pub fn is_terminal(event_type: &str) -> bool {
        matches!(event_type, RUN_COMPLETED | RUN_FAILED | RUN_CANCELLED)
    }
}

/// Structured run-error code vocabulary (durable wire contract).
pub mod error_code {
    pub const PROVIDER_UNAVAILABLE: &str = "provider_unavailable";
    pub const PROVIDER_TIMEOUT: &str = "provider_timeout";
    pub const INVALID_MODEL_RESPONSE: &str = "invalid_model_response";
    pub const MODEL_NOT_CONFIGURED: &str = "model_not_configured";
    pub const TOOL_DENIED: &str = "tool_denied";
    pub const BUDGET_EXCEEDED: &str = "budget_exceeded";
    pub const DEADLINE_EXCEEDED: &str = "deadline_exceeded";
    pub const STALE_PROPOSAL: &str = "stale_proposal";
    /// A process restart stranded the run/proposal — the write never ran.
    pub const INTERRUPTED: &str = "interrupted";
    /// Execution claimed but the receipt is unprovable — needs operator
    /// reconciliation; no blind retry and no false "did not run" claim.
    pub const EXECUTION_UNKNOWN: &str = "execution_unknown";
    /// The approval window elapsed before resolution.
    pub const PROPOSAL_EXPIRED: &str = "proposal_expired";
    /// Cancel arrived while an approved write was dispatching.
    pub const WRITE_IN_PROGRESS: &str = "write_in_progress";
    /// The person a trigger acts as is no longer allowed to: their membership
    /// is gone or no longer covers the run.
    pub const TRIGGER_OWNER_UNAUTHORIZED: &str = "trigger_owner_unauthorized";
    /// The workspace's data plane is a dedicated database, which the worker
    /// lane does not run model turns against.
    pub const TRIGGER_TENANT_UNSUPPORTED: &str = "trigger_tenant_unsupported";
    /// The person the run bills is out of AI credits (a triggered run is
    /// refused before it spends a model call).
    pub const INSUFFICIENT_CREDITS: &str = "insufficient_credits";
    pub const INTERNAL: &str = "internal";
}

#[cfg(test)]
mod retry_tests {
    use super::{retry_block_reason, RunStatus};

    #[test]
    fn retry_needs_a_finished_latest_run() {
        for status in [
            RunStatus::Completed,
            RunStatus::Failed,
            RunStatus::Cancelled,
        ] {
            assert_eq!(retry_block_reason(status, true), None);
            assert!(retry_block_reason(status, false).is_some());
        }
        for status in [
            RunStatus::Queued,
            RunStatus::Running,
            RunStatus::AwaitingApproval,
            RunStatus::Executing,
        ] {
            assert!(retry_block_reason(status, true).is_some());
            assert!(retry_block_reason(status, false).is_some());
        }
    }
}
