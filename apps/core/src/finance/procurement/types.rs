//! Procurement row/value types — the commitment-side aggregates of the
//! requisition → reservation → PO → receipt chain (handoff §13.2).
//!
//! Vocabularies are VARCHAR+CHECK at the database layer; here they are
//! `as_str`/`parse` enums so a stored value outside the reviewed set is
//! a decode failure, never a silent pass.

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use uuid::Uuid;

use crate::finance::context::AccountingDate;

// ---------------------------------------------------------------------------
// Budgets — the single spend authority (§13.2: no parallel authorities)
// ---------------------------------------------------------------------------

/// Enforcement behaviour when a draw exceeds remaining headroom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetEnforcement {
    /// The draw is refused: `INSUFFICIENT_RESIDUAL` + a required WorkItem.
    Hard,
    /// The draw proceeds; `remaining` goes negative and stays visible.
    Soft,
    /// The draw proceeds; advisory — same accounting as `Soft`, distinct
    /// posture for reporting.
    Advisory,
}

impl BudgetEnforcement {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Hard => "HARD",
            Self::Soft => "SOFT",
            Self::Advisory => "ADVISORY",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "HARD" => Some(Self::Hard),
            "SOFT" => Some(Self::Soft),
            "ADVISORY" => Some(Self::Advisory),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetLifecycle {
    Active,
    /// Frozen: only `RELEASE` transitions still post — existing holds
    /// drain back to headroom; nothing new draws.
    Closed,
}

impl BudgetLifecycle {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Active => "ACTIVE",
            Self::Closed => "CLOSED",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "ACTIVE" => Some(Self::Active),
            "CLOSED" => Some(Self::Closed),
            _ => None,
        }
    }
}

/// Budget-pipeline stage identifiers — the mutually-exclusive buckets a
/// committed currency unit occupies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetStage {
    Reserved,
    Committed,
    Accrued,
    Invoiced,
    Paid,
    /// Disposal counter — money returned to headroom, never re-counted
    /// in the pipeline.
    Released,
}

impl BudgetStage {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Reserved => "RESERVED",
            Self::Committed => "COMMITTED",
            Self::Accrued => "ACCRUED",
            Self::Invoiced => "INVOICED",
            Self::Paid => "PAID",
            Self::Released => "RELEASED",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "RESERVED" => Some(Self::Reserved),
            "COMMITTED" => Some(Self::Committed),
            "ACCRUED" => Some(Self::Accrued),
            "INVOICED" => Some(Self::Invoiced),
            "PAID" => Some(Self::Paid),
            "RELEASED" => Some(Self::Released),
            _ => None,
        }
    }
}

/// The stage-transition vocabulary of `proc_budget_events`. Every event
/// moves `amount` between exactly two stage buckets (or draws from
/// available headroom when `from_stage` is NULL).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetEventKind {
    /// available → reserved (requisition approval).
    Reserve,
    /// available → committed (standalone PO approval).
    Commit,
    /// reserved → released (reservation released without commitment —
    /// requisition cancel, or PO approval absorbing a reservation: the
    /// reserved hold ends and the PO's `Commit` event begins).
    Release,
    /// committed → accrued (posted receipt/return lines).
    Accrue,
    /// accrued → committed (posted returns of un-billed quantities).
    Unaccrue,
    /// accrued → invoiced (`mark_billed` — the O04 bill-side hook).
    Invoice,
    /// invoiced → paid (`mark_paid` — the C05 settlement-side hook).
    Pay,
}

