//! Shared types for the migration operator (handoff §18).
//!
//! `MigrationOperation` is the per-tenant migration ledger row —
//! modelled on P03's `provisioning_operations` (durable state +
//! `completed_steps` + explicit version) extended with the backfill
//! checkpoint counters and the approval-binding hooks §18 requires.
//! Serde-free like the other finance lanes: rows decode by hand.

use uuid::Uuid;

use crate::finance::authorization::types::ResolvedExecutionContext;
use crate::finance::commands::error::CommandError;

/// One legacy `events` row as the backfill scans it — `id` is the
/// BIGSERIAL commit order (the cursor column), `event_id` the stable uuid.
#[derive(Debug, Clone)]
pub struct SourceEventRow {
    pub id: i64,
    pub event_id: Uuid,
    pub aggregate_type: String,
    pub aggregate_id: Uuid,
    pub version: i32,
    pub event_type: String,
    pub data: serde_json::Value,
    pub metadata: serde_json::Value,
    pub created_at: Option<chrono::DateTime<chrono::Utc>>,
}

/// Lifecycle of a `migration_operations` row.
///
/// ```text
/// PLANNED → EXPANDED → BACKFILLING → BACKFILLED → VERIFIED → ACTIVATED
///   any of EXPANDED…VERIFIED → FAILED (resume_state recorded)
///   any of PLANNED…VERIFIED/FAILED → ROLLED_BACK (terminal, pre-activation)
/// ```
///
/// `VERIFIED` is the only state activation accepts: the capability flip is
/// gated on a PASS parity report, never on "probably done".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OperationState {
    Planned,
    Expanded,
    Backfilling,
    Backfilled,
    Verified,
    Activated,
    Failed,
    RolledBack,
}

impl OperationState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Planned => "PLANNED",
            Self::Expanded => "EXPANDED",
            Self::Backfilling => "BACKFILLING",
            Self::Backfilled => "BACKFILLED",
            Self::Verified => "VERIFIED",
            Self::Activated => "ACTIVATED",
            Self::Failed => "FAILED",
            Self::RolledBack => "ROLLED_BACK",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "PLANNED" => Some(Self::Planned),
            "EXPANDED" => Some(Self::Expanded),
            "BACKFILLING" => Some(Self::Backfilling),
            "BACKFILLED" => Some(Self::Backfilled),
            "VERIFIED" => Some(Self::Verified),
            "ACTIVATED" => Some(Self::Activated),
            "FAILED" => Some(Self::Failed),
            "ROLLED_BACK" => Some(Self::RolledBack),
            _ => None,
        }
    }
}

/// What the classifier decided for one retained event — persisted on
/// `migration_event_map.disposition` (§18.2 stable mappings).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Disposition {
    /// Book projection written — `journal_id` set.
    Mapped,
    /// Already-accounted fact needing no book rows (e.g. `ACCOUNT_UPSERT`
    /// whose effect already lives in `chart_of_accounts`).
    Accounted,
    /// Unknown legacy event type — preserved verbatim, explicitly
    /// classified, never silently dropped.
    Unsupported,
    /// Mappable type but the original data is missing or malformed —
    /// NEVER fabricated; surfaced as a work item for a human.
    NeedsReview,
}

impl Disposition {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Mapped => "MAPPED",
            Self::Accounted => "ACCOUNTED",
            Self::Unsupported => "UNSUPPORTED",
            Self::NeedsReview => "NEEDS_REVIEW",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "MAPPED" => Some(Self::Mapped),
            "ACCOUNTED" => Some(Self::Accounted),
            "UNSUPPORTED" => Some(Self::Unsupported),
            "NEEDS_REVIEW" => Some(Self::NeedsReview),
            _ => None,
        }
    }
}

/// The `migration_operations` row — one per (entity, kind, migration_key).
#[derive(Debug, Clone)]
pub struct MigrationOperation {
    pub operation_id: Uuid,
    pub entity_id: Uuid,
    pub kind: String,
    pub migration_key: String,
    pub state: OperationState,
    /// Where `mark_failed` came from — the state `resume` restores.
    pub resume_state: Option<OperationState>,
    pub completed_steps: Vec<String>,
    pub book_id: Option<Uuid>,
    pub batch_size: i32,
    /// The `events.id` watermark declared at plan time — verify compares
    /// work against it while the sweeps keep draining post-watermark rows.
    pub source_high_water: i64,
    /// SHA-256 fingerprint of the retained source stream at plan time.
    pub plan_source_digest: Option<String>,
    /// Commit-order cursor: every `events.id <= source_cursor` is
    /// durably classified in `migration_event_map`.
    pub source_cursor: i64,
    pub batches_completed: i64,
    /// Driver epoch — `resume` bumps it so dead-lettered batch dedupe
    /// keys never collide with the fresh chain.
    pub driver_epoch: i64,
    pub processed_count: i64,
    pub mapped_count: i64,
    pub accounted_count: i64,
    pub unsupported_count: i64,
    pub needs_review_count: i64,
    pub latest_parity_report_id: Option<Uuid>,
    pub latest_parity_state: Option<String>,
    pub replay_principal_id: Option<Uuid>,
    pub activated_command_id: Option<Uuid>,
    pub failure_code: Option<String>,
    pub failure_reason: Option<String>,
    pub activated_at: Option<chrono::DateTime<chrono::Utc>>,
    pub created_at: Option<chrono::DateTime<chrono::Utc>>,
    pub updated_at: Option<chrono::DateTime<chrono::Utc>>,
    pub version: i64,
}

/// One `migration_event_map` row — the durable per-event classification
/// written atomically with the projection it explains.
#[derive(Debug, Clone)]
pub struct EventMapRow {
    pub source_event_id: Uuid,
    pub operation_id: Uuid,
    pub disposition: Disposition,
    pub journal_id: Option<Uuid>,
    pub detail: serde_json::Value,
    pub mapped_at: Option<chrono::DateTime<chrono::Utc>>,
}

/// One `migration_parity_reports` row — the gated parity evidence.
#[derive(Debug, Clone)]
pub struct ParityReport {
    pub report_id: Uuid,
    pub operation_id: Uuid,
    pub seq: i64,
    /// "PASS" or "FAIL".
    pub state: String,
    pub source_high_water: i64,
    /// [{check, state, detail}] — every gate evaluated, pass or fail.
    pub checks: serde_json::Value,
    pub source_digest: String,
    pub projection_digest: String,
    pub evidence_id: Option<Uuid>,
    pub command_id: Uuid,
    pub created_at: Option<chrono::DateTime<chrono::Utc>>,
}

/// Open-operation input.
#[derive(Debug, Clone)]
pub struct NewMigrationOperation {
    pub migration_key: String,
    pub batch_size: i32,
}

/// A resolved replay context plus the operation it is bound to — the
/// object batch commands assert against. `inner` carries ZERO
/// capabilities (replay membership grants none) and `RequestChannel::Worker`.
#[derive(Debug, Clone)]
pub struct ReplayContext {
    pub inner: ResolvedExecutionContext,
    pub operation: MigrationOperation,
}

/// Result of claiming + executing one backfill job inside the driver.
pub struct BatchRun {
    pub job_id: Uuid,
    pub succeeded: bool,
    /// Set on SUCCEEDED completions.
    pub outcome_json: Option<serde_json::Value>,
    pub error: Option<CommandError>,
}
