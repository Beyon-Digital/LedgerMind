//! Revenue-lane types — vocab, row mirrors, and command specs.
//!
//! The lane models *contracts*, not documents: a contract has versioned
//! accounting terms (transaction price, allocation basis, posting
//! accounts, the reviewed recognition profile), explicit billing and
//! recognition schedules materialized as rows, and a signed position
//! (billed − recognized = deferred when positive, unbilled when
//! negative). Billing and recognition are independent events — neither
//! implies the other; the schedules are the only binding.

use chrono::NaiveDate;
use rust_decimal::Decimal;
use uuid::Uuid;

use crate::finance::context::AccountingDate;

/// Command-contract version this lane emits.
pub const CONTRACT_V1: u32 = 1;

/// The single compiled-in, reviewed recognition profile this era:
/// straight-line, day-prorated, monthly occurrences over each
/// obligation's fixed service window. Anything else parses to
/// `FEATURE_UNAVAILABLE` — unreviewed profiles never silently map.
pub const PROFILE_STRAIGHT_LINE_MONTHLY: &str = "STRAIGHT_LINE_MONTHLY";

/// Job handler names the lane registers (allowlisted `jobs.handler`).
pub const BILLING_EXECUTE_HANDLER: &str = "revenue.billing.execute";
pub const RECOGNITION_EXECUTE_HANDLER: &str = "revenue.recognition.execute";
/// Handler versions recorded on enqueued jobs.
pub const HANDLER_V1: i32 = 1;

/// Bounds (contract-shaped, mirroring sibling lanes).
pub const MAX_CODE_LEN: usize = 64;
pub const MAX_KEY_LEN: usize = 64;
pub const MAX_DESCRIPTION_LEN: usize = 512;
pub const MAX_REASON_LEN: usize = 255;
pub const MAX_DOCUMENT_REF_LEN: usize = 255;
pub const MAX_ACCOUNT_NUMBER_LEN: usize = 31;
pub const MAX_OBLIGATIONS: usize = 200;
pub const MAX_SCHEDULE_ROWS: usize = 2000;
pub const MAX_OCCURRENCES: usize = 100_000;

// ---------------------------------------------------------------------------
// Vocabulary
// ---------------------------------------------------------------------------

/// `rev_contracts.lifecycle`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContractLifecycle {
    Draft,
    Active,
    Completed,
    Cancelled,
}

impl ContractLifecycle {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Draft => "DRAFT",
            Self::Active => "ACTIVE",
            Self::Completed => "COMPLETED",
            Self::Cancelled => "CANCELLED",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "DRAFT" => Some(Self::Draft),
            "ACTIVE" => Some(Self::Active),
            "COMPLETED" => Some(Self::Completed),
            "CANCELLED" => Some(Self::Cancelled),
            _ => None,
        }
    }
}

/// `rev_contract_versions.status` and `rev_obligations.status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VersionedStatus {
    Active,
    Superseded,
}

impl VersionedStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Active => "ACTIVE",
            Self::Superseded => "SUPERSEDED",
        }
    }
}

/// `rev_contract_versions.modification_kind` — the reviewed adjustment
/// policy an authorized actor selects on modify. `Initial` is the create
/// marker, never a selectable kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModificationKind {
    Initial,
    /// Spread remaining unrecognized consideration over the new terms;
    /// nothing already recognized is revisited.
    Prospective,
    /// Recompute cumulative recognition under the new terms as if they
    /// had always applied and book the delta immediately.
    CumulativeCatchup,
}

impl ModificationKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Initial => "INITIAL",
            Self::Prospective => "PROSPECTIVE",
            Self::CumulativeCatchup => "CUMULATIVE_CATCHUP",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "INITIAL" => Some(Self::Initial),
            "PROSPECTIVE" => Some(Self::Prospective),
            "CUMULATIVE_CATCHUP" => Some(Self::CumulativeCatchup),
            _ => None,
        }
    }
}

/// `rev_billing_events.status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BillingStatus {
    Pending,
    Billed,
    Superseded,
    Cancelled,
}

impl BillingStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => "PENDING",
            Self::Billed => "BILLED",
            Self::Superseded => "SUPERSEDED",
            Self::Cancelled => "CANCELLED",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "PENDING" => Some(Self::Pending),
            "BILLED" => Some(Self::Billed),
            "SUPERSEDED" => Some(Self::Superseded),
            "CANCELLED" => Some(Self::Cancelled),
            _ => None,
        }
    }
}

