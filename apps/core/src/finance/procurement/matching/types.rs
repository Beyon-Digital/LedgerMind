//! O04 row/spec vocabulary — the typed shape of every `proc_match_*`
//! table plus the command specs and outcomes the service surface
//! moves. Serde-free like the parent lane: payloads are
//! `serde_json::json!` values; specs are plain structs.

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use uuid::Uuid;

use crate::finance::context::AccountingDate;

use super::super::types::{
    BillingState, LineKind, PoLifecycle, ReceiptDocKind, ReceiptLifecycle, ReceiptLineKind,
};

/// The entity-wide policy scope: `book_id` stores this sentinel when
/// the tolerances apply to every book.
pub const ENTITY_WIDE_BOOK: Uuid = Uuid::nil();

// ---------------------------------------------------------------------------
// Enums (VARCHAR + CHECK at DDL level, mirroring the sibling lanes)
// ---------------------------------------------------------------------------

/// Match lifecycle. `PENDING_TOLERANCE` is the parked side state: the
/// apply observed an out-of-tolerance variance and parked behind a
/// required WorkItem until an approver decides. `APPLIED`/`REJECTED`
/// are terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchStatus {
    PendingTolerance,
    Applied,
    Rejected,
}

impl MatchStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::PendingTolerance => "PENDING_TOLERANCE",
            Self::Applied => "APPLIED",
            Self::Rejected => "REJECTED",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "PENDING_TOLERANCE" => Some(Self::PendingTolerance),
            "APPLIED" => Some(Self::Applied),
            "REJECTED" => Some(Self::Rejected),
            _ => None,
        }
    }
}

/// Two-way (PO↔bill — the adapter FIFO-allocates the line's posted
/// receipt quantity) vs three-way (PO↔receipt↔bill — the caller binds
/// named receipt lines explicitly).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchMode {
    TwoWay,
    ThreeWay,
}

impl MatchMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::TwoWay => "TWO_WAY",
            Self::ThreeWay => "THREE_WAY",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "TWO_WAY" => Some(Self::TwoWay),
            "THREE_WAY" => Some(Self::ThreeWay),
            _ => None,
        }
    }
}

/// Whether a match line's recorded variances sit inside the active
/// policy. `BREACH` is what parked the match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToleranceState {
    Within,
    Breach,
}

impl ToleranceState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Within => "WITHIN",
            Self::Breach => "BREACH",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "WITHIN" => Some(Self::Within),
            "BREACH" => Some(Self::Breach),
            _ => None,
        }
    }
}

/// Match journal kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchEventKind {
    Applied,
    Parked,
    ResolvedApprove,
    ResolvedReject,
}

impl MatchEventKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Applied => "APPLIED",
            Self::Parked => "PARKED",
            Self::ResolvedApprove => "RESOLVED_APPROVE",
            Self::ResolvedReject => "RESOLVED_REJECT",
        }
    }

    /// Decode the stored vocabulary; `None` on an unknown kind (the
    /// append-only table only ever carries these four).
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "APPLIED" => Some(Self::Applied),
            "PARKED" => Some(Self::Parked),
            "RESOLVED_APPROVE" => Some(Self::ResolvedApprove),
            "RESOLVED_REJECT" => Some(Self::ResolvedReject),
            _ => None,
        }
    }
}

/// Versioned-policy status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchPolicyStatus {
    Active,
    Superseded,
}

impl MatchPolicyStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Active => "ACTIVE",
            Self::Superseded => "SUPERSEDED",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "ACTIVE" => Some(Self::Active),
            "SUPERSEDED" => Some(Self::Superseded),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Rows
// ---------------------------------------------------------------------------

/// A `proc_match_policies` row — one ACTIVE revision per (entity, book
/// scope); a new set supersedes rather than mutates.
#[derive(Debug, Clone)]
pub struct MatchPolicy {
    pub policy_id: Uuid,
    pub entity_id: Uuid,
    /// `ENTITY_WIDE_BOOK` for entity scope.
    pub book_id: Uuid,
    pub revision: i64,
    pub status: MatchPolicyStatus,
    pub price_tolerance_pct: Decimal,
    pub qty_tolerance_pct: Decimal,
    pub created_command_id: Uuid,
    pub created_by_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
    pub row_version: i64,
}

