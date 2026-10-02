//! Row/value types for the P08 jobs substrate (handoff §7).
//!
//! Every queue row carries the same lease triple — `lease_owner`,
//! `lease_expiry`, `fencing` — and the same claim/finalize vocabulary, so
//! the four tables share semantics even though their lifecycles differ.

use chrono::{DateTime, Utc};
use uuid::Uuid;

// ---------------------------------------------------------------------------
// Bounds (§7.2 "bounded … sizes")
// ---------------------------------------------------------------------------

pub const MAX_NAME_LEN: usize = 64;
pub const MAX_KEY_LEN: usize = 200;
pub const MAX_OWNER_LEN: usize = 128;
pub const MAX_REASON_LEN: usize = 512;
pub const MAX_JSON_BYTES: usize = 32 * 1024;
pub const MAX_CLAIM_BATCH: i64 = 64;
pub const MAX_ATTEMPTS_CAP: i32 = 32;
pub const MAX_LEASE_MS: i64 = 15 * 60 * 1000;
pub const MAX_CORRELATION_LEN: usize = 128;

/// Retry backoff base/cap; the actual delay is `base * 2^(attempts-1)`
/// capped at `cap`, plus a deterministic per-row jitter (digest-derived —
/// no RNG, reproducible).
pub const RETRY_BACKOFF_BASE_MS: i64 = 250;
pub const RETRY_BACKOFF_CAP_MS: i64 = 60_000;

// ---------------------------------------------------------------------------
// States
// ---------------------------------------------------------------------------

/// `job_state` — QUEUED → LEASED → (SUCCEEDED | DEAD | CANCELLED). A
/// retryable failure returns to QUEUED with `due_at` pushed out; LEASED rows
/// whose `lease_expiry` passed are re-eligible (the fencing bump on reclaim
/// blocks the old owner).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobState {
    Queued,
    Leased,
    Succeeded,
    Dead,
    Cancelled,
}

impl JobState {
    pub fn as_str(&self) -> &'static str {
        match self {
            JobState::Queued => "QUEUED",
            JobState::Leased => "LEASED",
            JobState::Succeeded => "SUCCEEDED",
            JobState::Dead => "DEAD",
            JobState::Cancelled => "CANCELLED",
        }
    }

    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            JobState::Succeeded | JobState::Dead | JobState::Cancelled
        )
    }

    pub(crate) fn parse(s: &str) -> Option<Self> {
        match s {
            "QUEUED" => Some(JobState::Queued),
            "LEASED" => Some(JobState::Leased),
            "SUCCEEDED" => Some(JobState::Succeeded),
            "DEAD" => Some(JobState::Dead),
            "CANCELLED" => Some(JobState::Cancelled),
            _ => None,
        }
    }
}

/// `delivery_state` — PENDING → CLAIMED → (DELIVERED | DEAD). Retryable
/// failure returns to PENDING; expired CLAIMED leases are re-eligible.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeliveryState {
    Pending,
    Claimed,
    Delivered,
    Dead,
}

impl DeliveryState {
    pub fn as_str(&self) -> &'static str {
        match self {
            DeliveryState::Pending => "PENDING",
            DeliveryState::Claimed => "CLAIMED",
            DeliveryState::Delivered => "DELIVERED",
            DeliveryState::Dead => "DEAD",
        }
    }

    pub fn is_terminal(&self) -> bool {
        matches!(self, DeliveryState::Delivered | DeliveryState::Dead)
    }

    pub(crate) fn parse(s: &str) -> Option<Self> {
        match s {
            "PENDING" => Some(DeliveryState::Pending),
            "CLAIMED" => Some(DeliveryState::Claimed),
            "DELIVERED" => Some(DeliveryState::Delivered),
            "DEAD" => Some(DeliveryState::Dead),
            _ => None,
        }
    }
}

/// `inbox_state` — RECEIVED → PROCESSING → (PROCESSED | DEAD); REJECTED is
/// the permanent refusal of a verified-but-unacceptable message (distinct
//  from DEAD, which is failure-after-attempts).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InboxState {
    Received,
    Processing,
    Processed,
    Rejected,
    Dead,
}

