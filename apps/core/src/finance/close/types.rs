//! Close-domain contract vocabulary (E07) — command names, effect kinds,
//! typed enums, row mirrors and the caller-facing spec structs.
//!
//! Serde-free by design: the container suite compiles this module through
//! `#[path]` shims without a `serde` dependency — every payload/result is
//! hand-encoded via `serde_json::json!` and decoded field-by-field.

use uuid::Uuid;

/// Contract version stamped on every close command envelope.
pub const CONTRACT_V1: u32 = 1;

/// Lane command names — the controller's dispatch table maps these.
pub mod command {
    /// `close.definition.create` — `entity:manage`.
    pub const DEFINITION_CREATE: &str = "close.definition.create";
    /// `close.definition.revise` — `entity:manage`.
    pub const DEFINITION_REVISE: &str = "close.definition.revise";
    /// `close.definition.retire` — `entity:manage`.
    pub const DEFINITION_RETIRE: &str = "close.definition.retire";
    /// `close.definition.activate` — `entity:manage`.
    pub const DEFINITION_ACTIVATE: &str = "close.definition.activate";
    /// `close.run.open` — `period:close`.
    pub const RUN_OPEN: &str = "close.run.open";
    /// `close.readiness.evaluate` — `period:close`.
    pub const READINESS_EVALUATE: &str = "close.readiness.evaluate";
    /// `close.evidence.attach` — `period:close`.
    pub const EVIDENCE_ATTACH: &str = "close.evidence.attach";
    /// `close.signoff.record` — `period:close`.
    pub const SIGNOFF_RECORD: &str = "close.signoff.record";
    /// `close.period.commit` — `period:close`.
    pub const PERIOD_COMMIT: &str = "close.period.commit";
    /// `close.period.reopen` — `period:reopen` + a bound P10 approval.
    pub const PERIOD_REOPEN: &str = "close.period.reopen";
    /// `close.period.request_reopen` — `period:reopen`; opens the bound
    /// approval `close.period.reopen` later verifies (no client can compute
    /// that digest, so the server requests it).
    pub const PERIOD_REQUEST_REOPEN: &str = "close.period.request_reopen";
    /// `close.fiscal_year.open` — `period:close`; opens the next fiscal year
    /// and its twelve monthly periods.
    pub const FISCAL_YEAR_OPEN: &str = "close.fiscal_year.open";
}

/// Effect kinds emitted on `command_effects`.
pub mod effect {
    /// A close definition row (create/revise/lifecycle).
    pub const DEFINITION: &str = "CLOSE_DEFINITION";
    /// A close run row.
    pub const RUN: &str = "CLOSE_RUN";
    /// A readiness snapshot + its per-check results.
    pub const SNAPSHOT: &str = "CLOSE_SNAPSHOT";
    /// A recorded signoff.
    pub const SIGNOFF: &str = "CLOSE_SIGNOFF";
    /// An evidence binding.
    pub const EVIDENCE: &str = "CLOSE_EVIDENCE";
    /// The period state transition itself (SOFT_CLOSED/CLOSED commit
    /// or CLOSED -> OPEN reopen).
    pub const PERIOD: &str = "CLOSE_PERIOD";
    /// An invalidation ledger entry written by reopen.
    pub const INVALIDATION: &str = "CLOSE_INVALIDATION";
}

/// The typed check vocabulary a close definition may schedule
/// (handoff §14.7 examples — never arbitrary SQL).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckKind {
    /// C08 subledger/GL control tie-out (`reporting::sme::tieout`).
    ArApControlTieOut,
    /// K03 recon sessions/lines covering the period must be closed out.
    BankReconciliation,
    /// Inventory valuation vs the GL inventory accounts.
    InventoryGlTieOut,
    /// SUSPENSE-role accounts must net to zero.
    SuspenseReview,
    /// E03/E04 pending occurrences due within the period.
    ScheduledPostings,
    /// E05 intercompany operations must reach a terminal state.
    IntercompanyBalance,
    /// X01 OPEN findings at-or-above the param severity must be clear.
    ControlFindings,
    /// P10 required work items must be resolved.
    OpenWorkItems,
}