impl BudgetEventKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Reserve => "RESERVE",
            Self::Commit => "COMMIT",
            Self::Release => "RELEASE",
            Self::Accrue => "ACCRUE",
            Self::Unaccrue => "UNACCRUE",
            Self::Invoice => "INVOICE",
            Self::Pay => "PAY",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "RESERVE" => Some(Self::Reserve),
            "COMMIT" => Some(Self::Commit),
            "RELEASE" => Some(Self::Release),
            "ACCRUE" => Some(Self::Accrue),
            "UNACCRUE" => Some(Self::Unaccrue),
            "INVOICE" => Some(Self::Invoice),
            "PAY" => Some(Self::Pay),
            _ => None,
        }
    }

    /// The (from, to) stage pair this event kind moves. `None` for
    /// `from` = available headroom.
    pub fn stages(&self) -> (Option<BudgetStage>, BudgetStage) {
        match self {
            Self::Reserve => (None, BudgetStage::Reserved),
            Self::Commit => (None, BudgetStage::Committed),
            Self::Release => (None, BudgetStage::Released), // from set at call site
            Self::Accrue => (Some(BudgetStage::Committed), BudgetStage::Accrued),
            Self::Unaccrue => (Some(BudgetStage::Accrued), BudgetStage::Committed),
            Self::Invoice => (Some(BudgetStage::Accrued), BudgetStage::Invoiced),
            Self::Pay => (Some(BudgetStage::Invoiced), BudgetStage::Paid),
        }
    }
}

// ---------------------------------------------------------------------------
// Requisitions
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequisitionLifecycle {
    Draft,
    /// Approval requested (or parked on an approved-but-underfunded
    /// reservation — the budget-shortfall WorkItem carries that state).
    Submitted,
    /// Approved and (when budgeted) holding a reservation.
    Approved,
    Rejected,
    Cancelled,
    /// Converted into a purchase order — terminal; `converted_po_id`
    /// names it.
    Converted,
}

impl RequisitionLifecycle {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Draft => "DRAFT",
            Self::Submitted => "SUBMITTED",
            Self::Approved => "APPROVED",
            Self::Rejected => "REJECTED",
            Self::Cancelled => "CANCELLED",
            Self::Converted => "CONVERTED",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "DRAFT" => Some(Self::Draft),
            "SUBMITTED" => Some(Self::Submitted),
            "APPROVED" => Some(Self::Approved),
            "REJECTED" => Some(Self::Rejected),
            "CANCELLED" => Some(Self::Cancelled),
            "CONVERTED" => Some(Self::Converted),
            _ => None,
        }
    }
    pub fn is_terminal(&self) -> bool {
        matches!(self, Self::Rejected | Self::Cancelled | Self::Converted)
    }
}

/// What a line buys — goods (receivable/returnable) or services
/// (accepted, never returned).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    Goods,
    Service,
}

impl LineKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Goods => "GOODS",
            Self::Service => "SERVICE",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "GOODS" => Some(Self::Goods),
            "SERVICE" => Some(Self::Service),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequisitionEventKind {
    Created,
    Submitted,
    Approved,
    Rejected,
    Cancelled,
    Converted,
    /// An approval landed but the hard-limit reservation failed — the
    /// requisition parks SUBMITTED with an open shortfall WorkItem.
    BudgetDenied,
    /// A parked requisition re-attempted its reservation.
    ReserveRetried,
}

impl RequisitionEventKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Created => "CREATED",
            Self::Submitted => "SUBMITTED",
            Self::Approved => "APPROVED",
            Self::Rejected => "REJECTED",
            Self::Cancelled => "CANCELLED",
            Self::Converted => "CONVERTED",
            Self::BudgetDenied => "BUDGET_DENIED",
            Self::ReserveRetried => "RESERVE_RETRIED",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "CREATED" => Some(Self::Created),
            "SUBMITTED" => Some(Self::Submitted),
            "APPROVED" => Some(Self::Approved),
            "REJECTED" => Some(Self::Rejected),
            "CANCELLED" => Some(Self::Cancelled),
            "CONVERTED" => Some(Self::Converted),
            "BUDGET_DENIED" => Some(Self::BudgetDenied),
            "RESERVE_RETRIED" => Some(Self::ReserveRetried),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Purchase orders — the commitment aggregate (never an expense)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PoLifecycle {
    Draft,
    Submitted,
    /// Approved — budget committed; receipts may post against it.
    Approved,
    Rejected,
    /// Some but not all outstanding quantity received.
    PartiallyReceived,
    /// Every line's net-received reached its ordered quantity.
    Received,
    /// Terminal: outstanding drained and received amounts fully billed.
    Closed,
    /// Terminal: cancelled with nothing received and nothing billed.
    Cancelled,
}

