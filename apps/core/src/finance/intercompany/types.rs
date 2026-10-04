//! Intercompany lane types — command names, the saga state vocabulary,
//! row mirrors, and the shared intent material both planes hash.
//!
//! One `ic_operations` row exists per side of an operation: the origin's
//! copy (`recorded_side = 'A'`) lives on the origin entity's database, the
//! counterpart's copy (`'B'`) on the counterpart's. Both hash the same
//! `intent_digest` — the canonical intent material — so a replayed or
//! re-delivered intent provably names the same operation (ADR-07: durable
//! correlation, not a distributed transaction).

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use uuid::Uuid;

use crate::finance::context::AccountingDate;

/// Command-contract version this lane emits.
pub const CONTRACT_V1: u32 = 1;

/// The outbox delivery channel the lane's cross-database events ride on.
pub const CHANNEL: &str = "intercompany";

/// The inbox `connector_id` counterpart messages record under.
pub const CONNECTOR: &str = "intercompany";

/// Command names (`command_type` on the envelope).
pub mod command {
    /// Origin: record the two-sided authorized intent (PREPARED).
    pub const OPERATION_PREPARE: &str = "intercompany.operation.prepare";
    /// Origin: post this side's journal and stage the counterpart intent
    /// event in the same transaction (SIDE_A_COMMITTED).
    pub const OPERATION_COMMIT: &str = "intercompany.operation.commit";
    /// Counterpart: accept the intent under its bound approval
    /// (SIDE_B_COMMITTED) — the scoped service delegation of §14.5.
    pub const COUNTERPART_ACCEPT: &str = "intercompany.counterpart.accept";
    /// Counterpart: record the decided rejection and stage `ic.rejected`
    /// (REJECTED).
    pub const COUNTERPART_REJECT: &str = "intercompany.counterpart.reject";
    /// Origin: mark the group compensation-required — a side failed after
    /// the other committed (COMPENSATION_REQUIRED).
    pub const OPERATION_MARK_COMPENSATION: &str = "intercompany.operation.compensation_required";
    /// Origin: post the compensating mirror journal — an authorized new
    /// accounting effect, never a deletion (COMPENSATED).
    pub const OPERATION_COMPENSATE: &str = "intercompany.operation.compensate";
    /// Origin: confirm both sides and reconcile the group (RECONCILED).
    pub const OPERATION_RECONCILE: &str = "intercompany.operation.reconcile";
}

/// Effect kinds staged by the lane (uow `NewEffect.effect_kind`).
pub mod effect {
    /// The `ic_operations` saga row on this plane.
    pub const IC_OPERATION: &str = "IC_OPERATION";
    /// A committed book journal.
    pub const JOURNAL: &str = "BOOK_JOURNAL";
    /// A staged outbox event (result_ref = event_id).
    pub const OUTBOX_EVENT: &str = "OUTBOX_EVENT";
    /// A filed work item.
    pub const WORK_ITEM: &str = "WORK_ITEM";
}

/// The account-role strings the lane resolves through
/// `account_role_mappings` — the due-to/due-from spine. The migration
/// widens that table's CHECK; the typed `AccountRole` enum widens under
/// controller wiring (same convention as E01's FX roles).
pub mod role {
    /// Origin-side intercompany receivable (asset).
    pub const DUE_FROM: &str = "INTERCOMPANY_DUE_FROM";
    /// Counterpart-side intercompany payable (liability).
    pub const DUE_TO: &str = "INTERCOMPANY_DUE_TO";
}

/// Outbox event types (`event_type` on the event row).
pub mod event {
    /// A→B: the counterpart intent (carries the full shared material).
    pub const INTENT: &str = "ic.intent.v1";
    /// B→A: the counterpart committed its side.
    pub const COMMITTED: &str = "ic.committed.v1";
    /// B→A: the counterpart rejected the intent.
    pub const REJECTED: &str = "ic.rejected.v1";
    /// A→B: the group reconciled.
    pub const RECONCILED: &str = "ic.reconciled.v1";
    /// A→B: the group was compensated (the unwind fact).
    pub const COMPENSATED: &str = "ic.compensated.v1";
}

/// WorkItem types the lane files.
pub mod work {
    /// A committed side awaits its counterpart.
    pub const COUNTERPART_PENDING: &str = "IC_COUNTERPART_PENDING";
    /// Both sides committed — reconcile the group.
    pub const RECONCILE_DUE: &str = "IC_RECONCILE_DUE";
    /// A failed counterpart leg needs authorized compensation.
    pub const COMPENSATION_REQUIRED: &str = "IC_COMPENSATION_REQUIRED";
    /// Durable events contradicted the local lifecycle (operator review).
    pub const CONFLICT: &str = "IC_CONFLICT";
}

/// Operation kinds — v1 ships the charge/funding transfer: the origin
/// carries the due-from, the counterpart the due-to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OperationKind {
    /// Origin extends an intercompany receivable to the counterpart.
    Transfer,
}

impl OperationKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Transfer => "TRANSFER",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "TRANSFER" => Some(Self::Transfer),
            _ => None,
        }
    }
}

/// The explicit saga lifecycle. A row's vocabulary is the same on both
/// planes — each side records the group state *as that side knows it*.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SagaState {
    /// Origin recorded the intent; no side committed.
    Prepared,
    /// Counterpart received the intent; acceptance not yet decided.
    PendingAcceptance,
    /// Origin committed; counterpart outcome unknown.
    SideACommitted,
    /// Both sides committed (as this plane knows).
    SideBCommitted,
    /// The durable reconcile confirmed the group.
    Reconciled,
    /// A side failed after the other committed — a second authorized
    /// actor must resolve it.
    CompensationRequired,
    /// The compensating journal posted — terminal.
    Compensated,
    /// The counterpart declined the intent — terminal on its plane.
    Rejected,
    /// Permanent failure recorded — terminal.
    Failed,
}