impl CheckKind {
    /// Wire/storage token.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::ArApControlTieOut => "AR_AP_CONTROL_TIE_OUT",
            Self::BankReconciliation => "BANK_RECONCILIATION",
            Self::InventoryGlTieOut => "INVENTORY_GL_TIE_OUT",
            Self::SuspenseReview => "SUSPENSE_REVIEW",
            Self::ScheduledPostings => "SCHEDULED_POSTINGS",
            Self::IntercompanyBalance => "INTERCOMPANY_BALANCE",
            Self::ControlFindings => "CONTROL_FINDINGS",
            Self::OpenWorkItems => "OPEN_WORK_ITEMS",
        }
    }

    /// Parse a stored/declared token.
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "AR_AP_CONTROL_TIE_OUT" => Self::ArApControlTieOut,
            "BANK_RECONCILIATION" => Self::BankReconciliation,
            "INVENTORY_GL_TIE_OUT" => Self::InventoryGlTieOut,
            "SUSPENSE_REVIEW" => Self::SuspenseReview,
            "SCHEDULED_POSTINGS" => Self::ScheduledPostings,
            "INTERCOMPANY_BALANCE" => Self::IntercompanyBalance,
            "CONTROL_FINDINGS" => Self::ControlFindings,
            "OPEN_WORK_ITEMS" => Self::OpenWorkItems,
            _ => return None,
        })
    }
}

/// Hard checks gate the commit; soft checks are advisory unless the
/// definition's exception policy waives them with a recorded note.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckLevel {
    /// Blocks `close.period.commit` unless PASS.
    Hard,
    /// Recorded; a FAIL only blocks when not waived per policy.
    Soft,
}

impl CheckLevel {
    /// Wire/storage token.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Hard => "HARD",
            Self::Soft => "SOFT",
        }
    }

    /// Parse a stored/declared token.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "HARD" => Some(Self::Hard),
            "SOFT" => Some(Self::Soft),
            _ => None,
        }
    }
}

/// Per-check evaluation verdict. `STALE` is a derived-at-read verdict —
/// never stored: a stored PASS/WAIVED recomputes STALE when its
/// source-version token no longer matches live data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// The check evaluated and passed.
    Pass,
    /// The check evaluated and failed.
    Fail,
    /// The check failed but the gate waived it under policy + note.
    Waived,
    /// The check could not attest — a missing source surface or an
    /// evaluator gap. Never green: a HARD UNAVAILABLE blocks.
    Unavailable,
    /// Derived only: the stored verdict predates a source move.
    Stale,
}

impl Verdict {
    /// Wire/storage token (`Stale` never serializes into storage).
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pass => "PASS",
            Self::Fail => "FAIL",
            Self::Waived => "WAIVED",
            Self::Unavailable => "UNAVAILABLE",
            Self::Stale => "STALE",
        }
    }

    /// Parse a stored token.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "PASS" => Some(Self::Pass),
            "FAIL" => Some(Self::Fail),
            "WAIVED" => Some(Self::Waived),
            "UNAVAILABLE" => Some(Self::Unavailable),
            _ => None,
        }
    }

    /// Whether this verdict satisfies a blocking check at the gate.
    pub fn is_green(&self) -> bool {
        matches!(self, Self::Pass | Self::Waived)
    }
}

/// Close definition lifecycle — DRAFT -> ACTIVE -> RETIRED.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DefinitionStatus {
    /// Authoring state; cannot open runs.
    Draft,
    /// Armed — `close.run.open` accepts it.
    Active,
    /// Terminal — retained for history.
    Retired,
}