impl PoLifecycle {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Draft => "DRAFT",
            Self::Submitted => "SUBMITTED",
            Self::Approved => "APPROVED",
            Self::Rejected => "REJECTED",
            Self::PartiallyReceived => "PARTIALLY_RECEIVED",
            Self::Received => "RECEIVED",
            Self::Closed => "CLOSED",
            Self::Cancelled => "CANCELLED",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "DRAFT" => Some(Self::Draft),
            "SUBMITTED" => Some(Self::Submitted),
            "APPROVED" => Some(Self::Approved),
            "REJECTED" => Some(Self::Rejected),
            "PARTIALLY_RECEIVED" => Some(Self::PartiallyReceived),
            "RECEIVED" => Some(Self::Received),
            "CLOSED" => Some(Self::Closed),
            "CANCELLED" => Some(Self::Cancelled),
            _ => None,
        }
    }
    /// Receipts post only while a commitment is open.
    pub fn is_receivable(&self) -> bool {
        matches!(
            self,
            Self::Approved | Self::PartiallyReceived | Self::Received
        )
    }
}

/// Coverage of net-received quantities by downstream bills — the axis
/// O04's matching drives through `mark_billed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BillingState {
    None,
    Partial,
    Full,
}

impl BillingState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::None => "NONE",
            Self::Partial => "PARTIAL",
            Self::Full => "FULL",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "NONE" => Some(Self::None),
            "PARTIAL" => Some(Self::Partial),
            "FULL" => Some(Self::Full),
            _ => None,
        }
    }
}

/// A PO line's over-receipt review state — set when a receipt breaches
/// the line's receivable ceiling, resolved by `receipt.decide_tolerance`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BreachState {
    None,
    Flagged,
    Approved,
    Rejected,
}

impl BreachState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::None => "NONE",
            Self::Flagged => "FLAGGED",
            Self::Approved => "APPROVED",
            Self::Rejected => "REJECTED",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "NONE" => Some(Self::None),
            "FLAGGED" => Some(Self::Flagged),
            "APPROVED" => Some(Self::Approved),
            "REJECTED" => Some(Self::Rejected),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PoEventKind {
    Created,
    Submitted,
    Approved,
    Rejected,
    ReceiptPosted,
    ReturnPosted,
    Received,
    Closed,
    Cancelled,
    Billed,
    Paid,
    /// A receipt breached a line's receivable ceiling — parked for
    /// tolerance review.
    ToleranceFlagged,
    /// The parked receipt's review resolved.
    ToleranceResolved,
    /// An approval landed but the hard-limit commitment failed — the PO
    /// parks SUBMITTED with an open shortfall WorkItem.
    BudgetDenied,
    /// A parked PO re-attempted its commitment.
    CommitRetried,
}

