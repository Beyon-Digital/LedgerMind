//! C05 settlements types — money events (payment_records + payment_events +
//! payment_source_events) and the payment-intent contract (payment_intents +
//! payment_intent_events). The `ar_*`/`ap_*` open-item and allocation tables
//! stay the item-balance truth; this module owns the MONEY side and drives
//! the typed allocation commands inside its commands' transactions.
//!
//! Spec/result payloads travel as `serde_json::Value`; the row structs map
//! the storage layout one-to-one.

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde_json::Value;
use uuid::Uuid;

use crate::finance::context::AccountingDate;

// ---------------------------------------------------------------------------
// Payment records — one per booked money event.
// ---------------------------------------------------------------------------

/// What moved: a receipt brings customer money in; a payment sends vendor
/// money out; refunds and chargebacks are separate money-out events linked
/// to the original receipt's settlement — never edits or negative
/// allocations of the original.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaymentKind {
    Receipt,
    Payment,
    Refund,
    Chargeback,
}

impl PaymentKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Receipt => "RECEIPT",
            Self::Payment => "PAYMENT",
            Self::Refund => "REFUND",
            Self::Chargeback => "CHARGEBACK",
        }
    }
}

/// Money direction relative to the entity's bank.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaymentDirection {
    In,
    Out,
}

impl PaymentDirection {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::In => "IN",
            Self::Out => "OUT",
        }
    }
}

/// Which settlement side drives allocations for the event — mirrors the
/// `ar_`/`ap_` tables, never a third balance table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettlementSide {
    Ar,
    Ap,
}

impl SettlementSide {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Ar => "AR",
            Self::Ap => "AP",
        }
    }
}

/// How the money event reached the books. `Manual`/`Api`/`Edi`/`Portal`
/// records without a provider source identity get the fuzzy duplicate
/// review path; `BankImport`/`Provider` should arrive with one; `Sandbox`
/// marks intent releases through the deterministic fake connector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaymentChannel {
    Manual,
    Api,
    BankImport,
    Provider,
    Edi,
    Portal,
    Sandbox,
}

impl PaymentChannel {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Manual => "MANUAL",
            Self::Api => "API",
            Self::BankImport => "BANK_IMPORT",
            Self::Provider => "PROVIDER",
            Self::Edi => "EDI",
            Self::Portal => "PORTAL",
            Self::Sandbox => "SANDBOX",
        }
    }
}

/// Record lifecycle — REVERSED is reserved for the corrections lane (C06)
/// and unreachable today; rows are append-only facts otherwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaymentLifecycle {
    Recorded,
    Reversed,
}

impl PaymentLifecycle {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Recorded => "RECORDED",
            Self::Reversed => "REVERSED",
        }
    }
}

/// `payment_events.kind` — the append-only narrative of a payment record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaymentEventKind {
    Recorded,
    UnappliedApplied,
    AllocationReversed,
    Refunded,
    Chargebacked,
    DuplicateFlagged,
}

impl PaymentEventKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Recorded => "RECORDED",
            Self::UnappliedApplied => "UNAPPLIED_APPLY",
            Self::AllocationReversed => "ALLOCATION_REVERSED",
            Self::Refunded => "REFUNDED",
            Self::Chargebacked => "CHARGEBACKED",
            Self::DuplicateFlagged => "DUPLICATE_FLAGGED",
        }
    }
}

/// One booked money event.
#[derive(Debug, Clone)]
pub struct PaymentRecord {
    pub payment_id: Uuid,
    pub entity_id: Uuid,
    pub kind: PaymentKind,
    pub direction: PaymentDirection,
    pub party_id: Uuid,
    pub book_id: Uuid,
    pub currency: String,
    pub amount: Decimal,
    pub accounting_date: AccountingDate,
    pub funding_account_id: Uuid,
    pub source_ref: String,
    pub channel: PaymentChannel,
    pub provider: Option<String>,
    pub provider_event_id: Option<String>,
    pub evidence_id: Option<Uuid>,
    pub settlement_side: SettlementSide,
    pub settlement_id: Uuid,
    pub beneficiary_id: Option<Uuid>,
    pub beneficiary_revision: Option<i64>,
    pub linked_payment_id: Option<Uuid>,
    pub intent_id: Option<Uuid>,
    /// Read from the intent of a payment made by hand; never written here.
    pub paid_by: Option<String>,
    pub paid_reference: Option<String>,
    pub journal_id: Option<Uuid>,
    /// The settlement residual re-derived after the last touch — the live
    /// unapplied-cash figure (never incremented, always re-read).
    pub unapplied_amount: Decimal,
    pub lifecycle: PaymentLifecycle,
    pub event_seq: i64,
    pub created_command_id: Uuid,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub row_version: i64,
}

