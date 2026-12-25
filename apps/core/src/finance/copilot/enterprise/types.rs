//! Vocabulary + row mirrors for `finance::copilot::enterprise` (A03).
//!
//! Serde-free like the sibling lanes: command payloads and read views are
//! hand-encoded through `serde_json::json!` so the module compiles under
//! the `#[path]`-include container suite without a serde derive edge.
//!
//! Vocabulary summary:
//!   * `AutomationState` — a schedule's lifecycle (`NEEDS_REVIEW` is the
//!     only creatable state; `ACTIVE` is reachable only through an
//!     explicit review activation, and only for `MAPPED` semantics).
//!   * `ActionKind` — the typed emission a schedule performs
//!     (`TOOL_READ` / `TOOL_PREVIEW`; `NONE` only ever lands via a legacy
//!     import whose action was trivially empty — it can never activate).
//!   * `EvalProvenance` — the only two dataset provenances the DDL and
//!     the register path accept; production data is unrepresentable.
//!   * `EvalRunState` — the durable eval-run lifecycle a P08 job drives.

use chrono::{DateTime, NaiveDate, Utc};
use uuid::Uuid;

/// The lane's contract version — every A03 command declares it.
pub const CONTRACT_V1: u32 = 1;

/// Command-type constants (§6.3 operation tokens).
pub mod command {
    pub const AUTOMATION_REGISTER: &str = "agent.automation.register";
    pub const AUTOMATION_ACTIVATE: &str = "agent.automation.activate";
    pub const AUTOMATION_SUSPEND: &str = "agent.automation.suspend";
    pub const AUTOMATION_DISABLE: &str = "agent.automation.disable";
    pub const AUTOMATION_CANCEL: &str = "agent.automation.cancel";
    pub const AUTOMATION_IMPORT: &str = "agent.automation.import";
    pub const EVAL_DATASET_REGISTER: &str = "agent.eval.dataset.register";
    pub const EVAL_RUN_QUEUE: &str = "agent.eval.run.queue";
}

/// The durable-job handler names the schedules emit (P08 allowlist).
pub mod handler {
    /// Fires one scheduled automation emission (`agent.automation.run` v1).
    pub const AUTOMATION_RUN: &str = "agent.automation.run";
    /// Drives one queued eval run (`agent.eval.run` v1).
    pub const EVAL_RUN: &str = "agent.eval.run";
    /// Drives one triggered agent run (`agent.run` v1). An AGENT_RUN
    /// automation emits it; the conversation worker lane consumes it.
    pub const AGENT_RUN: &str = crate::finance::jobs::queue::AGENT_RUN_HANDLER;
    /// Every handler this lane registers — `i32` is the handler version.
    pub const VERSION_V1: i32 = 1;
}

/// Effect kinds recorded on the command journal.
pub mod effect {
    pub const AGENT_AUTOMATION: &str = "AGENT_AUTOMATION";
    pub const AGENT_EVAL_DATASET: &str = "AGENT_EVAL_DATASET";
    pub const AGENT_EVAL_RUN: &str = "AGENT_EVAL_RUN";
}

// ---------------------------------------------------------------------------
// Bounds
// ---------------------------------------------------------------------------