impl PoEventKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Created => "CREATED",
            Self::Submitted => "SUBMITTED",
            Self::Approved => "APPROVED",
            Self::Rejected => "REJECTED",
            Self::ReceiptPosted => "RECEIPT_POSTED",
            Self::ReturnPosted => "RETURN_POSTED",
            Self::Received => "RECEIVED",
            Self::Closed => "CLOSED",
            Self::Cancelled => "CANCELLED",
            Self::Billed => "BILLED",
            Self::Paid => "PAID",
            Self::ToleranceFlagged => "TOLERANCE_FLAGGED",
            Self::ToleranceResolved => "TOLERANCE_RESOLVED",
            Self::BudgetDenied => "BUDGET_DENIED",
            Self::CommitRetried => "COMMIT_RETRIED",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "CREATED" => Some(Self::Created),
            "SUBMITTED" => Some(Self::Submitted),
            "APPROVED" => Some(Self::Approved),
            "REJECTED" => Some(Self::Rejected),
            "RECEIPT_POSTED" => Some(Self::ReceiptPosted),
            "RETURN_POSTED" => Some(Self::ReturnPosted),
            "RECEIVED" => Some(Self::Received),
            "CLOSED" => Some(Self::Closed),
            "CANCELLED" => Some(Self::Cancelled),
            "BILLED" => Some(Self::Billed),
            "PAID" => Some(Self::Paid),
            "TOLERANCE_FLAGGED" => Some(Self::ToleranceFlagged),
            "TOLERANCE_RESOLVED" => Some(Self::ToleranceResolved),
            "BUDGET_DENIED" => Some(Self::BudgetDenied),
            "COMMIT_RETRIED" => Some(Self::CommitRetried),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Receipts — goods receipts / service acceptances / returns
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiptDocKind {
    /// Goods received / services accepted (per line kind).
    Receipt,
    /// Goods returned to the vendor — unwinds received quantity.
    Return,
}

impl ReceiptDocKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Receipt => "RECEIPT",
            Self::Return => "RETURN",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "RECEIPT" => Some(Self::Receipt),
            "RETURN" => Some(Self::Return),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiptLifecycle {
    /// Quantities and budget accrual applied.
    Posted,
    /// A line breached its receivable ceiling — recorded, nothing
    /// applied, awaiting `receipt.decide_tolerance`.
    PendingTolerance,
    /// Tolerance review rejected the document — terminal, no
    /// quantities ever moved for it.
    Rejected,
}

impl ReceiptLifecycle {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Posted => "POSTED",
            Self::PendingTolerance => "PENDING_TOLERANCE",
            Self::Rejected => "REJECTED",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "POSTED" => Some(Self::Posted),
            "PENDING_TOLERANCE" => Some(Self::PendingTolerance),
            "REJECTED" => Some(Self::Rejected),
            _ => None,
        }
    }
}

/// The physical meaning of a receipt line: goods received, a service
/// accepted, or goods sent back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiptLineKind {
    GoodsReceipt,
    ServiceAcceptance,
    GoodsReturn,
}

impl ReceiptLineKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::GoodsReceipt => "GOODS_RECEIPT",
            Self::ServiceAcceptance => "SERVICE_ACCEPTANCE",
            Self::GoodsReturn => "GOODS_RETURN",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "GOODS_RECEIPT" => Some(Self::GoodsReceipt),
            "SERVICE_ACCEPTANCE" => Some(Self::ServiceAcceptance),
            "GOODS_RETURN" => Some(Self::GoodsReturn),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiptEventKind {
    Recorded,
    Posted,
    PendingTolerance,
    Approved,
    Rejected,
}

impl ReceiptEventKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Recorded => "RECORDED",
            Self::Posted => "POSTED",
            Self::PendingTolerance => "PENDING_TOLERANCE",
            Self::Approved => "APPROVED",
            Self::Rejected => "REJECTED",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "RECORDED" => Some(Self::Recorded),
            "POSTED" => Some(Self::Posted),
            "PENDING_TOLERANCE" => Some(Self::PendingTolerance),
            "APPROVED" => Some(Self::Approved),
            "REJECTED" => Some(Self::Rejected),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Row mirrors
// ---------------------------------------------------------------------------

/// `proc_budgets` — the single budget authority. `remaining` is derived
/// (`limit − Σ(pipeline)`), never stored.
#[derive(Debug, Clone)]
pub struct Budget {
    pub budget_id: Uuid,
    pub entity_id: Uuid,
    pub book_id: Option<Uuid>,
    pub name: String,
    pub currency: String,
    pub enforcement: BudgetEnforcement,
    pub period_start: AccountingDate,
    pub period_end: AccountingDate,
    pub limit_amount: Decimal,
    pub reserved: Decimal,
    pub committed: Decimal,
    pub accrued: Decimal,
    pub invoiced: Decimal,
    pub paid: Decimal,
    pub released: Decimal,
    pub lifecycle: BudgetLifecycle,
    pub event_seq: i64,
    pub created_command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
    pub updated_at: Option<DateTime<Utc>>,
    pub row_version: i64,
}