impl SagaState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Prepared => "PREPARED",
            Self::PendingAcceptance => "PENDING_ACCEPTANCE",
            Self::SideACommitted => "SIDE_A_COMMITTED",
            Self::SideBCommitted => "SIDE_B_COMMITTED",
            Self::Reconciled => "RECONCILED",
            Self::CompensationRequired => "COMPENSATION_REQUIRED",
            Self::Compensated => "COMPENSATED",
            Self::Rejected => "REJECTED",
            Self::Failed => "FAILED",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "PREPARED" => Self::Prepared,
            "PENDING_ACCEPTANCE" => Self::PendingAcceptance,
            "SIDE_A_COMMITTED" => Self::SideACommitted,
            "SIDE_B_COMMITTED" => Self::SideBCommitted,
            "RECONCILED" => Self::Reconciled,
            "COMPENSATION_REQUIRED" => Self::CompensationRequired,
            "COMPENSATED" => Self::Compensated,
            "REJECTED" => Self::Rejected,
            "FAILED" => Self::Failed,
            _ => return None,
        })
    }

    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            Self::Reconciled | Self::Compensated | Self::Rejected | Self::Failed
        )
    }

    /// One committed side without a confirmed group — the visibly
    /// partial half (§14.5: one side committing never marks the group
    /// complete).
    pub fn is_partial(&self) -> bool {
        matches!(
            self,
            Self::SideACommitted | Self::SideBCommitted | Self::CompensationRequired
        )
    }
}

/// Which half of the operation this row records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordedSide {
    /// The origin entity (prepares, commits first, reconciles).
    Origin,
    /// The counterpart entity (accepts or rejects under approval).
    Counterpart,
}

impl RecordedSide {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Origin => "A",
            Self::Counterpart => "B",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "A" => Some(Self::Origin),
            "B" => Some(Self::Counterpart),
            _ => None,
        }
    }
}

/// Per-side accounting treatment declared on the intent — role-resolved
/// on that side's own book at commit time (counterpart charts differ;
/// the intent binds *roles*, never account ids).
#[derive(Debug, Clone)]
pub struct SideTreatment {
    /// Account role the debit leg posts to on this side.
    pub debit_role: String,
    /// Account role the credit leg posts to on this side.
    pub credit_role: String,
    /// Optional E01 rate-version pin when the transaction currency is
    /// not this side's functional currency.
    pub rate_version_id: Option<Uuid>,
}

/// `intercompany.operation.prepare` input — the two-sided authorized
/// intent (§14.5: stable correlation, counterpart identities, transaction
/// currency, per-side accounting treatment).
#[derive(Debug, Clone)]
pub struct PrepareSpec {
    /// The stable correlation identity — unique per origin entity.
    pub correlation_id: String,
    /// The counterpart legal entity (same organization required).
    pub counterpart_entity_id: Uuid,
    /// Transaction (denominating) currency — each side books its own
    /// functional equivalent.
    pub transaction_currency: String,
    /// Transaction-currency amount (exact; never float).
    pub transaction_amount: Decimal,
    /// The shared accounting date each side posts under.
    pub accounting_date: AccountingDate,
    /// Origin's treatment (debit MUST be `INTERCOMPANY_DUE_FROM`).
    pub side_a: SideTreatment,
    /// Counterpart's treatment (credit MUST be `INTERCOMPANY_DUE_TO`).
    pub side_b: SideTreatment,
}

/// One `ic_operations` row — this plane's copy of the saga.
#[derive(Debug, Clone)]
pub struct IcOperation {
    pub operation_id: Uuid,
    pub entity_id: Uuid,
    pub correlation_id: String,
    pub recorded_side: RecordedSide,
    pub counterpart_entity_id: Uuid,
    pub counterpart_tenant_id: Uuid,
    pub operation_kind: OperationKind,
    pub transaction_currency: String,
    pub transaction_amount: Decimal,
    pub accounting_date: AccountingDate,
    pub book_id: Uuid,
    pub debit_role: String,
    pub credit_role: String,
    pub rate_version_id: Option<Uuid>,
    pub state: SagaState,
    pub intent_digest: String,
    pub prepared_by: Uuid,
    pub prepared_command_id: Uuid,
    pub approval_id: Option<Uuid>,
    pub committed_journal_id: Option<Uuid>,
    pub committed_command_id: Option<Uuid>,
    pub committed_at: Option<DateTime<Utc>>,
    pub compensation_journal_id: Option<Uuid>,
    pub compensation_command_id: Option<Uuid>,
    pub failure_code: Option<String>,
    pub failure_reason: Option<String>,
    pub row_version: i64,
    pub detail: serde_json::Value,
    pub created_at: Option<DateTime<Utc>>,
    pub updated_at: Option<DateTime<Utc>>,
}

/// The read projection — the row plus the explicit partiality flags the
/// §14.5 visibility rule requires.
#[derive(Debug, Clone)]
pub struct OperationView {
    pub row: IcOperation,
    /// One side committed without a confirmed group.
    pub partial: bool,
    /// The counterpart committed (as this plane knows).
    pub counterpart_committed: bool,
}