/// `rev_recognition_occurrences.status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OccurrenceStatus {
    Pending,
    Recognized,
    Superseded,
    Cancelled,
}

impl OccurrenceStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => "PENDING",
            Self::Recognized => "RECOGNIZED",
            Self::Superseded => "SUPERSEDED",
            Self::Cancelled => "CANCELLED",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "PENDING" => Some(Self::Pending),
            "RECOGNIZED" => Some(Self::Recognized),
            "SUPERSEDED" => Some(Self::Superseded),
            "CANCELLED" => Some(Self::Cancelled),
            _ => None,
        }
    }
}

/// `rev_recognition_occurrences.occurrence_kind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OccurrenceKind {
    /// A scheduled straight-line installment.
    Regular,
    /// The single contract-level cumulative adjustment a
    /// `CUMULATIVE_CATCHUP` modification materializes.
    Catchup,
}

impl OccurrenceKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Regular => "REGULAR",
            Self::Catchup => "CATCHUP",
        }
    }
}

/// `rev_contract_events.kind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventKind {
    Created,
    Activated,
    Versioned,
    Billed,
    Credited,
    Recognized,
    Completed,
    Cancelled,
    Scanned,
}

impl EventKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Created => "CREATED",
            Self::Activated => "ACTIVATED",
            Self::Versioned => "VERSIONED",
            Self::Billed => "BILLED",
            Self::Credited => "CREDITED",
            Self::Recognized => "RECOGNIZED",
            Self::Completed => "COMPLETED",
            Self::Cancelled => "CANCELLED",
            Self::Scanned => "SCANNED",
        }
    }
}

// ---------------------------------------------------------------------------
// Row mirrors
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct ContractRow {
    pub contract_id: Uuid,
    pub entity_id: Uuid,
    pub book_id: Uuid,
    pub code: String,
    pub party_id: Option<Uuid>,
    pub currency: String,
    pub lifecycle: ContractLifecycle,
    pub current_version_no: i64,
    pub billed_total: Decimal,
    pub recognized_total: Decimal,
    pub event_seq: i64,
    pub row_version: i64,
}

#[derive(Debug, Clone)]
pub struct VersionRow {
    pub contract_version_id: Uuid,
    pub contract_id: Uuid,
    pub version_no: i64,
    pub modification_kind: ModificationKind,
    pub recognition_profile: String,
    pub transaction_price: Decimal,
    pub service_start: NaiveDate,
    pub service_end: NaiveDate,
    pub effective_date: NaiveDate,
    pub deferral_account_number: String,
    pub revenue_account_number: String,
    pub billing_account_number: String,
    pub source_refs: serde_json::Value,
    pub status: VersionedStatus,
    pub supersedes_version_id: Option<Uuid>,
    pub row_version: i64,
}

#[derive(Debug, Clone)]
pub struct ObligationRow {
    pub obligation_id: Uuid,
    pub contract_id: Uuid,
    pub contract_version_id: Uuid,
    pub obligation_key: String,
    pub description: String,
    pub allocated_price: Decimal,
    pub schedule_amount: Decimal,
    pub service_start: NaiveDate,
    pub service_end: NaiveDate,
    pub status: VersionedStatus,
    pub row_version: i64,
}

#[derive(Debug, Clone)]
pub struct BillingEventRow {
    pub billing_event_id: Uuid,
    pub contract_id: Uuid,
    pub contract_version_id: Uuid,
    pub seq: i64,
    pub billing_date: NaiveDate,
    pub amount: Decimal,
    pub status: BillingStatus,
    pub posted_date: Option<NaiveDate>,
    pub journal_id: Option<Uuid>,
    pub document_ref: Option<String>,
    pub row_version: i64,
}

#[derive(Debug, Clone)]
pub struct OccurrenceRow {
    pub occurrence_id: Uuid,
    pub contract_id: Uuid,
    pub contract_version_id: Uuid,
    pub obligation_id: Option<Uuid>,
    pub seq: i64,
    pub occurrence_kind: OccurrenceKind,
    pub period_start: NaiveDate,
    pub period_end: NaiveDate,
    pub recognition_date: NaiveDate,
    pub amount: Decimal,
    pub status: OccurrenceStatus,
    pub posted_date: Option<NaiveDate>,
    pub journal_id: Option<Uuid>,
    pub row_version: i64,
}

