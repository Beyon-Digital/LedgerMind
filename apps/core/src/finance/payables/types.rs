//! Payables domain rows, enums, and command specs (handoff §11.2).
//!
//! Two aggregates share the lane:
//!
//! * `ap_bills` — the bill intake/approval aggregate. A received vendor
//!   bill registers against a vendor party with the vendor's own
//!   document reference, enters the P10 approval lifecycle
//!   (`SUBMITTED` → `APPROVED`/`REJECTED`), and only an `APPROVED` bill
//!   may post — posting issues the bound BILL draft through C02's issue
//!   kernel and consumes the bound approval in the same transaction.
//!   `DUPLICATE` is the terminal state a reviewer-confirmed duplicate
//!   lands on; `CANCELLED` discards intake before posting.
//!
//! * `ap_open_items` — the payable open item, materialized from the
//!   issued BILL at post (mirror of `ar_open_items`). Balances are
//!   derived: `ap_allocation_events` is the append-only truth and the
//!   materialized figures are CHECK-bound to it (§11.3).
//!
//! Serde-free by convention: command payloads are `serde_json::json!`
//! values; specs are plain Rust structs (the module is `#[path]`-included
//! into the container suite with the same bytes it will ship wired).

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use uuid::Uuid;

use crate::finance::context::AccountingDate;

// ---------------------------------------------------------------------------
// Enums (VARCHAR + CHECK at DDL level, mirroring the sibling lanes)
// ---------------------------------------------------------------------------

/// Bill intake/approval lifecycle. `POSTED`, `REJECTED`, `CANCELLED`,
/// and `DUPLICATE` are terminal — a rejected or confirmed-duplicate bill
/// never posts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BillLifecycle {
    Received,
    Submitted,
    Approved,
    Rejected,
    Posted,
    Cancelled,
    Duplicate,
}

impl BillLifecycle {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Received => "RECEIVED",
            Self::Submitted => "SUBMITTED",
            Self::Approved => "APPROVED",
            Self::Rejected => "REJECTED",
            Self::Posted => "POSTED",
            Self::Cancelled => "CANCELLED",
            Self::Duplicate => "DUPLICATE",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "RECEIVED" => Some(Self::Received),
            "SUBMITTED" => Some(Self::Submitted),
            "APPROVED" => Some(Self::Approved),
            "REJECTED" => Some(Self::Rejected),
            "POSTED" => Some(Self::Posted),
            "CANCELLED" => Some(Self::Cancelled),
            "DUPLICATE" => Some(Self::Duplicate),
            _ => None,
        }
    }
}

/// The duplicate-review axis on a bill — independent of its lifecycle.
/// `SUSPECT` flags a fuzzy match for review; `OVERRIDDEN` records that a
/// reviewer confirmed the bill is legitimate despite the collision;
/// `CONFIRMED` pairs with the `DUPLICATE` lifecycle (terminal).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DuplicateState {
    None,
    Suspect,
    Overridden,
    Confirmed,
}

impl DuplicateState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::None => "NONE",
            Self::Suspect => "SUSPECT",
            Self::Overridden => "OVERRIDDEN",
            Self::Confirmed => "CONFIRMED",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "NONE" => Some(Self::None),
            "SUSPECT" => Some(Self::Suspect),
            "OVERRIDDEN" => Some(Self::Overridden),
            "CONFIRMED" => Some(Self::Confirmed),
            _ => None,
        }
    }
}

/// Payable open-item money lifecycle. `Settled`/`Adjusted` may reopen on
/// a reversal; a `Voided` close is terminal because the origin document
/// can never come back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenItemLifecycle {
    Open,
    Settled,
    WrittenOff,
    Closed,
}

impl OpenItemLifecycle {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Open => "OPEN",
            Self::Settled => "SETTLED",
            Self::WrittenOff => "WRITTEN_OFF",
            Self::Closed => "CLOSED",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "OPEN" => Some(Self::Open),
            "SETTLED" => Some(Self::Settled),
            "WRITTEN_OFF" => Some(Self::WrittenOff),
            "CLOSED" => Some(Self::Closed),
            _ => None,
        }
    }
}