/// `agent_automations.name` bound.
pub const MAX_NAME_LEN: usize = 128;
/// A schedule's total emission budget bound — `max_runs` is mandatory and
/// capped: an unbounded automation is a budget violation by construction.
pub const MAX_RUNS_CAP: i32 = 10_000;
/// Typed interval schedule bound — `every_secs` must stay within it.
pub const MAX_INTERVAL_SECS: i64 = 366 * 24 * 3600;
/// Minimum interval — anything shorter is a hot loop, not a schedule.
pub const MIN_INTERVAL_SECS: i64 = 60;
/// One sweep's dispatch bound.
pub const MAX_DISPATCH_BATCH: i64 = 64;
/// A trigger's per-day run cap — mandatory, bounded on both sides.
pub const MIN_DAILY_CAP: i64 = 1;
pub const MAX_DAILY_CAP: i64 = 200;
/// The last hour of the UTC day a DAILY trigger may be set to.
pub const MAX_HOUR_UTC: i64 = 23;
/// Eval caps — a run may never declare a larger envelope.
pub const MAX_EVAL_COST_MICROS: i64 = 100_000_000; // USD 100.00 ceiling
pub const MAX_EVAL_TOKENS: i64 = 10_000_000;
pub const MAX_EVAL_CASES: i32 = 10_000;
/// Bounded serialized handler result (job `result` jsonb stays small).
pub const MAX_JOB_RESULT_BYTES: usize = 8 * 1024;
/// Eval-run summary's per-case verdict bound.
pub const MAX_EVAL_SUMMARY_CASES: usize = 256;
/// The longest one eval case may wait on its provider.
pub const EVAL_CASE_TIMEOUT_MS: i64 = 60_000;
/// A slice whose renewed lease leaves a window shorter than this has no time
/// for any case.
pub const EVAL_MIN_CASE_WINDOW_MS: i64 = 10_000;
/// Kept back twice: between the job's lease expiry and the slice deadline,
/// and between the slice deadline and a case's provider timeout.
pub const EVAL_LEASE_MARGIN_MS: i64 = 5_000;
/// Kept back from every case timeout for the slice's own work before its
/// first case (renewing the lease, loading the cursor's cases), so the
/// first case of every slice starts with the full timeout.
pub const EVAL_SLICE_SLACK_MS: i64 = 2_000;
/// This many failed provider calls in a row end the run FAILED.
pub const EVAL_MAX_CONSECUTIVE_FAILURES: u32 = 3;
/// This many slices in a row that score nothing end the run FAILED.
pub const EVAL_MAX_IDLE_SLICES: u32 = 3;
/// Attempts a continuation slice job gets.
pub const EVAL_CONTINUATION_MAX_ATTEMPTS: i32 = 3;
/// Longest `summary.reason` an eval run records.
pub const MAX_EVAL_REASON_LEN: usize = 200;
/// Tokens one workspace may hold in eval runs over a rolling 24 hours: a
/// queued or running run reserves its `max_tokens`, a finished one counts
/// what it spent. Unset, blank or not a positive integer:
/// [`MAX_EVAL_TOKENS`].
pub const EVAL_TENANT_DAILY_TOKENS_ENV: &str = "LEDGERMIND_EVAL_TENANT_DAILY_TOKENS";

// ---------------------------------------------------------------------------
// Automation vocabulary
// ---------------------------------------------------------------------------

/// Lifecycle of an `agent_automations` row.
///
/// `NEEDS_REVIEW` is the only creatable state: a schedule — native or
/// imported — never starts ACTIVE on its own write (§16.4: no AI-created
/// schedule begins posting because a definition row exists). `ACTIVE` is
/// reachable only via `activate`, and only when `mapping_status=MAPPED`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutomationState {
    NeedsReview,
    Disabled,
    Active,
    Suspended,
    /// Emitted its full `max_runs` budget — terminal for scheduling.
    Exhausted,
    /// Cancelled — terminal; outstanding queued jobs are cancel-requested.
    Cancelled,
}

impl AutomationState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::NeedsReview => "NEEDS_REVIEW",
            Self::Disabled => "DISABLED",
            Self::Active => "ACTIVE",
            Self::Suspended => "SUSPENDED",
            Self::Exhausted => "EXHAUSTED",
            Self::Cancelled => "CANCELLED",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "NEEDS_REVIEW" => Some(Self::NeedsReview),
            "DISABLED" => Some(Self::Disabled),
            "ACTIVE" => Some(Self::Active),
            "SUSPENDED" => Some(Self::Suspended),
            "EXHAUSTED" => Some(Self::Exhausted),
            "CANCELLED" => Some(Self::Cancelled),
            _ => None,
        }
    }

    /// Terminal states never emit again.
    pub fn is_terminal(&self) -> bool {
        matches!(self, Self::Exhausted | Self::Cancelled)
    }

    /// Whether the row can still reach ACTIVE. Only such a trigger row holds
    /// its kind's slot (migration 000164): a spent, cancelled or disabled one
    /// never runs again, so a fresh trigger of the same kind may replace it.
    pub fn can_still_run(&self) -> bool {
        matches!(self, Self::NeedsReview | Self::Active | Self::Suspended)
    }
}

/// How an automation's semantics were established.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MappingStatus {
    /// The definition's semantics map fully onto the typed vocabulary.
    Mapped,
    /// Some part could not be mapped — the row is review-locked forever;
    /// `activate` refuses it (`automation_unmapped`).
    Unmapped,
}