impl Budget {
    /// Headroom = limit − Σ(in-flight stages). Released is a disposal
    /// counter, not a stage — it never subtracts twice.
    pub fn remaining(&self) -> Decimal {
        self.limit_amount
            - (self.reserved + self.committed + self.accrued + self.invoiced + self.paid)
    }

    /// Lifetime-consumed = pipeline + released (each unit counted once).
    pub fn consumed(&self) -> Decimal {
        self.reserved + self.committed + self.accrued + self.invoiced + self.paid + self.released
    }

    /// Forecast — what is still expected to hit the books: committed
    /// plus accrued. Derived, never stored.
    pub fn forecast(&self) -> Decimal {
        self.committed + self.accrued
    }
}

/// `proc_budget_events` — one append-only stage transition.
#[derive(Debug, Clone)]
pub struct BudgetEvent {
    pub event_id: Uuid,
    pub entity_id: Uuid,
    pub budget_id: Uuid,
    pub seq: i64,
    pub kind: BudgetEventKind,
    pub from_stage: Option<String>,
    pub to_stage: String,
    pub amount: Decimal,
    pub currency: String,
    pub source_kind: String,
    pub source_id: String,
    pub dedupe_key: String,
    pub detail: Option<serde_json::Value>,
    pub command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone)]
pub struct Requisition {
    pub requisition_id: Uuid,
    pub entity_id: Uuid,
    pub book_id: Option<Uuid>,
    pub budget_id: Option<Uuid>,
    /// Preferred vendor (nullable — may be decided at PO time).
    pub party_id: Option<Uuid>,
    pub requester_id: Uuid,
    pub requester_kind: String,
    pub currency: String,
    pub estimated_total: Decimal,
    pub needed_by: Option<AccountingDate>,
    pub justification: Option<String>,
    pub lifecycle: RequisitionLifecycle,
    pub approval_id: Option<Uuid>,
    pub request_nonce: i64,
    /// The amount currently held in the budget's `reserved` stage for
    /// this requisition (mirror of the event journal, kept on the row
    /// so conversions/cancels know exactly what to release).
    pub reserved_amount: Decimal,
    pub converted_po_id: Option<Uuid>,
    pub event_seq: i64,
    pub created_command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
    pub updated_at: Option<DateTime<Utc>>,
    pub row_version: i64,
}

#[derive(Debug, Clone)]
pub struct RequisitionLine {
    pub requisition_line_id: Uuid,
    pub entity_id: Uuid,
    pub requisition_id: Uuid,
    pub seq: i32,
    pub line_kind: LineKind,
    pub description: String,
    pub catalog_item_id: Option<Uuid>,
    pub uom_code: Option<String>,
    pub quantity: Decimal,
    pub estimated_unit_price: Decimal,
    pub account_id: Option<Uuid>,
    pub dimension_set_id: Option<Uuid>,
}

#[derive(Debug, Clone)]
pub struct RequisitionEvent {
    pub event_id: Uuid,
    pub entity_id: Uuid,
    pub requisition_id: Uuid,
    pub seq: i64,
    pub kind: RequisitionEventKind,
    pub detail: Option<serde_json::Value>,
    pub command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone)]