impl DefinitionStatus {
    /// Wire/storage token.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Draft => "DRAFT",
            Self::Active => "ACTIVE",
            Self::Retired => "RETIRED",
        }
    }

    /// Parse a stored token.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "DRAFT" => Some(Self::Draft),
            "ACTIVE" => Some(Self::Active),
            "RETIRED" => Some(Self::Retired),
            _ => None,
        }
    }
}

/// Run lifecycle — OPEN -> COMMITTED -> REOPENED.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunStatus {
    /// Orchestration in progress.
    Open,
    /// The close committed (period reached the target state).
    Committed,
    /// The committed close was later reopened.
    Reopened,
}

impl RunStatus {
    /// Wire/storage token.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Open => "OPEN",
            Self::Committed => "COMMITTED",
            Self::Reopened => "REOPENED",
        }
    }

    /// Parse a stored token.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "OPEN" => Some(Self::Open),
            "COMMITTED" => Some(Self::Committed),
            "REOPENED" => Some(Self::Reopened),
            _ => None,
        }
    }
}

/// Reopen-invalidation subject vocabulary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InvalidationKind {
    /// A lane readiness snapshot (`close_readiness_snapshots`).
    ReadinessSnapshot,
    /// A source-versioned report snapshot (e.g. temporal manifests).
    ReportSnapshot,
    /// The period mark itself.
    PeriodMark,
}

impl InvalidationKind {
    /// Wire/storage token.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::ReadinessSnapshot => "READINESS_SNAPSHOT",
            Self::ReportSnapshot => "REPORT_SNAPSHOT",
            Self::PeriodMark => "PERIOD_MARK",
        }
    }
}

// ---------------------------------------------------------------------------
// Row mirrors (decoded results — reads return these)
// ---------------------------------------------------------------------------

/// `close_definitions` row.
#[derive(Debug, Clone)]
pub struct CloseDefinition {
    /// Primary key.
    pub definition_id: Uuid,
    /// Tenant scope.
    pub entity_id: Uuid,
    /// Book scope.
    pub book_id: Uuid,
    /// Caller code (unique per entity+book).
    pub code: String,
    /// Display name.
    pub name: String,
    /// Accountable owner label.
    pub owner: String,
    /// Signoff quorum.
    pub required_signoffs: i32,
    /// Exception policy blob.
    pub exception_policy: serde_json::Value,
    /// Lifecycle.
    pub status: DefinitionStatus,
    /// Definition version.
    pub version: i32,
    /// The commanding write that created the row (write-once).
    pub created_command_id: Uuid,
    /// Optimistic-concurrency counter.
    pub row_version: i64,
}

/// `close_definition_checks` row.
#[derive(Debug, Clone)]
pub struct DefinitionCheck {
    /// Check key (unique per definition version).
    pub check_key: String,
    /// Ordering hint for reports.
    pub ordinal: i32,
    /// Typed evaluator kind.
    pub kind: CheckKind,
    /// HARD/SOFT.
    pub level: CheckLevel,
    /// Evaluator params.
    pub params: serde_json::Value,
    /// Whether evidence must bind before commit.
    pub evidence_required: bool,
    /// Whether the gate may waive a FAIL under the exception policy.
    pub waivable: bool,
}

/// `close_runs` row.
#[derive(Debug, Clone)]
pub struct CloseRun {
    /// Primary key.
    pub run_id: Uuid,
    /// Tenant scope.
    pub entity_id: Uuid,
    /// Book scope.
    pub book_id: Uuid,
    /// Period the run closes.
    pub fiscal_period_id: Uuid,
    /// Definition + pinned version.
    pub definition_id: Uuid,
    /// Pinned definition version.
    pub definition_version: i32,
    /// Lifecycle.
    pub status: RunStatus,
    /// Commit snapshot (set at CLOSED commit).
    pub commit_snapshot_id: Option<Uuid>,
    /// Write-once stamps.
    pub committed_command_id: Option<Uuid>,
    /// Reopen stamps.
    pub reopened_command_id: Option<Uuid>,
    /// Reopen reason (recorded verbatim).
    pub reopen_reason: Option<String>,
    /// Optimistic-concurrency counter.
    pub row_version: i64,
}