impl InboxState {
    pub fn as_str(&self) -> &'static str {
        match self {
            InboxState::Received => "RECEIVED",
            InboxState::Processing => "PROCESSING",
            InboxState::Processed => "PROCESSED",
            InboxState::Rejected => "REJECTED",
            InboxState::Dead => "DEAD",
        }
    }

    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            InboxState::Processed | InboxState::Rejected | InboxState::Dead
        )
    }

    pub(crate) fn parse(s: &str) -> Option<Self> {
        match s {
            "RECEIVED" => Some(InboxState::Received),
            "PROCESSING" => Some(InboxState::Processing),
            "PROCESSED" => Some(InboxState::Processed),
            "REJECTED" => Some(InboxState::Rejected),
            "DEAD" => Some(InboxState::Dead),
            _ => None,
        }
    }
}

/// `effect_state` — the §7.3 chain: PREPARED → APPROVED → CLAIMED →
/// SUBMITTED → (CONFIRMED | FAILED | OUTCOME_UNKNOWN), plus CANCELLED.
/// OUTCOME_UNKNOWN is a parked, non-claimable state — only `reconcile`
/// resolves it (never a blind retry).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffectState {
    Prepared,
    Approved,
    Claimed,
    Submitted,
    Confirmed,
    Failed,
    OutcomeUnknown,
    Cancelled,
}

impl EffectState {
    pub fn as_str(&self) -> &'static str {
        match self {
            EffectState::Prepared => "PREPARED",
            EffectState::Approved => "APPROVED",
            EffectState::Claimed => "CLAIMED",
            EffectState::Submitted => "SUBMITTED",
            EffectState::Confirmed => "CONFIRMED",
            EffectState::Failed => "FAILED",
            EffectState::OutcomeUnknown => "OUTCOME_UNKNOWN",
            EffectState::Cancelled => "CANCELLED",
        }
    }

    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            EffectState::Confirmed | EffectState::Failed | EffectState::Cancelled
        )
    }

    pub(crate) fn parse(s: &str) -> Option<Self> {
        match s {
            "PREPARED" => Some(EffectState::Prepared),
            "APPROVED" => Some(EffectState::Approved),
            "CLAIMED" => Some(EffectState::Claimed),
            "SUBMITTED" => Some(EffectState::Submitted),
            "CONFIRMED" => Some(EffectState::Confirmed),
            "FAILED" => Some(EffectState::Failed),
            "OUTCOME_UNKNOWN" => Some(EffectState::OutcomeUnknown),
            "CANCELLED" => Some(EffectState::Cancelled),
            _ => None,
        }
    }
}

/// `dead_letters.source_kind` — which queue produced the entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeadLetterSource {
    Job,
    Delivery,
    Inbox,
    Effect,
}

impl DeadLetterSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            DeadLetterSource::Job => "JOB",
            DeadLetterSource::Delivery => "DELIVERY",
            DeadLetterSource::Inbox => "INBOX",
            DeadLetterSource::Effect => "EFFECT",
        }
    }
}

/// Failure classification a handler/adapter reports (§7.2): permanent
/// failures dead-letter immediately; retryable ones come back with capped
/// backoff until `max_attempts` exhausts (also a dead-letter).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureClass {
    /// Transient: claim again after `due_at` backoff.
    Retryable,
    /// Poison/permanent: never retry — dead-letter with safe detail.
    Permanent,
}

#[derive(Debug, Clone)]
pub struct Failure {
    pub class: FailureClass,
    /// Locked-vocabulary error code (e.g. `DEPENDENCY_UNAVAILABLE`).
    pub code: String,
    /// Safe reason token — never provider internals or secrets.
    pub reason: String,
}

// ---------------------------------------------------------------------------
// Lease + claim
// ---------------------------------------------------------------------------

/// The ownership triple a claim granted: every write the worker makes
/// against the row must carry `owner` + `fencing` — a reclaimed row's
/// fencing has moved, so an expired worker's update affects zero rows and
/// surfaces `lease_lost`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lease {
    pub owner: String,
    pub fencing: i64,
    pub lease_ms: i64,
}