pub struct PurchaseOrder {
    pub po_id: Uuid,
    pub entity_id: Uuid,
    pub book_id: Option<Uuid>,
    /// The requisition this PO converted from (None = standalone).
    pub requisition_id: Option<Uuid>,
    pub party_id: Uuid,
    pub budget_id: Option<Uuid>,
    /// Optional caller-supplied external reference (dedupe anchor).
    pub po_ref: Option<String>,
    pub po_ref_norm: Option<String>,
    pub currency: String,
    /// Σ line extended amounts — the commitment basis.
    pub committed_total: Decimal,
    /// Amount currently held in the budget's `committed` stage.
    pub committed_amount: Decimal,
    pub lifecycle: PoLifecycle,
    pub billing_state: BillingState,
    pub approval_id: Option<Uuid>,
    pub request_nonce: i64,
    pub closed_at: Option<DateTime<Utc>>,
    pub closed_command_id: Option<Uuid>,
    pub event_seq: i64,
    pub created_command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
    pub updated_at: Option<DateTime<Utc>>,
    pub row_version: i64,
}

#[derive(Debug, Clone)]
pub struct PoLine {
    pub po_line_id: Uuid,
    pub entity_id: Uuid,
    pub po_id: Uuid,
    /// The requisition line this PO line converted from.
    pub requisition_line_id: Option<Uuid>,
    pub seq: i32,
    pub line_kind: LineKind,
    pub description: String,
    pub catalog_item_id: Option<Uuid>,
    pub uom_code: Option<String>,
    pub ordered_qty: Decimal,
    pub unit_price: Decimal,
    /// `ordered_qty × unit_price` under the locked rounding policy.
    pub extended_amount: Decimal,
    pub received_qty: Decimal,
    pub returned_qty: Decimal,
    pub billed_qty: Decimal,
    /// Commitment-basis value billed (`billed_qty × unit_price` cumulative).
    pub billed_value: Decimal,
    /// Commitment-basis value paid (driven by `mark_paid`).
    pub paid_value: Decimal,
    pub cancelled_qty: Decimal,
    /// Tolerance percent, e.g. `5.000000` = 5%.
    pub over_tolerance_pct: Decimal,
    /// The hard bound on `received_qty`: `ordered × (1 + tol/100)` at
    /// insert; raised to the approved quantity by a tolerance approval.
    pub receivable_ceiling: Decimal,
    pub breach_state: BreachState,
    pub breach_work_item_id: Option<Uuid>,
    pub account_id: Option<Uuid>,
    pub dimension_set_id: Option<Uuid>,
    pub row_version: i64,
}

impl PoLine {
    /// Net goods/services still held at the vendor→buyer boundary.
    pub fn net_received(&self) -> Decimal {
        self.received_qty - self.returned_qty
    }
    /// Quantity still awaiting receipt or cancellation — never negative
    /// (an over-received line has zero outstanding).
    pub fn outstanding(&self) -> Decimal {
        (self.ordered_qty - self.net_received() - self.cancelled_qty).max(Decimal::ZERO)
    }
    /// All activity on this line is settled (or explicitly cancelled).
    pub fn is_resolved(&self) -> bool {
        self.outstanding().is_zero() && self.billed_qty >= self.net_received()
    }
}

#[derive(Debug, Clone)]
pub struct PoEvent {
    pub event_id: Uuid,
    pub entity_id: Uuid,
    pub po_id: Uuid,
    pub seq: i64,
    pub kind: PoEventKind,
    pub detail: Option<serde_json::Value>,
    pub command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone)]
pub struct Receipt {
    pub receipt_id: Uuid,
    pub entity_id: Uuid,
    pub po_id: Uuid,
    pub doc_kind: ReceiptDocKind,
    /// The vendor delivery note / GRN / return note reference.
    pub receipt_ref: String,
    pub ref_norm: String,
    pub doc_date: AccountingDate,
    pub recorded_by_id: Uuid,
    pub recorded_by_kind: String,
    pub lifecycle: ReceiptLifecycle,
    pub tolerance_work_item_id: Option<Uuid>,
    pub evidence_id: Option<Uuid>,
    pub decided_by_id: Option<Uuid>,
    pub decided_at: Option<DateTime<Utc>>,
    pub decided_command_id: Option<Uuid>,
    pub event_seq: i64,
    pub created_command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
    pub updated_at: Option<DateTime<Utc>>,
    pub row_version: i64,
}