impl PaymentRecord {
    /// How the money moved, in words a person uses: never our own `SANDBOX`.
    /// `list_payments` says the same in SQL.
    pub fn method(&self) -> &str {
        match (&self.paid_by, self.channel) {
            (Some(paid_by), _) => paid_by,
            (None, PaymentChannel::Sandbox) => PaymentChannel::Manual.as_str(),
            (None, channel) => channel.as_str(),
        }
    }

    /// The person's own reference. The ids we make for a payment by hand or for
    /// a quick entry are not one.
    pub fn reference(&self) -> Option<&str> {
        if self.source_ref.starts_with("intent:") {
            return self.paid_reference.as_deref();
        }
        let own = match self.source_ref.strip_prefix("quick:") {
            // `quick:<32 hex>:<what they typed>`
            Some(rest) => rest.get(33..).unwrap_or_default(),
            None => &self.source_ref,
        };
        (!own.is_empty()).then_some(own)
    }
}

/// Append-only narrative row for a payment record.
#[derive(Debug, Clone)]
pub struct PaymentEvent {
    pub event_id: Uuid,
    pub entity_id: Uuid,
    pub payment_id: Uuid,
    pub seq: i64,
    pub kind: PaymentEventKind,
    pub detail: Value,
    pub command_id: Uuid,
    pub created_at: DateTime<Utc>,
}

/// The provider-source claim — domain dedupe for a stable external identity
/// independent of the caller's idempotency key.
#[derive(Debug, Clone)]
pub struct PaymentSourceEvent {
    pub entity_id: Uuid,
    pub provider: String,
    pub source_event_id: String,
    pub material_digest: String,
    pub payment_id: Uuid,
    pub claimed_command_id: Uuid,
    pub created_at: DateTime<Utc>,
}

// ---------------------------------------------------------------------------
// Payment intents — prepare/approve/release contract.
// ---------------------------------------------------------------------------

/// Which execution connector the intent targets. `Live` would call a real
/// provider — release parks it at `RELEASE_DISABLED` and never dispatches;
/// `Sandbox` runs the deterministic fake end-to-end inside the command tx.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntentConnector {
    Live,
    Sandbox,
}

impl IntentConnector {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Live => "LIVE",
            Self::Sandbox => "SANDBOX",
        }
    }
}

/// How a payment made by hand was paid. It leaves outside the app, so this and
/// the person's own reference are what the approver and the books are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaidBy {
    Cash,
    Cheque,
    BankTransfer,
    Upi,
    Other,
}

impl PaidBy {
    pub const ALL: [PaidBy; 5] = [
        Self::Cash,
        Self::Cheque,
        Self::BankTransfer,
        Self::Upi,
        Self::Other,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Cash => "CASH",
            Self::Cheque => "CHEQUE",
            Self::BankTransfer => "BANK_TRANSFER",
            Self::Upi => "UPI",
            Self::Other => "OTHER",
        }
    }
}

/// Intent lifecycle. `PREPARED → APPROVED|REJECTED|CANCELLED`;
/// `APPROVED → RELEASED_SANDBOX|RELEASE_DISABLED|RELEASED_TO_FILE|CANCELLED`;
/// `RELEASED_TO_FILE → PAID|FILE_RETURNED` (payment runs). Terminal rows never
/// move again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntentLifecycle {
    Prepared,
    Approved,
    Rejected,
    ReleasedSandbox,
    ReleaseDisabled,
    Cancelled,
    ReleasedToFile,
    Paid,
    FileReturned,
}

impl IntentLifecycle {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Prepared => "PREPARED",
            Self::Approved => "APPROVED",
            Self::Rejected => "REJECTED",
            Self::ReleasedSandbox => "RELEASED_SANDBOX",
            Self::ReleaseDisabled => "RELEASE_DISABLED",
            Self::Cancelled => "CANCELLED",
            Self::ReleasedToFile => "RELEASED_TO_FILE",
            Self::Paid => "PAID",
            Self::FileReturned => "FILE_RETURNED",
        }
    }
}

/// `payment_intent_events.kind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntentEventKind {
    Prepared,
    Approved,
    Rejected,
    ReleasedSandbox,
    ReleaseDisabled,
    Cancelled,
    ReleasedToFile,
    Paid,
    FileReturned,
}