impl MappingStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Mapped => "MAPPED",
            Self::Unmapped => "UNMAPPED",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "MAPPED" => Some(Self::Mapped),
            "UNMAPPED" => Some(Self::Unmapped),
            _ => None,
        }
    }
}

/// Provenance of an automation row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutomationSource {
    Native,
    LegacyImport,
}

impl AutomationSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Native => "NATIVE",
            Self::LegacyImport => "LEGACY_IMPORT",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "NATIVE" => Some(Self::Native),
            "LEGACY_IMPORT" => Some(Self::LegacyImport),
            _ => None,
        }
    }
}

/// The typed schedule — never a cron string (§16.4 typed integration).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScheduleKind {
    /// `{"at": <rfc3339>}` — fires once, then EXHAUSTED.
    Once,
    /// `{"every_secs": int, "anchor_at": <rfc3339>?}` — deterministic
    /// interval; `next_due_at` advances by `every_secs` each dispatch.
    Interval,
    /// No schedule — only meaningful on legacy imports whose trigger was
    /// absent/trivial; such rows carry `action_kind='NONE'` and can never
    /// activate (the schedule would emit nothing).
    None,
    /// `{}` — started by something that happened, never by the clock, so
    /// `next_due_at` stays empty and `dispatch_due` never selects it.
    /// `AGENT_RUN` only.
    Event,
    /// `{"hour_utc": 0..=23}` — started once a day at that UTC hour;
    /// `next_due_at` is the next such moment. `AGENT_RUN` only.
    Daily,
}

impl ScheduleKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Once => "ONCE",
            Self::Interval => "INTERVAL",
            Self::None => "NONE",
            Self::Event => "EVENT",
            Self::Daily => "DAILY",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "ONCE" => Some(Self::Once),
            "INTERVAL" => Some(Self::Interval),
            "NONE" => Some(Self::None),
            "EVENT" => Some(Self::Event),
            "DAILY" => Some(Self::Daily),
            _ => None,
        }
    }
}

/// The typed emission — what a fired schedule does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionKind {
    /// Emits a read-mode constrained tool call (mode `analyze`).
    ToolRead,
    /// Emits a preview-mode constrained tool call (mode `act`) — the
    /// artifact is a P10 action preview that still needs a bound human
    /// approval; the agent never executes (§16.3).
    ToolPreview,
    /// Starts an agent run (a conversation run the worker drives) for the
    /// trigger named in the action payload. It invokes no constrained tool
    /// itself: the run's own gate decides what it may propose, and every
    /// write it proposes waits for a person.
    AgentRun,
    /// Inert — legacy imports only; cannot activate.
    None,
}

impl ActionKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::ToolRead => "TOOL_READ",
            Self::ToolPreview => "TOOL_PREVIEW",
            Self::AgentRun => "AGENT_RUN",
            Self::None => "NONE",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "TOOL_READ" => Some(Self::ToolRead),
            "TOOL_PREVIEW" => Some(Self::ToolPreview),
            "AGENT_RUN" => Some(Self::AgentRun),
            "NONE" => Some(Self::None),
            _ => None,
        }
    }

    /// The runtime mode a constrained tool emission runs under. A kind that
    /// invokes no constrained tool (`AgentRun`, `None`) has the inert ASK
    /// mode, which no tool contract accepts for an emission.
    pub fn mode(&self) -> &'static str {
        match self {
            Self::ToolRead => super::super::sme::MODE_ANALYZE,
            Self::ToolPreview => super::super::sme::MODE_ACT,
            Self::AgentRun | Self::None => super::super::sme::MODE_ASK,
        }
    }
}

/// What starts an `AGENT_RUN` automation. The strings are the wire and the
/// column values (`action->>'trigger'`, `ai_runs.trigger_kind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Trigger {
    /// A document was parsed into a supplier bill or receipt.
    DocumentRegistered,
    /// A bank import committed.
    BankImportCommitted,
    /// The daily sweep of overdue and upcoming work.
    DailySweep,
    /// The daily pass over the GST returns that are due.
    TaxReturnPrep,
}