/// A `proc_match_links` row — the match header per bill.
#[derive(Debug, Clone)]
pub struct MatchLink {
    pub match_id: Uuid,
    pub entity_id: Uuid,
    pub bill_id: Uuid,
    pub header_id: Uuid,
    pub book_id: Option<Uuid>,
    pub status: MatchStatus,
    pub work_item_id: Option<Uuid>,
    pub event_seq: i64,
    pub created_command_id: Uuid,
    pub decided_command_id: Option<Uuid>,
    pub decided_by_id: Option<Uuid>,
    pub created_at: Option<DateTime<Utc>>,
    pub updated_at: Option<DateTime<Utc>>,
    pub row_version: i64,
}

/// A `proc_match_lines` row — one bill line's binding + variance facts.
/// `billed_qty` is the quantity actually funded by posted receipts
/// (Σ consumptions of this line); `declared_qty` the invoice's claim.
#[derive(Debug, Clone)]
pub struct MatchLine {
    pub match_line_id: Uuid,
    pub entity_id: Uuid,
    pub match_id: Uuid,
    pub bill_line_id: Uuid,
    pub po_id: Uuid,
    pub po_line_id: Uuid,
    pub seq: i32,
    pub mode: MatchMode,
    pub declared_qty: Decimal,
    pub billed_qty: Decimal,
    pub qty_variance: Decimal,
    pub qty_variance_pct: Decimal,
    pub po_unit_price: Decimal,
    pub bill_unit_price: Decimal,
    pub price_variance: Decimal,
    pub price_variance_pct: Decimal,
    pub po_basis_amount: Decimal,
    pub bill_basis_amount: Decimal,
    pub tolerance_state: ToleranceState,
    pub proposed_allocations: serde_json::Value,
    pub row_version: i64,
}

/// A `proc_match_consumptions` row — the append-only receipt-line
/// consumption ledger. The double-billing guard lives here: a second
/// match computing availability reads these rows under the PO-line
/// `FOR UPDATE` lock.
#[derive(Debug, Clone)]
pub struct MatchConsumption {
    pub consumption_id: Uuid,
    pub entity_id: Uuid,
    pub match_id: Uuid,
    pub match_line_id: Uuid,
    pub receipt_line_id: Uuid,
    pub po_line_id: Uuid,
    pub seq: i32,
    pub qty: Decimal,
    pub unit_price: Decimal,
    pub receipt_value: Decimal,
    pub created_command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
}

/// A `proc_match_events` row.
#[derive(Debug, Clone)]
pub struct MatchEvent {
    pub event_id: Uuid,
    pub entity_id: Uuid,
    pub match_id: Uuid,
    pub seq: i64,
    pub kind: MatchEventKind,
    pub detail: Option<serde_json::Value>,
    pub command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
}

// ---------------------------------------------------------------------------
// Lean views of the lanes this adapter reads (never writes)
// ---------------------------------------------------------------------------

/// The bill fields matching needs from `ap_bills` (C04's row — read
/// and `FOR UPDATE`-locked, never written by this lane).
#[derive(Debug, Clone)]
pub struct BillView {
    pub bill_id: Uuid,
    pub entity_id: Uuid,
    pub header_id: Uuid,
    pub party_id: Uuid,
    pub book_id: Option<Uuid>,
    pub lifecycle: crate::finance::payables::types::BillLifecycle,
    pub currency: String,
    pub declared_total: Decimal,
    pub row_version: i64,
}

/// The commercial bill line fields matching compares against
/// (`commercial_lines_v2` — C02's row, read-only here).
#[derive(Debug, Clone)]
pub struct BillLineView {
    pub line_id: Uuid,
    pub header_id: Uuid,
    pub ordinal: i32,
    pub quantity: Decimal,
    pub unit_price: Decimal,
    pub net_amount: Decimal,
    pub extended: Decimal,
    pub account_id: Option<Uuid>,
    pub source_line_ref: Option<String>,
    pub description: String,
}