/// Payment-hold axis, independent of the money lifecycle: a contested or
/// blocked payable cannot take new allocations while `OnHold`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoldState {
    None,
    OnHold,
}

impl HoldState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::None => "NONE",
            Self::OnHold => "ON_HOLD",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "NONE" => Some(Self::None),
            "ON_HOLD" => Some(Self::OnHold),
            _ => None,
        }
    }
}

/// Why an open item reached `Closed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseKind {
    /// Explicit close of a fully-allocated item.
    Manual,
    /// The origin document was voided; the residual was absorbed.
    Voided,
}

impl CloseKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Manual => "MANUAL",
            Self::Voided => "VOIDED",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "MANUAL" => Some(Self::Manual),
            "VOIDED" => Some(Self::Voided),
            _ => None,
        }
    }
}

/// What a payable settlement source represents (§11.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettlementKind {
    /// A declared outgoing payment; its money journal belongs to the
    /// payments lane (C05). C04 records the declaration + allocation
    /// fact only.
    Payment,
    /// An issued vendor debit note applying against payables through
    /// the same typed lifecycle.
    DebitNote,
    /// The absorption record a write-off command creates internally.
    WriteOff,
    /// The absorption record a voided document's close creates.
    VoidAbsorb,
    /// Income tax withheld on the bill at issue; undone only by voiding it.
    Withholding,
}

impl SettlementKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Payment => "PAYMENT",
            Self::DebitNote => "DEBIT_NOTE",
            Self::WriteOff => "WRITE_OFF",
            Self::VoidAbsorb => "VOID_ABSORB",
            Self::Withholding => "WITHHOLDING",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "PAYMENT" => Some(Self::Payment),
            "DEBIT_NOTE" => Some(Self::DebitNote),
            "WRITE_OFF" => Some(Self::WriteOff),
            "VOID_ABSORB" => Some(Self::VoidAbsorb),
            "WITHHOLDING" => Some(Self::Withholding),
            _ => None,
        }
    }
}

/// Settlement source lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettlementLifecycle {
    Open,
    Exhausted,
    /// Whole source cancelled (e.g. a voided debit note); residual
    /// releases back through reversals, never edits.
    Reversed,
}

impl SettlementLifecycle {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Open => "OPEN",
            Self::Exhausted => "EXHAUSTED",
            Self::Reversed => "REVERSED",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "OPEN" => Some(Self::Open),
            "EXHAUSTED" => Some(Self::Exhausted),
            "REVERSED" => Some(Self::Reversed),
            _ => None,
        }
    }
}

/// Allocation event direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AllocationKind {
    Apply,
    Reversal,
}

impl AllocationKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Apply => "APPLY",
            Self::Reversal => "REVERSAL",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "APPLY" => Some(Self::Apply),
            "REVERSAL" => Some(Self::Reversal),
            _ => None,
        }
    }
}

/// Bill lifecycle journal entry kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BillEventKind {
    Registered,
    DuplicateFlagged,
    DuplicateResolved,
    Submitted,
    Approved,
    Rejected,
    Posted,
    Cancelled,
}

impl BillEventKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Registered => "REGISTERED",
            Self::DuplicateFlagged => "DUPLICATE_FLAGGED",
            Self::DuplicateResolved => "DUPLICATE_RESOLVED",
            Self::Submitted => "SUBMITTED",
            Self::Approved => "APPROVED",
            Self::Rejected => "REJECTED",
            Self::Posted => "POSTED",
            Self::Cancelled => "CANCELLED",
        }
    }
}

/// Open-item lifecycle journal entry kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemEventKind {
    Materialized,
    Allocated,
    Unallocated,
    HoldPlaced,
    HoldReleased,
    WrittenOff,
    Closed,
    Reopened,
}

impl ItemEventKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Materialized => "MATERIALIZED",
            Self::Allocated => "ALLOCATED",
            Self::Unallocated => "UNALLOCATED",
            Self::HoldPlaced => "HOLD_PLACED",
            Self::HoldReleased => "HOLD_RELEASED",
            Self::WrittenOff => "WRITTEN_OFF",
            Self::Closed => "CLOSED",
            Self::Reopened => "REOPENED",
        }
    }
}

