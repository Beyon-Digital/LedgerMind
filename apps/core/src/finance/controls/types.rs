//! Row mirrors and typed vocabulary for `finance::controls`.
//!
//! No serde derives — the module hand-encodes its command payloads and
//! read views through `serde_json::json!` (the container suite exercises
//! the module over `#[path]`-include without a serde dependency).

use chrono::{DateTime, NaiveDate, Utc};
use serde_json::Value;
use uuid::Uuid;

/// Command-type constants (contract_version = 1).
pub mod command {
    /// Seed the §15.1 built-in control set (idempotent upsert).
    pub const SEED: &str = "controls.seed";
    /// Register/re-version one control definition + threshold revision.
    pub const DEFINITIONS_REGISTER: &str = "controls.definitions.register";
    /// Evaluate one control (or every enabled control) at a cutoff.
    pub const EVALUATE: &str = "controls.evaluate";
    /// Record a human acknowledgement on a finding — never a repair.
    pub const ALERTS_ACKNOWLEDGE: &str = "controls.alerts.acknowledge";
}

/// The contract version every X01 command declares.
pub const CONTRACT_V1: u32 = 1;

/// The WorkItem `item_type` control findings materialize as.
pub const WORK_ITEM_TYPE: &str = "CONTROL_FINDING";

/// Dedupe prefix for lane-owned alert keys (`dead-letter:<id>` keys stay
/// shared with P10's projector — see `FindingDedupe`).
pub const CTRL_PREFIX: &str = "ctrl:";

/// The eight typed source queries a control may bind to (§15.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlSource {
    ConnectorFreshness,
    UnmatchedResidual,
    OverdueWork,
    MissingEvidence,
    DuplicateRisk,
    FailedExecution,
    PeriodBlocker,
    ProjectionParity,
}

impl ControlSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::ConnectorFreshness => "CONNECTOR_FRESHNESS",
            Self::UnmatchedResidual => "UNMATCHED_RESIDUAL",
            Self::OverdueWork => "OVERDUE_WORK",
            Self::MissingEvidence => "MISSING_EVIDENCE",
            Self::DuplicateRisk => "DUPLICATE_RISK",
            Self::FailedExecution => "FAILED_EXECUTION",
            Self::PeriodBlocker => "PERIOD_BLOCKER",
            Self::ProjectionParity => "PROJECTION_PARITY",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "CONNECTOR_FRESHNESS" => Some(Self::ConnectorFreshness),
            "UNMATCHED_RESIDUAL" => Some(Self::UnmatchedResidual),
            "OVERDUE_WORK" => Some(Self::OverdueWork),
            "MISSING_EVIDENCE" => Some(Self::MissingEvidence),
            "DUPLICATE_RISK" => Some(Self::DuplicateRisk),
            "FAILED_EXECUTION" => Some(Self::FailedExecution),
            "PERIOD_BLOCKER" => Some(Self::PeriodBlocker),
            "PROJECTION_PARITY" => Some(Self::ProjectionParity),
            _ => None,
        }
    }

    /// Every typed source — the registry can offer the full set.
    pub fn all() -> [Self; 8] {
        [
            Self::ConnectorFreshness,
            Self::UnmatchedResidual,
            Self::OverdueWork,
            Self::MissingEvidence,
            Self::DuplicateRisk,
            Self::FailedExecution,
            Self::PeriodBlocker,
            Self::ProjectionParity,
        ]
    }
}

/// Alert severities — map onto WorkItem priorities.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Info,
    Warn,
    Critical,
}

impl Severity {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Info => "INFO",
            Self::Warn => "WARN",
            Self::Critical => "CRITICAL",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_uppercase().as_str() {
            "INFO" => Some(Self::Info),
            "WARN" => Some(Self::Warn),
            "CRITICAL" => Some(Self::Critical),
            _ => None,
        }
    }

    /// WorkItem priority (higher = more urgent in the queue ordering).
    pub fn priority(&self) -> i32 {
        match self {
            Self::Critical => 90,
            Self::Warn => 60,
            Self::Info => 30,
        }
    }
}

/// Evaluation verdicts — `UNAVAILABLE` is never a clean bill: it means
/// the control could not attest either way (missing/stale source).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Clean,
    Firing,
    Unavailable,
}