/// The PO fields matching gates on (`proc_purchase_orders`).
#[derive(Debug, Clone)]
pub struct PoView {
    pub po_id: Uuid,
    pub entity_id: Uuid,
    pub book_id: Option<Uuid>,
    pub party_id: Uuid,
    pub budget_id: Option<Uuid>,
    pub currency: String,
    pub lifecycle: PoLifecycle,
    pub billing_state: BillingState,
}

/// The PO line counters matching bounds consumption against
/// (`proc_po_lines`).
#[derive(Debug, Clone)]
pub struct PoLineView {
    pub po_line_id: Uuid,
    pub entity_id: Uuid,
    pub po_id: Uuid,
    pub seq: i32,
    pub line_kind: LineKind,
    pub ordered_qty: Decimal,
    pub unit_price: Decimal,
    pub received_qty: Decimal,
    pub returned_qty: Decimal,
    pub billed_qty: Decimal,
    pub cancelled_qty: Decimal,
}

impl PoLineView {
    /// Net goods held at the boundary — mirrors `PoLine::net_received`.
    pub fn net_received(&self) -> Decimal {
        self.received_qty - self.returned_qty
    }

    /// Quantity a new match may still consume.
    pub fn billable(&self) -> Decimal {
        (self.net_received() - self.billed_qty).max(Decimal::ZERO)
    }
}

/// A `proc_receipts` header view (lifecycle + doc kind gate funding).
#[derive(Debug, Clone)]
pub struct ReceiptView {
    pub receipt_id: Uuid,
    pub entity_id: Uuid,
    pub po_id: Uuid,
    pub doc_kind: ReceiptDocKind,
    pub lifecycle: ReceiptLifecycle,
    pub doc_date: AccountingDate,
    pub created_at: Option<DateTime<Utc>>,
}

/// A `proc_receipt_lines` view — only POSTED `GOODS_RECEIPT` /
/// `SERVICE_ACCEPTANCE` lines fund a match.
#[derive(Debug, Clone)]
pub struct ReceiptLineView {
    pub receipt_line_id: Uuid,
    pub entity_id: Uuid,
    pub receipt_id: Uuid,
    pub po_line_id: Uuid,
    pub seq: i32,
    pub kind: ReceiptLineKind,
    pub quantity: Decimal,
    pub unit_price: Decimal,
    pub value_amount: Decimal,
    /// The parent receipt's doc_date + created order — the FIFO key.
    pub receipt_doc_date: AccountingDate,
    pub receipt_created_at: Option<DateTime<Utc>>,
    pub receipt_lifecycle: ReceiptLifecycle,
}

// ---------------------------------------------------------------------------
// Command specs
// ---------------------------------------------------------------------------

/// `procurement.match.policy.set`.
#[derive(Debug, Clone)]
pub struct MatchPolicySpec {
    /// `None` declares entity-wide tolerances.
    pub book_id: Option<Uuid>,
    pub price_tolerance_pct: Decimal,
    pub qty_tolerance_pct: Decimal,
}

/// One three-way allocation inside an apply line — caller-named
/// receipt line + quantity.
#[derive(Debug, Clone)]
pub struct ReceiptAllocSpec {
    pub receipt_line_id: Uuid,
    pub qty: Decimal,
}

/// `procurement.match.apply` — one bill line's binding.
#[derive(Debug, Clone)]
pub struct MatchApplyLineSpec {
    pub bill_line_id: Uuid,
    pub po_line_id: Uuid,
    pub mode: MatchMode,
    /// THREE_WAY only — explicit receipt-line quantities. Two-way
    /// allocation is always FIFO over the PO line's posted receipts.
    pub allocations: Vec<ReceiptAllocSpec>,
}

/// `procurement.match.apply`.
#[derive(Debug, Clone)]
pub struct MatchApplySpec {
    pub bill_id: Uuid,
    pub lines: Vec<MatchApplyLineSpec>,
}

/// `procurement.match.decide` — the approver's resolution of a parked
/// tolerance match.
#[derive(Debug, Clone)]
pub struct MatchDecideSpec {
    pub match_id: Uuid,
    /// `APPROVE` or `REJECT`.
    pub decision: String,
    pub reason: Option<String>,
}