#[derive(Debug, Clone)]
pub struct ReceiptLine {
    pub receipt_line_id: Uuid,
    pub entity_id: Uuid,
    pub receipt_id: Uuid,
    pub po_line_id: Uuid,
    pub seq: i32,
    pub kind: ReceiptLineKind,
    pub quantity: Decimal,
    /// Commitment basis at record time (the PO line's unit price).
    pub unit_price: Decimal,
    pub value_amount: Decimal,
}

#[derive(Debug, Clone)]
pub struct ReceiptEvent {
    pub event_id: Uuid,
    pub entity_id: Uuid,
    pub receipt_id: Uuid,
    pub seq: i64,
    pub kind: ReceiptEventKind,
    pub detail: Option<serde_json::Value>,
    pub command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
}

// ---------------------------------------------------------------------------
// Command specs
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct BudgetCreateSpec {
    pub name: String,
    /// None = entity-wide budget.
    pub book_id: Option<Uuid>,
    pub currency: String,
    pub enforcement: String,
    pub period_start: AccountingDate,
    pub period_end: AccountingDate,
    pub limit_amount: Decimal,
}

#[derive(Debug, Clone)]
pub struct BudgetCloseSpec {
    pub budget_id: Uuid,
}

#[derive(Debug, Clone)]
pub struct RequisitionLineSpec {
    pub line_kind: String,
    pub description: String,
    pub catalog_item_id: Option<Uuid>,
    pub uom_code: Option<String>,
    pub quantity: Decimal,
    pub estimated_unit_price: Decimal,
    pub account_id: Option<Uuid>,
    pub dimension_set_id: Option<Uuid>,
}

#[derive(Debug, Clone)]
pub struct RequisitionCreateSpec {
    pub book_id: Option<Uuid>,
    pub budget_id: Option<Uuid>,
    pub party_id: Option<Uuid>,
    pub currency: String,
    pub needed_by: Option<AccountingDate>,
    pub justification: Option<String>,
    pub lines: Vec<RequisitionLineSpec>,
}

#[derive(Debug, Clone)]
pub struct RequisitionSubmitSpec {
    pub requisition_id: Uuid,
}

#[derive(Debug, Clone)]
pub struct RequisitionDecideSpec {
    pub requisition_id: Uuid,
    /// `APPROVE` or `REJECT`.
    pub decision: String,
    pub reason: Option<String>,
}

#[derive(Debug, Clone)]
pub struct RequisitionCancelSpec {
    pub requisition_id: Uuid,
    pub reason: Option<String>,
}

#[derive(Debug, Clone)]
pub struct RequisitionRetrySpec {
    pub requisition_id: Uuid,
}

#[derive(Debug, Clone)]
pub struct PoLineSpec {
    /// For converted POs: the requisition line this line carries.
    pub requisition_line_id: Option<Uuid>,
    pub line_kind: String,
    pub description: String,
    pub catalog_item_id: Option<Uuid>,
    pub uom_code: Option<String>,
    pub ordered_qty: Decimal,
    pub unit_price: Decimal,
    /// Over-receipt tolerance in percent (`5.000000` = 5%).
    pub over_tolerance_pct: Decimal,
    pub account_id: Option<Uuid>,
    pub dimension_set_id: Option<Uuid>,
}

#[derive(Debug, Clone)]
pub struct PoCreateSpec {
    pub book_id: Option<Uuid>,
    pub party_id: Uuid,
    /// None → inferred from nothing (standalone POs carry their own
    /// budget binding or none).
    pub budget_id: Option<Uuid>,
    pub currency: String,
    pub po_ref: Option<String>,
    pub lines: Vec<PoLineSpec>,
}