impl IntentEventKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Prepared => "PREPARED",
            Self::Approved => "APPROVED",
            Self::Rejected => "REJECTED",
            Self::ReleasedSandbox => "RELEASED_SANDBOX",
            Self::ReleaseDisabled => "RELEASE_DISABLED",
            Self::Cancelled => "CANCELLED",
            Self::ReleasedToFile => "RELEASED_TO_FILE",
            Self::Paid => "PAID",
            Self::FileReturned => "FILE_RETURNED",
        }
    }
}

/// One payment intent — immutable once prepared; `intent_digest` binds the
/// exact material the approval authorized.
#[derive(Debug, Clone)]
pub struct PaymentIntent {
    pub intent_id: Uuid,
    pub entity_id: Uuid,
    pub party_id: Uuid,
    pub book_id: Uuid,
    pub currency: String,
    /// `None` only for a payment made by hand.
    pub beneficiary_id: Option<Uuid>,
    pub beneficiary_revision: Option<i64>,
    pub funding_account_id: Uuid,
    pub value_date: AccountingDate,
    pub connector: IntentConnector,
    /// Payments made by hand only.
    pub paid_by: Option<PaidBy>,
    pub paid_reference: Option<String>,
    /// Sorted `[{open_item_id, amount}]` snapshot — the exact allocation
    /// plan the approval binds.
    pub targets: Value,
    pub total: Decimal,
    pub intent_digest: String,
    pub approval_id: Option<Uuid>,
    pub effect_id: Option<Uuid>,
    pub payment_id: Option<Uuid>,
    pub lifecycle: IntentLifecycle,
    pub event_seq: i64,
    pub created_command_id: Uuid,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub row_version: i64,
}

/// Append-only narrative row for an intent.
#[derive(Debug, Clone)]
pub struct PaymentIntentEvent {
    pub event_id: Uuid,
    pub entity_id: Uuid,
    pub intent_id: Uuid,
    pub seq: i64,
    pub kind: IntentEventKind,
    pub detail: Value,
    pub command_id: Uuid,
    pub created_at: DateTime<Utc>,
}

// ---------------------------------------------------------------------------
// Command specs.
// ---------------------------------------------------------------------------

/// A stable external identity for a provider/bank/import event. Domain
/// uniqueness is enforced on (entity, provider, source_event_id) — a new
/// request key can never book the same external transfer twice.
#[derive(Debug, Clone)]
pub struct ProviderSource {
    pub provider: String,
    pub source_event_id: String,
}

/// One allocation target — `{open_item_id, amount}` on the receivable or
/// payable side.
#[derive(Debug, Clone)]
pub struct PaymentTarget {
    pub open_item_id: Uuid,
    pub amount: Decimal,
}

/// `payments.receipt.record` / `payments.payment.record` input — book an
/// evidenced money event and allocate it. `targets` may be empty (a deposit
/// or payment on account — the whole amount lands unapplied).
#[derive(Debug, Clone)]
pub struct RecordSpec {
    pub source_ref: String,
    pub amount: Decimal,
    pub currency: String,
    pub party_id: Uuid,
    pub book_id: Uuid,
    /// The bank/clearing account the money moves through — explicit because
    /// the chart has no CASH/BANK role.
    pub funding_account_id: Uuid,
    pub accounting_date: AccountingDate,
    pub channel: PaymentChannel,
    pub evidence_id: Option<Uuid>,
    pub provider_source: Option<ProviderSource>,
    /// `payments.payment.record` payee pin (receipts leave it `None`).
    pub beneficiary_id: Option<Uuid>,
    pub targets: Vec<PaymentTarget>,
}

/// `payments.unapplied.apply` — allocate parked unapplied cash / vendor
/// advance through the same locked path. `accounting_date` dates the
/// reclassification journal (the settlement keeps the receipt's date).
#[derive(Debug, Clone)]
pub struct UnappliedApplySpec {
    pub payment_id: Uuid,
    /// Declared book — the period guard binds it; the handler rejects a
    /// mismatch against the payment's own book.
    pub book_id: Uuid,
    /// Optimistic-concurrency bind on the payment row (`None` skips).
    pub expected_version: Option<i64>,
    pub targets: Vec<PaymentTarget>,
    pub accounting_date: AccountingDate,
}

/// `payments.allocation.reverse` — append a REVERSAL event through the
/// owning lane and reclass the money leg back into unapplied cash/advance.
#[derive(Debug, Clone)]
pub struct ReverseSpec {
    pub allocation_id: Uuid,
    pub book_id: Uuid,
    pub accounting_date: AccountingDate,
}