/// One line of `procurement.match.receive` — binds a posted goods
/// receipt line to the inventory item it folds into.
#[derive(Debug, Clone)]
pub struct StockReceiveLineSpec {
    pub receipt_line_id: Uuid,
    pub item_id: Uuid,
    pub location_id: Option<Uuid>,
    /// `None` folds at the item's base UOM.
    pub uom: Option<String>,
    /// `None` folds at the receipt line's PO-commitment price.
    pub unit_cost: Option<Decimal>,
}

/// `procurement.match.receive` — the procurement→inventory adapter:
/// folds a posted goods receipt's lines into stock bound to a
/// PURCHASE_RECEIPT source document (DR inventory / CR offset — GRNI).
/// Lines named in `accrue_only` are accrued to their purchase-order line's
/// account instead (DR line account / CR offset).
#[derive(Debug, Clone)]
pub struct StockReceiveSpec {
    pub receipt_id: Uuid,
    /// The warehouse the stock goes into. Required when `lines` is not
    /// empty; unused by a receipt with nothing to put into stock.
    pub warehouse_id: Option<Uuid>,
    pub book_id: Uuid,
    pub accounting_date: AccountingDate,
    /// The credit-side account number (GRNI/AP accrual).
    pub offset_account_number: String,
    /// Together with `accrue_only`, must cover every GOODS_RECEIPT line on
    /// the document exactly once.
    pub lines: Vec<StockReceiveLineSpec>,
    /// Receipt lines accrued without moving stock: goods that are not
    /// stock items, and service acceptances. Empty by default, which keeps
    /// every earlier caller unchanged.
    pub accrue_only: Vec<Uuid>,
}

/// The vendor-return half of the composite receipt command: a POSTED
/// `RETURN` document whose stock lines leave stock (`VENDOR_RETURN`) and
/// whose other lines reverse their accrual.
#[derive(Debug, Clone)]
pub struct StockReturnSpec {
    pub receipt_id: Uuid,
    /// Where returned stock comes from. `None` takes each line from the
    /// warehouse and location its goods were received into.
    pub warehouse_id: Option<Uuid>,
    pub location_id: Option<Uuid>,
    pub book_id: Uuid,
    pub accounting_date: AccountingDate,
    pub grni_account_number: String,
    /// Takes the difference between GRNI and the cost stock leaves at.
    /// Required when the return has a stock line.
    pub stock_adjustment_account_number: Option<String>,
}

// ---------------------------------------------------------------------------
// Outcomes / reads
// ---------------------------------------------------------------------------

/// `apply_match`/`decide_match` domain result.
#[derive(Debug)]
pub struct MatchOutcome {
    pub link: MatchLink,
    pub lines: Vec<MatchLine>,
    /// The tolerance WorkItem id while PENDING_TOLERANCE.
    pub work_item_id: Option<Uuid>,
}

/// `get_match` read — the link plus its lines and consumptions.
#[derive(Debug)]
pub struct MatchDetail {
    pub link: MatchLink,
    pub lines: Vec<MatchLine>,
    pub consumptions: Vec<MatchConsumption>,
}

/// The match-ledger tie-out (`procurement.match.tie_out`): reconciles
/// the receipt-side inventory accrual against the billed relief the
/// AP side produced — the figure GL GRNI must equal.
#[derive(Debug, Clone)]
pub struct MatchTieOut {
    pub book_id: Uuid,
    /// Σ net receipt value (posted goods receipts − returns) at
    /// PO-commitment basis.
    pub accrued_receipt_value: Decimal,
    /// Σ consumption receipt_value (billed at PO basis).
    pub billed_po_basis: Decimal,
    /// Σ consumption qty × bill unit price (billed at bill basis).
    pub billed_bill_basis: Decimal,
    /// `accrued − billed_po_basis` — the unbilled accrual.
    pub unbilled_accrual: Decimal,
    /// `accrued − billed_bill_basis` — what GL GRNI should carry.
    pub expected_grni_balance: Decimal,
    /// The GL balance on the GRNI account (credit − debit).
    pub gl_grni_balance: Decimal,
    pub agrees: bool,
}