// ---------------------------------------------------------------------------
// Row mirrors
// ---------------------------------------------------------------------------

/// One `ap_bills` row — the intake/approval aggregate.
#[derive(Debug, Clone, PartialEq)]
pub struct Bill {
    pub bill_id: Uuid,
    pub entity_id: Uuid,
    /// The received commercial BILL document (a DRAFT until post).
    pub header_id: Uuid,
    pub party_id: Uuid,
    pub book_id: Option<Uuid>,
    /// Vendor-supplied document reference, verbatim.
    pub vendor_reference: String,
    /// Uppercase/trimmed form the dedupe key binds on.
    pub vendor_ref_norm: String,
    /// Slot in the (party, vendor_ref_norm) group — 0 for the first
    /// registration; review-overridden collisions take the next slot.
    pub ref_serial: i32,
    /// The vendor's own invoice date — the terms anchor at post.
    pub vendor_invoice_date: AccountingDate,
    pub received_channel: String,
    /// The source bill document/upload — an evidence object (P09).
    pub evidence_id: Option<Uuid>,
    /// Intake's declared facts (draft preview at registration) — the
    /// duplicate-comparison material.
    pub currency: String,
    pub declared_total: Decimal,
    /// Payee pin for payment-bound approvals: the beneficiary detail
    /// revision observed at registration is what the post approval binds.
    pub beneficiary_id: Option<Uuid>,
    pub beneficiary_revision: Option<i64>,
    pub lifecycle: BillLifecycle,
    pub duplicate_state: DuplicateState,
    /// The live duplicate-review WorkItem this bill raised, if any.
    pub duplicate_work_item_id: Option<Uuid>,
    /// The conflicting/lookalike bill this row reviews against.
    pub duplicate_of_bill_id: Option<Uuid>,
    /// The bound P10 approval for `payables.bill.post`.
    pub approval_id: Option<Uuid>,
    /// The accounting date the approval bound — post must echo it.
    pub planned_accounting_date: Option<AccountingDate>,
    /// Re-request nonce for a fresh approval after a terminal state.
    pub request_nonce: i64,
    // Post stamps — write-once.
    pub document_number: Option<String>,
    pub issue_journal_id: Option<Uuid>,
    pub snapshot_digest: Option<String>,
    pub open_item_id: Option<Uuid>,
    pub event_seq: i64,
    pub created_command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
    pub updated_at: Option<DateTime<Utc>>,
    pub row_version: i64,
}

/// One `ap_bill_events` row — the bill's ordered lifecycle journal.
#[derive(Debug, Clone, PartialEq)]
pub struct BillEvent {
    pub event_id: Uuid,
    pub entity_id: Uuid,
    pub bill_id: Uuid,
    pub seq: i64,
    pub kind: BillEventKind,
    pub detail: serde_json::Value,
    pub command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
}

/// One `ap_open_items` row — the payable open item.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenItem {
    pub open_item_id: Uuid,
    pub entity_id: Uuid,
    /// Immutable origin (§11.3): the issued BILL document.
    pub origin_header_id: Uuid,
    /// The registering bill when one drove the post (NULL for an
    /// out-of-band issue the controller hook converged).
    pub bill_id: Option<Uuid>,
    pub party_id: Uuid,
    pub book_id: Uuid,
    pub document_number: String,
    pub currency: String,
    pub original_amount: Decimal,
    pub posted_date: AccountingDate,
    /// Frozen at materialization from the issued schedule — vendor terms
    /// anchored on the vendor invoice date.
    pub due_date: AccountingDate,
    pub early_discount_percent: Option<Decimal>,
    pub early_discount_before: Option<AccountingDate>,
    pub control_account_id: Uuid,
    pub control_account_number: String,
    pub issue_journal_id: Uuid,
    pub snapshot_digest: String,
    /// The payee pin carried from the bill — C05's payment actions
    /// re-verify it against C01's revision chain.
    pub beneficiary_id: Option<Uuid>,
    pub beneficiary_revision: Option<i64>,
    pub lifecycle: OpenItemLifecycle,
    /// Payment-hold axis — a held item takes no new allocations.
    pub hold_state: HoldState,
    pub hold_reason: Option<String>,
    pub hold_work_item_id: Option<Uuid>,
    /// Derived figures (the allocation events are the truth); the CHECK
    /// keeps the materialization honest.
    pub allocated_total: Decimal,
    pub open_amount: Decimal,
    pub event_seq: i64,
    pub settled_at: Option<DateTime<Utc>>,
    pub closed_at: Option<DateTime<Utc>>,
    pub closed_command_id: Option<Uuid>,
    pub close_kind: Option<CloseKind>,
    pub created_command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
    pub updated_at: Option<DateTime<Utc>>,
    pub row_version: i64,
}