#[derive(Debug, Clone)]
pub struct RequisitionConvertSpec {
    pub requisition_id: Uuid,
    /// The vendor the commitment is placed with.
    pub party_id: Uuid,
    /// Must cover every requisition line exactly once.
    pub lines: Vec<PoLineSpec>,
}

#[derive(Debug, Clone)]
pub struct PoSubmitSpec {
    pub po_id: Uuid,
}

#[derive(Debug, Clone)]
pub struct PoDecideSpec {
    pub po_id: Uuid,
    /// `APPROVE` or `REJECT`.
    pub decision: String,
    pub reason: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PoCancelLineSpec {
    pub po_line_id: Uuid,
    /// Quantity to release; clamped domain-side to the line's
    /// outstanding.
    pub cancel_qty: Decimal,
}

#[derive(Debug, Clone)]
pub struct PoCancelSpec {
    pub po_id: Uuid,
    /// Empty = cancel all outstanding on every line.
    pub lines: Vec<PoCancelLineSpec>,
    pub reason: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PoRetryCommitSpec {
    pub po_id: Uuid,
}

#[derive(Debug, Clone)]
pub struct ReceiptLineSpec {
    pub po_line_id: Uuid,
    pub quantity: Decimal,
}

#[derive(Debug, Clone)]
pub struct ReceiptRecordSpec {
    pub po_id: Uuid,
    /// `RECEIPT` or `RETURN`.
    pub doc_kind: String,
    /// The vendor's delivery note / GRN / return note reference — the
    /// dedupe identity with `po_id` + `doc_kind`.
    pub receipt_ref: String,
    pub doc_date: AccountingDate,
    pub evidence_id: Option<Uuid>,
    pub lines: Vec<ReceiptLineSpec>,
}

/// `procurement.receipt.receive` — record a goods receipt, service
/// acceptance or vendor return against a purchase order and, in the same
/// transaction, put its stock lines into stock and account for every other
/// line in GRNI. The receipt date is also the posting date.
#[derive(Debug, Clone)]
pub struct ReceiptReceiveSpec {
    pub record: ReceiptRecordSpec,
    /// The warehouse stock goes into (a receipt) or, optionally, comes out of
    /// (a return, which defaults to where the goods were put). Required for a
    /// receipt with a stock line.
    pub warehouse_id: Option<Uuid>,
    pub location_id: Option<Uuid>,
    pub book_id: Uuid,
    /// The GRNI account number. `None` takes the book's `GRNI` role account.
    pub grni_account_number: Option<String>,
    /// Takes what a returned stock line's cost differs from its order value.
    /// `None` takes the book's `STOCK_ADJUSTMENT` role account.
    pub stock_adjustment_account_number: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ReceiptToleranceDecideSpec {
    pub receipt_id: Uuid,
    /// `APPROVE` or `REJECT`.
    pub decision: String,
    pub reason: Option<String>,
}

#[derive(Debug, Clone)]
pub struct MarkBilledLineSpec {
    pub po_line_id: Uuid,
    /// Additional billed quantity (must be ≤ the line's un-billed
    /// net-received).
    pub billed_qty: Decimal,
}

#[derive(Debug, Clone)]
pub struct MarkBilledSpec {
    pub po_id: Uuid,
    /// The O04 matching/bill-side identity — the idempotency anchor for
    /// the stage move (e.g. the bill's header id).
    pub invoice_ref: String,
    pub lines: Vec<MarkBilledLineSpec>,
}

#[derive(Debug, Clone)]
pub struct MarkPaidLineSpec {
    pub po_line_id: Uuid,
    /// Paid amount on the commitment basis (must be ≤ billed − paid).
    pub paid_amount: Decimal,
}

#[derive(Debug, Clone)]
pub struct MarkPaidSpec {
    pub po_id: Uuid,
    /// The settlement-side identity (e.g. the payment record id).
    pub settlement_ref: String,
    pub lines: Vec<MarkPaidLineSpec>,
}