/// `close_readiness_snapshots` row.
#[derive(Debug, Clone)]
pub struct ReadinessSnapshot {
    /// Primary key.
    pub snapshot_id: Uuid,
    /// Owning run.
    pub run_id: Uuid,
    /// Definition version evaluated.
    pub definition_version: i32,
    /// `book_heads.head` at evaluation — the book-level source version.
    pub book_head: i64,
    /// Whether the snapshot was written inside the commit gate.
    pub for_commit: bool,
    /// Evaluator principal.
    pub evaluator_kind: String,
    /// Evaluator principal id.
    pub evaluator_id: Uuid,
    /// Command that wrote it.
    pub command_id: Uuid,
    /// Evaluation timestamp (RFC3339 when rendered).
    pub evaluated_at: String,
}

/// `close_readiness_results` row + the derived effective verdict.
#[derive(Debug, Clone)]
pub struct ReadinessResult {
    /// Check key.
    pub check_key: String,
    /// HARD/SOFT.
    pub level: CheckLevel,
    /// Typed evaluator kind.
    pub kind: CheckKind,
    /// Stored verdict.
    pub verdict: Verdict,
    /// Stored source-version token (data-derived JSON).
    pub source_version: serde_json::Value,
    /// Evaluator detail blob.
    pub detail: serde_json::Value,
}

// ---------------------------------------------------------------------------
// Specs — caller-facing command inputs (serde-free; service renders them)
// ---------------------------------------------------------------------------

/// One check declared in a create/revise spec.
#[derive(Debug, Clone)]
pub struct CheckSpec {
    /// Unique key within the version.
    pub check_key: String,
    /// Typed evaluator kind.
    pub kind: CheckKind,
    /// HARD/SOFT.
    pub level: CheckLevel,
    /// Evaluator params (kind-specific).
    pub params: serde_json::Value,
    /// Evidence must bind before commit.
    pub evidence_required: bool,
    /// FAIL may be waived under the exception policy.
    pub waivable: bool,
}

/// `close.definition.create` input.
#[derive(Debug, Clone)]
pub struct DefinitionCreateSpec {
    /// Caller code (unique per entity+book).
    pub code: String,
    /// Display name.
    pub name: String,
    /// Accountable owner label.
    pub owner: String,
    /// Signoff quorum.
    pub required_signoffs: i32,
    /// Exception policy blob.
    pub exception_policy: serde_json::Value,
    /// The check set (version 1).
    pub checks: Vec<CheckSpec>,
    /// Create directly ACTIVE (`false` = DRAFT).
    pub activate: bool,
}

/// `close.definition.revise` input — a full replacement check set
/// under `version + 1`.
#[derive(Debug, Clone)]
pub struct DefinitionReviseSpec {
    /// The definition row.
    pub definition_id: Uuid,
    /// Expected `row_version`.
    pub expected_version: i64,
    /// Replacement check set.
    pub checks: Vec<CheckSpec>,
    /// Optional field updates.
    pub name: Option<String>,
    /// Optional field updates.
    pub owner: Option<String>,
    /// Optional field updates.
    pub required_signoffs: Option<i32>,
    /// Optional field updates.
    pub exception_policy: Option<serde_json::Value>,
}

/// The live evaluation of one check — produced by `checks::evaluate`,
/// stored as a `close_readiness_results` row.
#[derive(Debug, Clone)]
pub struct CheckOutcome {
    /// Check key.
    pub check_key: String,
    /// Typed evaluator kind.
    pub kind: CheckKind,
    /// HARD/SOFT.
    pub level: CheckLevel,
    /// Verdict (never `Waived` — the gate writes that at commit).
    pub verdict: Verdict,
    /// The data-derived source-version token (deterministic JSON).
    pub source_version: serde_json::Value,
    /// Evaluator detail blob (evidence for the verdict).
    pub detail: serde_json::Value,
}