/// One `ap_settlement_sources` row.
#[derive(Debug, Clone, PartialEq)]
pub struct SettlementSource {
    pub settlement_id: Uuid,
    pub entity_id: Uuid,
    pub kind: SettlementKind,
    /// The settlement lane's stable identity: payment reference, debit
    /// note header id, write-off key, or the voided document id.
    pub source_ref: String,
    pub party_id: Uuid,
    pub book_id: Option<Uuid>,
    pub currency: String,
    pub declared_total: Decimal,
    pub allocated_total: Decimal,
    pub residual: Decimal,
    pub accounting_date: AccountingDate,
    pub journal_id: Option<Uuid>,
    /// A declared payment's payee pin — applies re-verify the current
    /// revision so a bank-detail move blocks further allocation.
    pub beneficiary_id: Option<Uuid>,
    pub beneficiary_revision: Option<i64>,
    pub lifecycle: SettlementLifecycle,
    pub created_command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
    pub row_version: i64,
}

/// One `ap_allocation_events` row — the truth for every balance figure.
#[derive(Debug, Clone, PartialEq)]
pub struct AllocationEvent {
    pub allocation_id: Uuid,
    pub entity_id: Uuid,
    pub open_item_id: Uuid,
    pub settlement_id: Uuid,
    pub seq: i64,
    pub kind: AllocationKind,
    pub amount: Decimal,
    pub currency: String,
    pub accounting_date: AccountingDate,
    pub payment_id: Option<Uuid>,
    pub journal_id: Option<Uuid>,
    pub reverses_allocation_id: Option<Uuid>,
    pub command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
}

/// One `ap_open_item_events` row — the item's ordered lifecycle spine.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenItemEvent {
    pub event_id: Uuid,
    pub entity_id: Uuid,
    pub open_item_id: Uuid,
    pub seq: i64,
    pub kind: ItemEventKind,
    pub detail: serde_json::Value,
    pub allocation_id: Option<Uuid>,
    pub command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
}

// ---------------------------------------------------------------------------
// Command specs
// ---------------------------------------------------------------------------

/// `payables.bill.register` input — register a received bill against its
/// vendor party + vendor-supplied reference.
#[derive(Debug, Clone)]
pub struct RegisterSpec {
    /// The DRAFT commercial document of kind `Bill` carrying the bill's
    /// lines/amounts.
    pub header_id: Uuid,
    /// The vendor's own document reference (invoice number).
    pub vendor_reference: String,
    /// The vendor's invoice date — anchors the due schedule at post.
    pub vendor_invoice_date: AccountingDate,
    /// The uploaded source bill — an evidence object id.
    pub evidence_id: Option<Uuid>,
    /// Payee pin for the bound post approval (optional).
    pub beneficiary_id: Option<Uuid>,
    /// Explicit reviewer-driven override: register despite a same
    /// vendor+reference collision (the parked conflict's resolution path).
    pub allow_ref_collision: bool,
}

/// `payables.bill.submit` input — request the bound post approval.
#[derive(Debug, Clone)]
pub struct SubmitSpec {
    pub bill_id: Uuid,
    /// The accounting date the post intends — bound into the approval.
    pub accounting_date: AccountingDate,
}

/// `payables.bill.decide` input — the approver's typed decision.
#[derive(Debug, Clone)]
pub struct DecideSpec {
    pub bill_id: Uuid,
    /// `APPROVE` or `REJECT`.
    pub decision: String,
    pub reason: Option<String>,
}