// ---------------------------------------------------------------------------
// Command specs
// ---------------------------------------------------------------------------

/// One deliverable unit inside a version spec.
#[derive(Debug, Clone)]
pub struct ObligationSpec {
    /// Stable caller key — matches across versions so a modification can
    /// carry already-recognized amounts forward per obligation.
    pub obligation_key: String,
    pub description: String,
    /// Monetary_String share of the version's transaction price.
    pub allocated_price: String,
    pub service_start: AccountingDate,
    pub service_end: AccountingDate,
}

/// One explicit billing schedule row.
#[derive(Debug, Clone)]
pub struct BillingEventSpec {
    pub billing_date: AccountingDate,
    /// Monetary_String amount.
    pub amount: String,
    /// Optional external provenance (invoice/evidence reference).
    pub document_ref: Option<String>,
}

/// `revenue.contract.create` input — the INITIAL version's full terms.
#[derive(Debug, Clone)]
pub struct CreateContractSpec {
    pub code: String,
    pub party_id: Option<Uuid>,
    /// ISO 4217 — must equal the book's functional currency (the lane
    /// posts contract-currency journals only this era).
    pub currency: String,
    /// Only [`PROFILE_STRAIGHT_LINE_MONTHLY`] is compiled in.
    pub recognition_profile: String,
    /// Monetary_String — must equal Σ obligations.allocated_price.
    pub transaction_price: String,
    pub obligations: Vec<ObligationSpec>,
    /// Explicit billing schedule — must sum to the transaction price.
    pub billing_schedule: Vec<BillingEventSpec>,
    /// Contract-liability / unbilled account (signed position).
    pub deferral_account_number: String,
    /// Earned-revenue account.
    pub revenue_account_number: String,
    /// Billing-side account (e.g. receivable / settlement clearing).
    pub billing_account_number: String,
    /// Optional provenance refs bound into the version row + envelope.
    pub source_refs: Vec<crate::finance::commands::envelope::SourceRef>,
}

/// `revenue.contract.activate` input.
#[derive(Debug, Clone)]
pub struct ActivateSpec {
    pub contract_id: Uuid,
}

/// `revenue.contract.modify` input — creates the next version under the
/// selected reviewed adjustment policy.
#[derive(Debug, Clone)]
pub struct ModifySpec {
    pub contract_id: Uuid,
    /// Optimistic version fence — must equal the current version_no.
    pub expected_version_no: i64,
    /// Modification accounting date: catch-up posts here and the new
    /// schedule's coverage starts no earlier than this date.
    pub effective_date: AccountingDate,
    /// `PROSPECTIVE` or `CUMULATIVE_CATCHUP` (parsed — `INITIAL` refused).
    pub modification_kind: String,
    pub recognition_profile: String,
    /// Monetary_String — must equal Σ obligations.allocated_price and be
    /// ≥ both billed_total and recognized_total.
    pub transaction_price: String,
    pub obligations: Vec<ObligationSpec>,
    /// Replacement billing schedule — must sum to
    /// transaction_price − billed_total (the unbilled remainder).
    pub billing_schedule: Vec<BillingEventSpec>,
    pub deferral_account_number: String,
    pub revenue_account_number: String,
    pub billing_account_number: String,
    pub source_refs: Vec<crate::finance::commands::envelope::SourceRef>,
}

/// `revenue.contract.complete` input.
#[derive(Debug, Clone)]
pub struct CompleteSpec {
    pub contract_id: Uuid,
}

/// `revenue.contract.cancel` input — only an untouched contract may
/// cancel (nothing billed, nothing recognized).
#[derive(Debug, Clone)]
pub struct CancelSpec {
    pub contract_id: Uuid,
    pub reason: String,
}

/// `revenue.billing.execute` input — post one scheduled billing event.
#[derive(Debug, Clone)]
pub struct ExecuteBillingSpec {
    pub contract_id: Uuid,
    pub billing_event_id: Uuid,
    /// Journal date — must equal the contract's book and be ≥ the
    /// scheduled billing_date (a scheduled date posts late, never early).
    pub book_id: Uuid,
    pub accounting_date: AccountingDate,
    pub document_ref: Option<String>,
}