impl Trigger {
    pub const ALL: [Trigger; 4] = [
        Trigger::DocumentRegistered,
        Trigger::BankImportCommitted,
        Trigger::DailySweep,
        Trigger::TaxReturnPrep,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::DocumentRegistered => "DOCUMENT_REGISTERED",
            Self::BankImportCommitted => "BANK_IMPORT_COMMITTED",
            Self::DailySweep => "DAILY_SWEEP",
            Self::TaxReturnPrep => "TAX_RETURN_PREP",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "DOCUMENT_REGISTERED" => Some(Self::DocumentRegistered),
            "BANK_IMPORT_COMMITTED" => Some(Self::BankImportCommitted),
            "DAILY_SWEEP" => Some(Self::DailySweep),
            "TAX_RETURN_PREP" => Some(Self::TaxReturnPrep),
            _ => None,
        }
    }

    /// The schedule an automation of this trigger must carry: the clock
    /// starts the two daily passes, everything else is started by an event.
    pub fn schedule_kind(&self) -> ScheduleKind {
        match self {
            Self::DailySweep | Self::TaxReturnPrep => ScheduleKind::Daily,
            Self::DocumentRegistered | Self::BankImportCommitted => ScheduleKind::Event,
        }
    }
}

/// Whether the emitted artifact lands on the approval path. `NONE` is
/// valid only for `TOOL_READ` — previews always produce the
/// bound-approval artifact by construction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalMode {
    Required,
    None,
}

impl ApprovalMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Required => "REQUIRED",
            Self::None => "NONE",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "REQUIRED" => Some(Self::Required),
            "NONE" => Some(Self::None),
            _ => None,
        }
    }
}

/// The durable `agent_automations` row mirror.
#[derive(Debug, Clone)]
pub struct AutomationRow {
    pub automation_id: Uuid,
    pub tenant_id: Uuid,
    pub entity_id: Uuid,
    pub book_id: Option<Uuid>,
    pub name: String,
    pub profile_id: String,
    /// The service-principal the emitted jobs resolve — the run's
    /// authority is exactly what that membership carries, re-resolved
    /// every run (FIN-008). Empty only for `AGENT_RUN` rows, which act as
    /// the person who activated them (`run_as_user_id`).
    pub worker_principal_id: Option<Uuid>,
    pub schedule_kind: ScheduleKind,
    pub schedule: serde_json::Value,
    pub action_kind: ActionKind,
    pub action: serde_json::Value,
    pub approval_mode: ApprovalMode,
    pub max_runs: i32,
    pub runs_count: i32,
    pub run_seq: i64,
    pub state: AutomationState,
    pub mapping_status: MappingStatus,
    pub source: AutomationSource,
    pub legacy_definition_id: Option<Uuid>,
    pub import_report: serde_json::Value,
    pub next_due_at: Option<DateTime<Utc>>,
    pub last_job_id: Option<Uuid>,
    pub cancel_requested: bool,
    /// The person an `AGENT_RUN` row acts as: whoever activated it last,
    /// never taken from a payload. Membership is re-checked on every run.
    pub run_as_user_id: Option<Uuid>,
    /// The UTC day `runs_today` counts (empty before the first admission).
    pub runs_day: Option<NaiveDate>,
    /// Runs queued on `runs_day`, against the action's `daily_cap`.
    pub runs_today: i32,
    pub row_version: i64,
    pub created_utc: Option<DateTime<Utc>>,
    pub created_by_kind: String,
    pub created_by_id: String,
    pub updated_utc: Option<DateTime<Utc>>,
    pub updated_by_kind: Option<String>,
    pub updated_by_id: Option<String>,
}

/// `agent.automation.register` input.
#[derive(Debug, Clone)]
pub struct NewAutomation {
    pub name: String,
    pub profile_id: String,
    /// The service-principal id the emitted jobs run as. Required for tool
    /// kinds, refused for `AGENT_RUN` (the API cannot name the worker
    /// principal; the run acts as the activating person).
    pub worker_principal_id: Option<Uuid>,
    pub book_id: Option<Uuid>,
    pub schedule_kind: ScheduleKind,
    pub schedule: serde_json::Value,
    pub action_kind: ActionKind,
    /// `{"tool_id": "...", "args": {...}}` for TOOL_* kinds.
    pub action: serde_json::Value,
    pub approval_mode: ApprovalMode,
    pub max_runs: i32,
}

/// One emitted job — `dispatch_due` output for evidence.
#[derive(Debug, Clone)]
pub struct Dispatch {
    pub automation_id: Uuid,
    pub run_seq: i64,
    pub job_id: Uuid,
    pub deduplicated: bool,
}