impl Verdict {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Clean => "CLEAN",
            Self::Firing => "FIRING",
            Self::Unavailable => "UNAVAILABLE",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_uppercase().as_str() {
            "CLEAN" => Some(Self::Clean),
            "FIRING" => Some(Self::Firing),
            "UNAVAILABLE" => Some(Self::Unavailable),
            _ => None,
        }
    }
}

/// Finding lifecycle — `RESOLVED` is reachable ONLY through an
/// evaluation that finds the source clean (§15.1 ack ≠ repair).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FindingState {
    Open,
    Acked,
    Resolved,
}

impl FindingState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Open => "OPEN",
            Self::Acked => "ACKED",
            Self::Resolved => "RESOLVED",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_uppercase().as_str() {
            "OPEN" => Some(Self::Open),
            "ACKED" => Some(Self::Acked),
            "RESOLVED" => Some(Self::Resolved),
            _ => None,
        }
    }
}

/// `control_definitions` row.
#[derive(Debug, Clone)]
pub struct DefinitionRow {
    pub control_id: Uuid,
    pub entity_id: Uuid,
    pub control_key: String,
    pub name: String,
    pub source_kind: ControlSource,
    pub severity: Severity,
    pub owner: String,
    pub queue: String,
    pub enabled: bool,
    pub required: bool,
    pub description: String,
    pub version: i32,
    pub created_at: DateTime<Utc>,
}

/// `control_threshold_policies` row.
#[derive(Debug, Clone)]
pub struct PolicyRow {
    pub policy_id: Uuid,
    pub control_id: Uuid,
    pub revision: i32,
    pub effective_from: NaiveDate,
    pub effective_to: Option<NaiveDate>,
    pub params: Value,
}

/// `control_evaluations` row (append-only).
#[derive(Debug, Clone)]
pub struct EvaluationRow {
    pub evaluation_id: Uuid,
    pub control_id: Uuid,
    pub policy_id: Option<Uuid>,
    pub policy_revision: Option<i32>,
    pub control_version: i32,
    pub evaluated_at: DateTime<Utc>,
    pub verdict: Verdict,
    pub reason_code: Option<String>,
    pub source_watermark: Option<DateTime<Utc>>,
    pub source_lag_secs: Option<i64>,
    pub subject_count: i32,
    pub open_findings: i32,
    pub resolved_findings: i32,
    pub inputs: Value,
}

/// `control_findings` row.
#[derive(Debug, Clone)]
pub struct FindingRow {
    pub finding_id: Uuid,
    pub entity_id: Uuid,
    pub control_id: Uuid,
    pub dedupe_key: String,
    pub subject_kind: String,
    pub subject_id: String,
    pub state: FindingState,
    pub finding_version: i64,
    pub metric: Value,
    pub work_item_id: Option<Uuid>,
    pub first_evaluation_id: Uuid,
    pub last_evaluation_id: Uuid,
    pub opened_at: DateTime<Utc>,
    pub acked_by: Option<String>,
    pub acked_at: Option<DateTime<Utc>>,
    pub ack_note: Option<String>,
    pub resolved_at: Option<DateTime<Utc>>,
    pub resolved_evaluation_id: Option<Uuid>,
}

/// One anomaly observed by a source query at the cutoff — the unit the
/// engine turns into (or refreshes) a finding + WorkItem.
#[derive(Debug, Clone)]
pub struct AnomalySubject {
    /// The work-item/finding dedupe key — `ctrl:<control>:<subject>` for
    /// lane alerts, `dead-letter:<id>` for the shared P10 surface.
    pub dedupe_key: String,
    /// The domain source the work item binds to (source_kind/source_id).
    pub subject_kind: String,
    pub subject_id: String,
    /// A domain-driven version basis (e.g. duplicate-group size); None
    /// means the finder's own versioning drives reopens.
    pub work_item_version: Option<i64>,
    /// The per-subject metric recorded on the finding + work item — the
    /// "observed vs threshold" explanation.
    pub metric: Value,
    /// Reason code surfaced on the work item (`CONNECTOR_STALE`, …).
    pub reason_code: &'static str,
    /// `title_key` for the materialized work item.
    pub title_key: String,
    /// Optional due date carried onto the work item.
    pub due_at: Option<DateTime<Utc>>,
}