/// `payments.refund.record` — pay unapplied cash back out; a separate
/// money event linked to the original receipt.
#[derive(Debug, Clone)]
pub struct RefundSpec {
    pub original_payment_id: Uuid,
    /// Declared book — the period guard binds it; the handler rejects a
    /// mismatch against the original payment's book.
    pub book_id: Uuid,
    pub source_ref: String,
    pub amount: Decimal,
    pub accounting_date: AccountingDate,
    pub evidence_id: Option<Uuid>,
    pub reason: Option<String>,
}

/// `payments.chargeback.record` — a bank clawback on an original receipt;
/// always raises a `payments.chargeback_review` WorkItem.
#[derive(Debug, Clone)]
pub struct ChargebackSpec {
    pub original_payment_id: Uuid,
    /// Declared book — the period guard binds it; the handler rejects a
    /// mismatch against the original payment's book.
    pub book_id: Uuid,
    pub source_ref: String,
    pub amount: Decimal,
    pub accounting_date: AccountingDate,
    pub evidence_id: Option<Uuid>,
    pub reason: Option<String>,
}

/// `payments.prepare` — select the obligations, pin the payee revision,
/// funding account and value date → execution intent + preview + a bound
/// approval request.
#[derive(Debug, Clone)]
pub struct PrepareSpec {
    pub party_id: Uuid,
    pub book_id: Uuid,
    pub targets: Vec<PaymentTarget>,
    /// Required, with its details in the vault, for a payment that goes in a
    /// bank file. A payment made by hand may leave it out when it says how it
    /// was paid.
    pub beneficiary_id: Option<Uuid>,
    pub funding_account_id: Uuid,
    pub value_date: AccountingDate,
    pub connector: IntentConnector,
    pub paid_by: Option<PaidBy>,
    /// The person's own reference; for a cheque, its number.
    pub paid_reference: Option<String>,
    /// Approval TTL override — `None` uses the module default. Tests use
    /// a negative ttl to land an already-expired approval (the approvals
    /// guard makes `expires_at` frozen once written).
    pub ttl_secs: Option<i64>,
}

/// `payments.approve` — bind the authorized decision to the exact intent
/// digest (`payments.release` binding).
#[derive(Debug, Clone)]
pub struct ApproveSpec {
    pub intent_id: Uuid,
    /// `APPROVE` | `REJECT` — the approver's decision.
    pub decision: String,
    pub reason: Option<String>,
}

/// `payments.release` — claim the approved external effect. Sandbox
/// executes the deterministic fake end-to-end; live parks
/// `RELEASE_DISABLED`. `accounting_date`/`book_id` are declared for the
/// posting scope and validated against the intent's pinned facts.
#[derive(Debug, Clone)]
pub struct ReleaseSpec {
    pub intent_id: Uuid,
    pub book_id: Uuid,
    pub accounting_date: AccountingDate,
    /// The reference of a payment made by hand, when it was not known before
    /// (a bank or UPI reference comes with the payment).
    pub paid_reference: Option<String>,
}

// ---------------------------------------------------------------------------
// Command vocabulary (§6; controller-owned registration table).
// ---------------------------------------------------------------------------

pub mod command {
    /// `payments.receipt.record` — book a customer money-in event.
    pub const RECEIPT_RECORD: &str = "payments.receipt.record";
    /// `payments.payment.record` — book a vendor money-out event.
    pub const PAYMENT_RECORD: &str = "payments.payment.record";
    /// `payments.unapplied.apply` — allocate parked cash/advance.
    pub const UNAPPLIED_APPLY: &str = "payments.unapplied.apply";
    /// `payments.allocation.reverse` — REVERSAL event + money reclass.
    pub const ALLOCATION_REVERSE: &str = "payments.allocation.reverse";
    /// `payments.refund.record` — separate money-out event to a customer.
    pub const REFUND_RECORD: &str = "payments.refund.record";
    /// `payments.chargeback.record` — separate money-out clawback event.
    pub const CHARGEBACK_RECORD: &str = "payments.chargeback.record";
    /// `payments.prepare` — build the execution intent + bound approval.
    pub const PREPARE: &str = "payments.prepare";
    /// `payments.approve` — approver decision bound to the intent digest.
    pub const APPROVE: &str = "payments.approve";
    /// `payments.release` — claim the approved external effect.
    pub const RELEASE: &str = "payments.release";
}

pub const CONTRACT_V1: &str = "1";