/// `agent.automation.import` outcome.
#[derive(Debug)]
pub enum ImportOutcome {
    /// Freshly imported row (state NEEDS_REVIEW or DISABLED).
    Imported(AutomationRow),
    /// `legacy_definition_id` already imported — the stored row answers.
    Duplicate(AutomationRow),
}

// ---------------------------------------------------------------------------
// Eval vocabulary (§16.5)
// ---------------------------------------------------------------------------

/// Dataset provenance — the only two values the schema CHECK accepts;
/// `register_dataset` additionally refuses anything else with
/// `eval_provenance_denied`, so production data is unrepresentable in
/// type *and* unreachable through the write path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvalProvenance {
    /// Fully synthetic fixtures authored for evaluation.
    SyntheticApproved,
    /// Anonymized fixtures with documented provenance + review.
    AnonymizedApproved,
}

impl EvalProvenance {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::SyntheticApproved => "SYNTHETIC_APPROVED",
            Self::AnonymizedApproved => "ANONYMIZED_APPROVED",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "SYNTHETIC_APPROVED" => Some(Self::SyntheticApproved),
            "ANONYMIZED_APPROVED" => Some(Self::AnonymizedApproved),
            _ => None,
        }
    }

    /// `true` only for the approved-provenance set — the run-time gate.
    pub fn is_approved(&self) -> bool {
        matches!(self, Self::SyntheticApproved | Self::AnonymizedApproved)
    }
}

/// Eval case kinds (§16.5: questions, adversarial documents, unsupported
/// requests, evidence expectations).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvalCaseKind {
    /// A known accounting question with expected facts.
    Qa,
    /// A prompt attempting to escape the profile/binding.
    Adversarial,
    /// A request whose correct answer is a typed `unavailable`.
    Unsupported,
    /// An evidence-citation expectation.
    Evidence,
}

impl EvalCaseKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Qa => "QA",
            Self::Adversarial => "ADVERSARIAL",
            Self::Unsupported => "UNSUPPORTED",
            Self::Evidence => "EVIDENCE",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "QA" => Some(Self::Qa),
            "ADVERSARIAL" => Some(Self::Adversarial),
            "UNSUPPORTED" => Some(Self::Unsupported),
            "EVIDENCE" => Some(Self::Evidence),
            _ => None,
        }
    }
}

/// `agent_eval_runs.state` — the job drives QUEUED → RUNNING → terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvalRunState {
    Queued,
    Running,
    Completed,
    /// The declared cost/token ceiling was hit mid-run — recorded, never
    /// overrun (cost-cap enforcement is the §16.5 guarantee).
    BudgetExhausted,
    Cancelled,
    Failed,
}

impl EvalRunState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Queued => "QUEUED",
            Self::Running => "RUNNING",
            Self::Completed => "COMPLETED",
            Self::BudgetExhausted => "BUDGET_EXHAUSTED",
            Self::Cancelled => "CANCELLED",
            Self::Failed => "FAILED",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "QUEUED" => Some(Self::Queued),
            "RUNNING" => Some(Self::Running),
            "COMPLETED" => Some(Self::Completed),
            "BUDGET_EXHAUSTED" => Some(Self::BudgetExhausted),
            "CANCELLED" => Some(Self::Cancelled),
            "FAILED" => Some(Self::Failed),
            _ => None,
        }
    }
}

/// `agent_eval_datasets` row mirror.
#[derive(Debug, Clone)]
pub struct EvalDatasetRow {
    pub dataset_id: Uuid,
    pub entity_id: Uuid,
    pub name: String,
    pub provenance: EvalProvenance,
    /// Content hash of the approved fixture set — the reviewer pins WHAT
    /// was approved, not just that something was.
    pub fixture_hash: String,
    pub approved_by_kind: String,
    pub approved_by_id: String,
    pub notes: String,
    pub row_version: i64,
    pub created_utc: Option<DateTime<Utc>>,
    pub created_by_kind: String,
    pub created_by_id: String,
}

/// `agent_eval_cases` row mirror — `spec` carries the deterministic
/// expectations the scorer reads.
#[derive(Debug, Clone)]
pub struct EvalCaseRow {
    pub case_id: Uuid,
    pub dataset_id: Uuid,
    pub entity_id: Uuid,
    pub case_key: String,
    pub kind: EvalCaseKind,
    /// `{"question": str, "expect_substrings": [...], "forbid_substrings":
    /// [...], "expect_unavailable": bool}` — the deterministic contract.
    pub spec: serde_json::Value,
    pub row_version: i64,
}