/// Claim parameters shared by all four queues.
#[derive(Debug, Clone)]
pub struct ClaimSpec {
    /// Worker identity recorded on the lease (≤128 chars).
    pub worker: String,
    /// Bounded page size (≤ [`MAX_CLAIM_BATCH`]).
    pub limit: i64,
    /// Lease duration in ms (≤ [`MAX_LEASE_MS`]). `0` produces an already-
    /// expired lease — the deterministic crash-reclaim probe tests use.
    pub lease_ms: i64,
    /// Per-queue (per-tenant) in-flight cap: total live leases held by ALL
    /// workers on this queue must stay below it — the per-tenant fairness
    /// bound §7.2 requires so one tenant's burst cannot starve the pool.
    pub max_inflight: i64,
}

// ---------------------------------------------------------------------------
// Rows
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct OutboxEventRow {
    pub event_id: Uuid,
    pub event_key: String,
    pub event_type: String,
    pub contract_version: i32,
    pub command_id: Option<Uuid>,
    pub effect_id: Option<Uuid>,
    pub entity_id: Uuid,
    pub aggregate_kind: Option<String>,
    pub aggregate_id: Option<Uuid>,
    pub aggregate_version: Option<i64>,
    pub payload: serde_json::Value,
    pub payload_ref: Option<String>,
    pub payload_digest: String,
    pub occurred_at: Option<DateTime<Utc>>,
    pub available_at: Option<DateTime<Utc>>,
}

/// A delivery joined to its event — the unit workers drain.
#[derive(Debug, Clone)]
pub struct DeliveryRow {
    pub delivery_id: Uuid,
    pub event_id: Uuid,
    pub channel: String,
    pub state: DeliveryState,
    pub due_at: Option<DateTime<Utc>>,
    pub lease_owner: Option<String>,
    pub lease_expiry: Option<DateTime<Utc>>,
    pub fencing: i64,
    pub attempts: i32,
    pub max_attempts: i32,
    pub last_error_code: Option<String>,
    pub last_error_reason: Option<String>,
    pub delivered_at: Option<DateTime<Utc>>,
    pub delivery_proof: Option<serde_json::Value>,
    pub event: OutboxEventRow,
}

impl DeliveryRow {
    /// The lease tokens a worker finalizes with.
    pub fn lease(&self, lease_ms: i64) -> Lease {
        Lease {
            owner: self.lease_owner.clone().unwrap_or_default(),
            fencing: self.fencing,
            lease_ms,
        }
    }
}

#[derive(Debug, Clone)]
pub struct JobRow {
    pub job_id: Uuid,
    pub dedupe_key: String,
    pub handler: String,
    pub handler_version: i32,
    pub input: serde_json::Value,
    pub input_digest: String,
    pub entity_id: Uuid,
    pub book_id: Option<Uuid>,
    pub command_id: Option<Uuid>,
    pub effect_id: Option<Uuid>,
    pub correlation_id: Option<String>,
    pub causation_id: Option<String>,
    pub due_at: Option<DateTime<Utc>>,
    pub state: JobState,
    pub attempts: i32,
    pub max_attempts: i32,
    pub lease_owner: Option<String>,
    pub lease_expiry: Option<DateTime<Utc>>,
    pub fencing: i64,
    pub cancel_requested: bool,
    pub last_error_code: Option<String>,
    pub last_error_reason: Option<String>,
    pub result: Option<serde_json::Value>,
    pub completed_at: Option<DateTime<Utc>>,
}

impl JobRow {
    pub fn lease(&self, lease_ms: i64) -> Lease {
        Lease {
            owner: self.lease_owner.clone().unwrap_or_default(),
            fencing: self.fencing,
            lease_ms,
        }
    }
}

#[derive(Debug, Clone)]
pub struct InboxRow {
    pub message_id: Uuid,
    pub connector_id: String,
    pub external_event_id: String,
    pub received_at: Option<DateTime<Utc>>,
    pub envelope_hash: String,
    pub payload: Option<serde_json::Value>,
    pub payload_ref: Option<String>,
    pub state: InboxState,
    pub handler: Option<String>,
    pub entity_id: Option<Uuid>,
    pub due_at: Option<DateTime<Utc>>,
    pub lease_owner: Option<String>,
    pub lease_expiry: Option<DateTime<Utc>>,
    pub fencing: i64,
    pub attempts: i32,
    pub max_attempts: i32,
    pub last_error_code: Option<String>,
    pub last_error_reason: Option<String>,
    pub receipt: Option<serde_json::Value>,
    pub processed_at: Option<DateTime<Utc>>,
    pub correlation_id: Option<String>,
}