/// What a source query returns: the freshness watermark over the whole
/// source (unfiltered), the threshold-passing subjects, and observed
/// stats explaining the verdict.
#[derive(Debug)]
pub struct SourceObservation {
    /// Newest activity timestamp in the source, `None` when the source is
    /// empty (fresh-by-vacuity — an empty source may be CLEAN).
    pub watermark: Option<DateTime<Utc>>,
    pub subjects: Vec<AnomalySubject>,
    pub stats: Value,
}

// ---------------------------------------------------------------------------
// Command inputs + read views (service API types).
// ---------------------------------------------------------------------------

/// `controls.definitions.register` spec (deserialized from the payload —
/// a typed input, never a JSON pass-through).
#[derive(Debug, Clone)]
pub struct RegisterSpec {
    pub control_key: String,
    pub name: String,
    pub source_kind: ControlSource,
    pub severity: Severity,
    pub owner: String,
    pub queue: Option<String>,
    pub required: bool,
    pub enabled: bool,
    pub description: String,
    pub policy: PolicyInput,
}

/// One threshold revision input on a register call.
#[derive(Debug, Clone)]
pub struct PolicyInput {
    pub effective_from: NaiveDate,
    pub params: Value,
}

/// `controls.evaluate` spec.
#[derive(Debug, Clone)]
pub struct EvaluateSpec {
    /// `None` → evaluate every enabled definition for the entity.
    pub control_key: Option<String>,
    /// `None` → now() inside the evaluation transaction.
    pub evaluated_at: Option<DateTime<Utc>>,
}

/// `controls.alerts.acknowledge` spec.
#[derive(Debug, Clone)]
pub struct AcknowledgeSpec {
    pub finding_id: Uuid,
    pub note: Option<String>,
    /// Snooze window applied to the linked work item.
    pub snooze_secs: i64,
}

/// `list_findings` filter.
#[derive(Debug, Clone)]
pub struct FindingQuery {
    pub state: Option<FindingState>,
    pub control_key: Option<String>,
    pub limit: i64,
}

/// Definition + current policy joined view (`list_definitions`).
#[derive(Debug, Clone)]
pub struct DefinitionView {
    pub control_id: Uuid,
    pub control_key: String,
    pub name: String,
    pub source_kind: String,
    pub severity: String,
    pub owner: String,
    pub queue: String,
    pub enabled: bool,
    pub required: bool,
    pub description: String,
    pub version: i32,
    /// The newest policy revision registered (0 when unconfigured).
    pub policy_revision: i32,
    pub policy_effective_from: Option<NaiveDate>, // best-effort: latest revision
    pub policy_params: Option<Value>,
}

/// One control's health line (`health`).
#[derive(Debug, Clone)]
pub struct ControlHealthView {
    pub control_key: String,
    pub name: String,
    pub severity: String,
    pub enabled: bool,
    pub version: i32,
    pub last_verdict: Option<String>,
    pub last_reason_code: Option<String>,
    pub last_evaluated_at: Option<DateTime<Utc>>,
    pub source_watermark: Option<DateTime<Utc>>,
    pub source_lag_secs: Option<i64>,
    pub open_findings: i64,
    pub acked_findings: i64,
}

/// The entity's controls health report (`health`).
#[derive(Debug, Clone)]
pub struct ControlHealth {
    pub generated_at: DateTime<Utc>,
    pub controls: Vec<ControlHealthView>,
}

/// `list_evaluations` row.
#[derive(Debug, Clone)]
pub struct EvaluationView {
    pub evaluation_id: Uuid,
    pub control_key: String,
    pub verdict: String,
    pub reason_code: Option<String>,
    pub policy_revision: Option<i32>,
    pub control_version: i32,
    pub evaluated_at: DateTime<Utc>,
    pub source_watermark: Option<DateTime<Utc>>,
    pub source_lag_secs: Option<i64>,
    pub subject_count: i32,
    pub open_findings: i32,
    pub resolved_findings: i32,
    pub inputs: Value,
}

/// `list_findings`/`get_finding` row.
#[derive(Debug, Clone)]
pub struct FindingView {
    pub finding_id: Uuid,
    pub control_key: String,
    pub dedupe_key: String,
    pub subject_kind: String,
    pub subject_id: String,
    pub state: String,
    pub finding_version: i64,
    pub metric: Value,
    pub work_item_id: Option<Uuid>,
    pub opened_at: DateTime<Utc>,
    pub acked_by: Option<String>,
    pub acked_at: Option<DateTime<Utc>>,
    pub ack_note: Option<String>,
    pub resolved_at: Option<DateTime<Utc>>,
}