/// `payables.bill.post` input — issue the bound draft + open the payable.
#[derive(Debug, Clone)]
pub struct PostSpec {
    pub bill_id: Uuid,
    /// The commercial document the bill registered — supplied by the
    /// caller so the bound post material is derivable without a read;
    /// must equal `bill.header_id`.
    pub header_id: Uuid,
    /// The bill's book — declares the posting scope up front; must match.
    pub book_id: Uuid,
    /// Must equal the date the approval bound (`planned_accounting_date`).
    pub accounting_date: AccountingDate,
    /// The document `row_version` the approval bound (lost-update gate —
    /// the post only lands on the exact draft version the approver saw).
    pub expected_version: i64,
}

/// `payables.bill.cancel` input — discard the intake before posting.
#[derive(Debug, Clone)]
pub struct CancelSpec {
    pub bill_id: Uuid,
    pub reason: String,
}

/// `payables.bill.resolve_duplicate` input — the reviewer's decision on a
/// suspect bill. `CONFIRM` terminalizes the bill as `DUPLICATE`;
/// `LEGITIMATE` marks the flag `OVERRIDDEN` and clears the review.
#[derive(Debug, Clone)]
pub struct ResolveDuplicateSpec {
    pub bill_id: Uuid,
    /// `CONFIRM` or `LEGITIMATE`.
    pub decision: String,
    pub reason: Option<String>,
}

/// `payables.open_item.materialize` input.
#[derive(Debug, Clone)]
pub struct MaterializeSpec {
    pub header_id: Uuid,
}

/// Which settlement counterpart an apply command draws from. PAYMENT
/// carries the declared outgoing fact (money journal is C05's); a
/// DEBIT_NOTE resolves to the issued vendor credit header lazily.
#[derive(Debug, Clone)]
pub enum SettlementSourceSpec {
    Payment {
        source_ref: String,
        declared_total: Decimal,
        accounting_date: AccountingDate,
        /// Optional payee pin — the declared payment's beneficiary detail
        /// revision at declaration; later applies re-verify it.
        beneficiary_id: Option<Uuid>,
    },
    DebitNote {
        debit_header_id: Uuid,
    },
}

/// One target of an apply: allocate `amount` of the settlement's residual
/// onto `open_item_id`.
#[derive(Debug, Clone)]
pub struct ApplyTarget {
    pub open_item_id: Uuid,
    pub amount: Decimal,
}

/// `payables.allocation.apply` input.
#[derive(Debug, Clone)]
pub struct ApplySpec {
    pub source: SettlementSourceSpec,
    pub targets: Vec<ApplyTarget>,
}

/// `payables.allocation.reverse` input. `book_id`/`accounting_date`
/// declare the posting scope up front — reversing a write-off commits a
/// mirrored journal inside the same command.
#[derive(Debug, Clone)]
pub struct ReverseSpec {
    pub allocation_id: Uuid,
    pub book_id: Uuid,
    pub accounting_date: AccountingDate,
}

/// `payables.open_item.write_off` input — posts
/// `DR AP control / CR revenue-default` for the residual (vendor debt
/// relief as income) and moves the item to `WRITTEN_OFF`.
#[derive(Debug, Clone)]
pub struct WriteOffSpec {
    pub open_item_id: Uuid,
    pub book_id: Uuid,
    pub accounting_date: AccountingDate,
    pub reason: String,
}

/// `payables.open_item.hold` input — places the payment hold and raises
/// the payables review WorkItem.
#[derive(Debug, Clone)]
pub struct HoldSpec {
    pub open_item_id: Uuid,
    pub reason: String,
    pub due_at: Option<DateTime<Utc>>,
}

/// `payables.open_item.release_hold` input — releases the hold axis and
/// resolves the review WorkItems in the same commit.
#[derive(Debug, Clone)]
pub struct ReleaseHoldSpec {
    pub open_item_id: Uuid,
    pub resolution: String,
}

/// `payables.open_item.close` input — manual close only when the
/// residual is fully allocated; voided documents close through the
/// VOID_ABSORB path which materializes the residual absorption first.
#[derive(Debug, Clone)]
pub struct CloseSpec {
    pub open_item_id: Uuid,
    pub reason: String,
}