/// `revenue.credit.issue` input — an immediate credit memo bounded by
/// the deferred (unearned billed) position.
#[derive(Debug, Clone)]
pub struct IssueCreditSpec {
    pub contract_id: Uuid,
    pub book_id: Uuid,
    pub credit_date: AccountingDate,
    /// Monetary_String — must satisfy amount ≤ billed − recognized.
    pub amount: String,
    pub reason: String,
    pub document_ref: Option<String>,
}

/// `revenue.recognition.execute` input — post one scheduled occurrence.
#[derive(Debug, Clone)]
pub struct ExecuteRecognitionSpec {
    pub contract_id: Uuid,
    pub occurrence_id: Uuid,
    pub book_id: Uuid,
    /// Journal date — ≥ the scheduled recognition_date.
    pub accounting_date: AccountingDate,
}

/// `revenue.schedule.scan` input — enqueue due scheduled events.
#[derive(Debug, Clone)]
pub struct ScanSpec {
    /// Restrict the scan to one contract; None scans the entity's
    /// active contracts.
    pub contract_id: Option<Uuid>,
    /// `BILLING`, `RECOGNITION`, or `ALL`.
    pub kind: String,
    /// Events due on or before this date are enqueued.
    pub as_of: AccountingDate,
    /// When false, report due counts without enqueueing.
    pub enqueue: bool,
}

/// `revenue.contract.position` input.
#[derive(Debug, Clone)]
pub struct PositionSpec {
    pub contract_id: Uuid,
}

// ---------------------------------------------------------------------------
// Outcomes
// ---------------------------------------------------------------------------

/// A posted journal leg outcome (the synthetic `journal.post` leg).
#[derive(Debug, Clone)]
pub struct LegOutcome {
    pub leg_command_id: Uuid,
    pub journal_id: Uuid,
    pub event_id: Uuid,
    pub journal_number: i64,
    pub fiscal_period_id: Uuid,
}

/// `billing.execute` / job outcome.
#[derive(Debug, Clone)]
pub struct BillingExecuteOutcome {
    pub billing_event_id: Uuid,
    pub deduplicated: bool,
    pub journal_id: Uuid,
    pub journal_number: i64,
    pub event_id: Uuid,
    pub billed_total: Decimal,
    pub recognized_total: Decimal,
}

/// `recognition.execute` / job outcome.
#[derive(Debug, Clone)]
pub struct RecognitionExecuteOutcome {
    pub occurrence_id: Uuid,
    pub deduplicated: bool,
    pub journal_id: Uuid,
    pub journal_number: i64,
    pub event_id: Uuid,
    pub billed_total: Decimal,
    pub recognized_total: Decimal,
}

/// `credit.issue` outcome.
#[derive(Debug, Clone)]
pub struct CreditOutcome {
    pub credit_event_id: Uuid,
    pub journal_id: Uuid,
    pub journal_number: i64,
    pub event_id: Uuid,
    pub amount: Decimal,
    pub billed_total: Decimal,
    pub recognized_total: Decimal,
    pub deferred_position: Decimal,
}

/// `contract.create` / `contract.modify` outcome counts.
#[derive(Debug, Clone)]
pub struct VersionedOutcome {
    pub contract_id: Uuid,
    pub contract_version_id: Uuid,
    pub version_no: i64,
    pub obligations_created: i64,
    pub billing_events_created: i64,
    pub occurrences_created: i64,
    pub catchup_occurrence_id: Option<Uuid>,
    pub catchup_amount: Decimal,
    pub billed_total: Decimal,
    pub recognized_total: Decimal,
}

/// `schedule.scan` outcome.
#[derive(Debug, Clone)]
pub struct ScanOutcome {
    pub billing_due: i64,
    pub recognition_due: i64,
    pub jobs_enqueued: i64,
}

/// The `position` report components — the reconciliation identity is
/// `recognized + deferred_position + unbilled == transaction_price`.
#[derive(Debug, Clone)]
pub struct PositionOutcome {
    pub contract_id: Uuid,
    pub version_no: i64,
    pub transaction_price: Decimal,
    pub billed_total: Decimal,
    pub recognized_total: Decimal,
    /// billed − recognized (contract liability when positive, unbilled
    /// contract asset when negative).
    pub deferred_position: Decimal,
    /// transaction_price − billed.
    pub unbilled_consideration: Decimal,
    pub pending_billing_count: i64,
    pub pending_recognition_count: i64,
    pub lifecycle: ContractLifecycle,
    pub reconciles: bool,
}