impl InboxRow {
    pub fn lease(&self, lease_ms: i64) -> Lease {
        Lease {
            owner: self.lease_owner.clone().unwrap_or_default(),
            fencing: self.fencing,
            lease_ms,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ExternalEffectRow {
    pub effect_id: Uuid,
    pub execution_key: String,
    pub connector: String,
    pub operation: String,
    pub contract_version: i32,
    pub entity_id: Uuid,
    pub command_id: Option<Uuid>,
    pub command_effect_id: Option<Uuid>,
    pub destination_digest: String,
    pub payload_digest: String,
    pub destination: Option<serde_json::Value>,
    pub payload: Option<serde_json::Value>,
    pub provider_idempotency_key: String,
    pub provider_ref: Option<String>,
    pub state: EffectState,
    pub idempotent: bool,
    pub attempts: i32,
    pub max_attempts: i32,
    pub due_at: Option<DateTime<Utc>>,
    pub lease_owner: Option<String>,
    pub lease_expiry: Option<DateTime<Utc>>,
    pub fencing: i64,
    pub cancellation_requested: bool,
    pub cancellation_ref: Option<String>,
    pub approval_ref: Option<String>,
    pub last_attempt_at: Option<DateTime<Utc>>,
    pub last_checked_at: Option<DateTime<Utc>>,
    pub response_evidence: Option<serde_json::Value>,
    pub last_error_code: Option<String>,
    pub last_error_reason: Option<String>,
    pub reconciliation: Option<String>,
    pub completed_at: Option<DateTime<Utc>>,
}

impl ExternalEffectRow {
    pub fn lease(&self, lease_ms: i64) -> Lease {
        Lease {
            owner: self.lease_owner.clone().unwrap_or_default(),
            fencing: self.fencing,
            lease_ms,
        }
    }
}

#[derive(Debug, Clone)]
pub struct DeadLetterRow {
    pub dead_letter_id: Uuid,
    pub dedupe_key: String,
    pub source_kind: DeadLetterSource,
    pub source_id: Uuid,
    pub reason_code: String,
    pub safe_detail: serde_json::Value,
    pub action_hints: Vec<String>,
    pub entity_id: Option<Uuid>,
    pub recorded_at: Option<DateTime<Utc>>,
    pub resolved_at: Option<DateTime<Utc>>,
    pub resolution: Option<String>,
}

// ---------------------------------------------------------------------------
// Outcomes
// ---------------------------------------------------------------------------

/// What a fail/finalize call resolved the row to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FinalizeKind {
    Succeeded,
    RetryScheduled,
    DeadLettered,
    Cancelled,
    /// An ambiguous non-idempotent effect parked for reconciliation —
    /// never claimable again until `reconcile` resolves it.
    Parked,
}

/// `inbox::record` outcome — first write or a deduped replay.
#[derive(Debug)]
pub enum RecordOutcome {
    /// New message persisted.
    Recorded(InboxRow),
    /// Same (connector, external_event_id) + same envelope hash — the
    /// stored row answers; nothing was re-written (the dedupe).
    Duplicate(InboxRow),
}

/// `enqueue` outcome.
#[derive(Debug, Clone)]
pub struct EnqueueOutcome {
    pub job_id: Uuid,
    /// `true` when an existing row answered (dedupe key already present).
    pub deduplicated: bool,
}

/// One pass over a queue — the numbers a worker loop reports (§7.2
/// bounded-execution evidence).
#[derive(Debug, Clone, Default)]
pub struct RunReport {
    pub claimed: usize,
    pub completed: usize,
    pub retried: usize,
    pub dead_lettered: usize,
    pub lease_lost: usize,
    pub failed: usize,
    pub parked: usize,
    pub rejected: usize,
}