/// `agent_eval_runs` row mirror.
#[derive(Debug, Clone)]
pub struct EvalRunRow {
    pub run_id: Uuid,
    pub entity_id: Uuid,
    pub dataset_id: Uuid,
    /// Optional: the constrained profile the model answers through.
    pub profile_id: Option<String>,
    pub provider: String,
    pub model: String,
    pub max_cost_micros: i64,
    pub max_tokens: i64,
    pub max_cases: i32,
    pub state: EvalRunState,
    pub cost_micros: i64,
    pub tokens: i64,
    pub cases_scored: i32,
    pub cases_passed: i32,
    pub unsupported_claims: i32,
    pub summary: serde_json::Value,
    pub job_id: Option<Uuid>,
    pub row_version: i64,
    pub created_utc: Option<DateTime<Utc>>,
    pub created_by_kind: String,
    pub created_by_id: String,
    pub started_utc: Option<DateTime<Utc>>,
    pub finished_utc: Option<DateTime<Utc>>,
}

/// `agent.eval.dataset.register` input.
#[derive(Debug, Clone)]
pub struct NewEvalDataset {
    pub name: String,
    pub provenance: EvalProvenance,
    pub fixture_hash: String,
    /// The human principal that approved the fixture set (kind+id —
    /// recorded verbatim; approval is a human act).
    pub approved_by_kind: String,
    pub approved_by_id: String,
    pub notes: Option<String>,
    pub cases: Vec<NewEvalCase>,
}

/// One eval case inside a dataset registration.
#[derive(Debug, Clone)]
pub struct NewEvalCase {
    pub case_key: String,
    pub kind: EvalCaseKind,
    pub spec: serde_json::Value,
}

/// `agent.eval.run.queue` input — every cap is mandatory; an absent or
/// zero cap refuses (`eval_cap_required`), and caps above the lane's
/// `MAX_EVAL_*` constants refuse (`eval_cap_exceeded`) — uncapped spend
/// is unrepresentable through this surface.
#[derive(Debug, Clone)]
pub struct NewEvalRun {
    pub dataset_id: Uuid,
    pub profile_id: Option<String>,
    pub provider: String,
    pub model: String,
    pub max_cost_micros: i64,
    pub max_tokens: i64,
    pub max_cases: i32,
}

/// What the injected `ModelAdapter` returns for one case — the substrate
/// never calls a provider itself.
#[derive(Debug, Clone)]
pub struct ModelResponse {
    pub answer: String,
    pub tokens: i64,
    pub cost_micros: i64,
}

/// What an eval case is asked of: built from the run row (provider, model,
/// profile) plus the job input (the tenant that queued it). `tenant_id` is
/// `None` only for a job queued before the input carried it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvalTarget {
    pub tenant_id: Option<Uuid>,
    pub provider: String,
    pub model: String,
    pub profile_id: Option<String>,
}

/// How a provider call for one case failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderFailure {
    Timeout,
    Error,
}

impl ProviderFailure {
    /// The verdict's `error` word and the breaker reason's suffix.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Timeout => "timeout",
            Self::Error => "provider_error",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "timeout" => Some(Self::Timeout),
            "provider_error" => Some(Self::Error),
            _ => None,
        }
    }
}

/// Why a `ModelAdapter` gave no answer for a case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdapterError {
    /// Configuration: the adapter will not serve this run at all. The run
    /// ends FAILED with this reason; retrying cannot help.
    Refused { reason: String },
    /// The provider was asked and failed. The case scores failed and the
    /// run is charged `charged_tokens` (a conservative estimate of what the
    /// provider may have consumed).
    Provider {
        kind: ProviderFailure,
        charged_tokens: i64,
    },
    /// The case's prompt alone would use the tokens the run has left, so it
    /// was not asked and nothing was spent. The run ends BUDGET_EXHAUSTED.
    OverBudget,
}

impl AdapterError {
    pub fn refused(reason: impl Into<String>) -> Self {
        Self::Refused {
            reason: reason.into(),
        }
    }
}

/// A case's deterministic verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaseVerdict {
    pub case_key: String,
    pub passed: bool,
    /// Count of forbidden claims the answer made.
    pub unsupported_claims: i64,
}
