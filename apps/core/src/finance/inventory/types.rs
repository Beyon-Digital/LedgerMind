//! Inventory domain rows, enums, and command specs (handoff §13.3).
//!
//! The lane's aggregates:
//!
//! * `inv_items` / `inv_warehouses` / `inv_locations` — the stock master
//!   data; items carry their UOM, stock policy, and the three ledger
//!   accounts the lane posts against.
//! * `inv_stock_balances` — the lockable stock resource, one row per
//!   (entity, item, warehouse, location): exact non-negative physical +
//!   reserved quantities and the running weighted-average value.
//! * `inv_stock_movements` + `inv_valuation_layers` — the append-only
//!   event spine and the layer state each fold produced.
//! * `inv_reservations` — availability earmarks (`available =
//!   qty_physical - qty_reserved`).
//! * `inv_transfers` — in-transit quantity/value between warehouses.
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

/// Lifecycle for stock master data (items, warehouses, locations).
/// `INACTIVE` is terminal — deactivated resources refuse new movements.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResourceLifecycle {
    Active,
    Inactive,
}

impl ResourceLifecycle {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Active => "ACTIVE",
            Self::Inactive => "INACTIVE",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "ACTIVE" => Some(Self::Active),
            "INACTIVE" => Some(Self::Inactive),
            _ => None,
        }
    }
}

/// The stock-policy vocabulary. `NonNegative` is the only implemented
/// policy — an issue that would take a balance negative fails and
/// changes NEITHER stock nor ledger (the atomicity requirement).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StockPolicy {
    NonNegative,
}

impl StockPolicy {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::NonNegative => "NON_NEGATIVE",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "NON_NEGATIVE" => Some(Self::NonNegative),
            _ => None,
        }
    }
}

/// The costing-method vocabulary. `WeightedAverage` is the ONLY method —
/// the lane implements weighted-average costing exclusively; the
/// CHECK-bound column makes any other claim unrepresentable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CostingMethod {
    WeightedAverage,
}

impl CostingMethod {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::WeightedAverage => "WEIGHTED_AVERAGE",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "WEIGHTED_AVERAGE" => Some(Self::WeightedAverage),
            _ => None,
        }
    }
}

/// The movement-kind vocabulary on the append-only spine.
/// `TransferOut`/`TransferIn` are the dispatch/receive legs; `Adjust`
/// covers landed-cost and stock-take corrections via `AdjustmentKind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MovementKind {
    Receipt,
    ReturnReceipt,
    Issue,
    ReturnIssue,
    TransferOut,
    TransferIn,
    Adjust,
    /// Goods sent back to a vendor: outbound at stock cost, relieving GRNI.
    VendorReturn,
}

impl MovementKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Receipt => "RECEIPT",
            Self::ReturnReceipt => "RETURN_RECEIPT",
            Self::Issue => "ISSUE",
            Self::ReturnIssue => "RETURN_ISSUE",
            Self::TransferOut => "TRANSFER_OUT",
            Self::TransferIn => "TRANSFER_IN",
            Self::Adjust => "ADJUST",
            Self::VendorReturn => "VENDOR_RETURN",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "RECEIPT" => Some(Self::Receipt),
            "RETURN_RECEIPT" => Some(Self::ReturnReceipt),
            "ISSUE" => Some(Self::Issue),
            "RETURN_ISSUE" => Some(Self::ReturnIssue),
            "TRANSFER_OUT" => Some(Self::TransferOut),
            "TRANSFER_IN" => Some(Self::TransferIn),
            "ADJUST" => Some(Self::Adjust),
            "VENDOR_RETURN" => Some(Self::VendorReturn),
            _ => None,
        }
    }

    /// The priced-outbound kinds: movements costed AT the layer's
    /// weighted average at fold time. A later movement dated before the
    /// latest priced outbound would retro-change its cost basis — that
    /// is the backdate guard's freeze set.
    pub fn is_priced_outbound(&self) -> bool {
        matches!(
            self,
            Self::Issue | Self::ReturnIssue | Self::TransferOut | Self::VendorReturn
        )
    }
}

/// What an `ADJUST` movement folds. `Qty` corrects quantity at the
/// current layer cost (stock-take); `Value` corrects value at unchanged
/// quantity (landed cost); `QtyAndValue` applies both explicit deltas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdjustmentKind {
    Qty,
    Value,
    QtyAndValue,
}

impl AdjustmentKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Qty => "QTY",
            Self::Value => "VALUE",
            Self::QtyAndValue => "QTY_AND_VALUE",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "QTY" => Some(Self::Qty),
            "VALUE" => Some(Self::Value),
            "QTY_AND_VALUE" => Some(Self::QtyAndValue),
            _ => None,
        }
    }
}

/// Reservation lifecycle — `RELEASED` (the earmark was freed) and
/// `CONSUMED` (an issue drained it) are terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReservationState {
    Active,
    Released,
    Consumed,
}

impl ReservationState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Active => "ACTIVE",
            Self::Released => "RELEASED",
            Self::Consumed => "CONSUMED",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "ACTIVE" => Some(Self::Active),
            "RELEASED" => Some(Self::Released),
            "CONSUMED" => Some(Self::Consumed),
            _ => None,
        }
    }
}

/// Transfer lifecycle — goods are `IN_TRANSIT` between dispatch and the
/// last receipt; `COMPLETED`/`CANCELLED` are terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferState {
    InTransit,
    Completed,
    Cancelled,
}

impl TransferState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::InTransit => "IN_TRANSIT",
            Self::Completed => "COMPLETED",
            Self::Cancelled => "CANCELLED",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "IN_TRANSIT" => Some(Self::InTransit),
            "COMPLETED" => Some(Self::Completed),
            "CANCELLED" => Some(Self::Cancelled),
            _ => None,
        }
    }
}

/// The source-document kind vocabulary — the external origin a movement
/// or reservation binds to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceDocumentKind {
    PurchaseReceipt,
    SaleOrder,
    CustomerReturn,
    VendorReturn,
    Transfer,
    Adjustment,
    Manual,
}

impl SourceDocumentKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::PurchaseReceipt => "PURCHASE_RECEIPT",
            Self::SaleOrder => "SALE_ORDER",
            Self::CustomerReturn => "CUSTOMER_RETURN",
            Self::VendorReturn => "VENDOR_RETURN",
            Self::Transfer => "TRANSFER",
            Self::Adjustment => "ADJUSTMENT",
            Self::Manual => "MANUAL",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "PURCHASE_RECEIPT" => Some(Self::PurchaseReceipt),
            "SALE_ORDER" => Some(Self::SaleOrder),
            "CUSTOMER_RETURN" => Some(Self::CustomerReturn),
            "VENDOR_RETURN" => Some(Self::VendorReturn),
            "TRANSFER" => Some(Self::Transfer),
            "ADJUSTMENT" => Some(Self::Adjustment),
            "MANUAL" => Some(Self::Manual),
            _ => None,
        }
    }
}

/// Source-document lifecycle — `ARCHIVED` keeps the lineage but refuses
/// new bindings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceDocumentLifecycle {
    Active,
    Archived,
}

impl SourceDocumentLifecycle {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Active => "ACTIVE",
            Self::Archived => "ARCHIVED",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "ACTIVE" => Some(Self::Active),
            "ARCHIVED" => Some(Self::Archived),
            _ => None,
        }
    }
}

/// Reservation event kinds — the append-only earmark ledger.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReservationEventKind {
    Created,
    Released,
    Consumed,
}

impl ReservationEventKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Created => "CREATED",
            Self::Released => "RELEASED",
            Self::Consumed => "CONSUMED",
        }
    }
}

// ---------------------------------------------------------------------------
// Rows
// ---------------------------------------------------------------------------

/// A `inv_items` row — the stockable product master.
#[derive(Debug, Clone)]
pub struct Item {
    pub item_id: Uuid,
    pub entity_id: Uuid,
    pub sku: String,
    pub name: String,
    pub base_uom: String,
    pub stock_policy: StockPolicy,
    pub inventory_account_id: Uuid,
    pub cogs_account_id: Uuid,
    pub adjustment_account_id: Uuid,
    pub lifecycle: ResourceLifecycle,
    pub row_version: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// A `inv_warehouses` row.
#[derive(Debug, Clone)]
pub struct Warehouse {
    pub warehouse_id: Uuid,
    pub entity_id: Uuid,
    pub code: String,
    pub name: String,
    pub lifecycle: ResourceLifecycle,
    pub row_version: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// A `inv_locations` row — a bin inside a warehouse.
#[derive(Debug, Clone)]
pub struct Location {
    pub location_id: Uuid,
    pub entity_id: Uuid,
    pub warehouse_id: Uuid,
    pub code: String,
    pub is_default: bool,
    pub lifecycle: ResourceLifecycle,
    pub row_version: i64,
}

/// A `inv_costing_policies` row — the versioned weighted-average
/// declaration for (entity, book); exactly one `is_active` per pair.
#[derive(Debug, Clone)]
pub struct CostingPolicy {
    pub policy_id: Uuid,
    pub entity_id: Uuid,
    pub book_id: Uuid,
    pub method: CostingMethod,
    pub version: i32,
    pub is_active: bool,
    pub effective_from: AccountingDate,
}

/// A `inv_source_documents` row — external origin binding.
#[derive(Debug, Clone)]
pub struct SourceDocument {
    pub source_document_id: Uuid,
    pub entity_id: Uuid,
    pub kind: SourceDocumentKind,
    pub external_ref: Option<String>,
    pub party_id: Option<Uuid>,
    pub header_id: Option<Uuid>,
    pub lifecycle: SourceDocumentLifecycle,
    pub row_version: i64,
}

/// A `inv_source_document_lines` row.
#[derive(Debug, Clone)]
pub struct SourceDocumentLine {
    pub source_line_id: Uuid,
    pub entity_id: Uuid,
    pub source_document_id: Uuid,
    pub ordinal: i32,
    pub item_id: Uuid,
    pub qty: Decimal,
    pub uom: String,
    pub unit_cost: Option<Decimal>,
}

/// A `inv_stock_balances` row — the lockable stock resource.
#[derive(Debug, Clone)]
pub struct StockBalance {
    pub entity_id: Uuid,
    pub item_id: Uuid,
    pub warehouse_id: Uuid,
    pub location_id: Uuid,
    pub qty_physical: Decimal,
    pub qty_reserved: Decimal,
    pub value: Decimal,
    pub unit_cost: Decimal,
    pub last_movement_seq: i64,
    pub row_version: i64,
}

impl StockBalance {
    /// `available = physical - reserved` — the exact residual an
    /// unreserved issue or reservation may draw against.
    pub fn available(&self) -> Decimal {
        self.qty_physical - self.qty_reserved
    }
}

/// A `inv_stock_movements` row — one fold into the valuation layer.
#[derive(Debug, Clone)]
pub struct StockMovement {
    pub movement_id: Uuid,
    pub entity_id: Uuid,
    pub item_id: Uuid,
    pub warehouse_id: Uuid,
    pub location_id: Uuid,
    pub seq: i64,
    pub kind: MovementKind,
    pub adjustment_kind: Option<AdjustmentKind>,
    pub qty_delta: Decimal,
    pub value_delta: Decimal,
    pub unit_cost: Decimal,
    pub qty_after: Decimal,
    pub value_after: Decimal,
    pub accounting_date: AccountingDate,
    pub book_id: Option<Uuid>,
    pub journal_id: Option<Uuid>,
    pub reservation_id: Option<Uuid>,
    pub transfer_id: Option<Uuid>,
    pub source_movement_id: Option<Uuid>,
    pub source_document_id: Option<Uuid>,
    pub source_line_id: Option<Uuid>,
    pub costing_policy_id: Uuid,
    pub command_id: Uuid,
    pub created_at: DateTime<Utc>,
}

/// A `inv_reservations` row — an availability earmark.
#[derive(Debug, Clone)]
pub struct Reservation {
    pub reservation_id: Uuid,
    pub entity_id: Uuid,
    pub item_id: Uuid,
    pub warehouse_id: Uuid,
    pub location_id: Uuid,
    pub source_document_id: Option<Uuid>,
    pub qty_initial: Decimal,
    pub qty_outstanding: Decimal,
    pub state: ReservationState,
    pub expires_on: Option<AccountingDate>,
    pub row_version: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// A `inv_transfers` row — in-transit stock between warehouses.
#[derive(Debug, Clone)]
pub struct Transfer {
    pub transfer_id: Uuid,
    pub entity_id: Uuid,
    pub item_id: Uuid,
    pub from_warehouse_id: Uuid,
    pub from_location_id: Uuid,
    pub to_warehouse_id: Uuid,
    pub to_location_id: Uuid,
    pub source_document_id: Option<Uuid>,
    pub qty_shipped: Decimal,
    pub qty_received: Decimal,
    pub qty_returned: Decimal,
    pub value_shipped: Decimal,
    pub value_received: Decimal,
    pub unit_cost: Decimal,
    /// The policy the dispatch folded under — receive/cancel legs reuse
    /// it for lineage (their cost basis is the transfer's own).
    pub costing_policy_id: Uuid,
    pub state: TransferState,
    pub dispatch_date: AccountingDate,
    pub row_version: i64,
}

impl Transfer {
    /// In-transit quantity — still owned by the transfer, not yet folded
    /// into the destination layer.
    pub fn qty_in_transit(&self) -> Decimal {
        self.qty_shipped - self.qty_received - self.qty_returned
    }

    /// In-transit value — the group-preservation invariant moves this
    /// exactly into the destination layer on receive (or back to the
    /// origin on cancel).
    pub fn value_in_transit(&self) -> Decimal {
        self.value_shipped - self.value_received
    }
}

// ---------------------------------------------------------------------------
// Command specs
// ---------------------------------------------------------------------------

/// A UOM conversion to declare on an item (`per_base` base-UOM units per
/// one `uom` unit).
#[derive(Debug, Clone)]
pub struct UomConversionSpec {
    pub uom: String,
    pub per_base: Decimal,
}

/// `inventory.item.create`.
#[derive(Debug, Clone)]
pub struct ItemCreateSpec {
    pub sku: String,
    pub name: String,
    pub base_uom: String,
    pub inventory_account_id: Uuid,
    pub cogs_account_id: Uuid,
    pub adjustment_account_id: Uuid,
    /// Stock policy vocabulary — only `NON_NEGATIVE` exists; anything
    /// else is `feature_unavailable`, never silently coerced.
    pub stock_policy: Option<String>,
    pub uom_conversions: Vec<UomConversionSpec>,
}

/// `inventory.item.update` — the mutable facts only (name, accounts,
/// deactivation); identity facts are write-once.
#[derive(Debug, Clone)]
pub struct ItemUpdateSpec {
    pub item_id: Uuid,
    pub name: Option<String>,
    pub inventory_account_id: Option<Uuid>,
    pub cogs_account_id: Option<Uuid>,
    pub adjustment_account_id: Option<Uuid>,
    /// `Some(false)` deactivates; `Some(true)` is a no-op (INACTIVE is
    /// terminal — the guard refuses resurrection).
    pub active: Option<bool>,
    pub uom_conversions: Vec<UomConversionSpec>,
}

/// `inventory.warehouse.create` — also materializes the warehouse's
/// default `MAIN` location the balance grain resolves through.
#[derive(Debug, Clone)]
pub struct WarehouseCreateSpec {
    pub code: String,
    pub name: String,
}

/// `inventory.warehouse.deactivate` — terminal (no reactivate command).
#[derive(Debug, Clone)]
pub struct WarehouseDeactivateSpec {
    pub warehouse_id: Uuid,
}

/// The values of a reorder rule (requirement 6.1). Quantities are in the item's
/// base unit.
#[derive(Debug, Clone)]
pub struct ReplenishmentRule {
    pub reorder_point: Decimal,
    pub reorder_qty: Decimal,
    pub lead_time_days: i32,
    pub preferred_vendor_party_id: Option<Uuid>,
}

/// `inventory.replenishment.set` — set the rule of (item, warehouse), or clear
/// it when `rule` is `None`. `expected_version` is the version the caller read,
/// 0 when it read no rule.
#[derive(Debug, Clone)]
pub struct ReplenishmentSetSpec {
    pub item_id: Uuid,
    pub warehouse_id: Uuid,
    pub expected_version: i64,
    pub rule: Option<ReplenishmentRule>,
}

/// `inventory.location.create`.
#[derive(Debug, Clone)]
pub struct LocationCreateSpec {
    pub warehouse_id: Uuid,
    pub code: String,
    /// First non-default location or an explicit default swap target is
    /// out of scope for v1 — non-default only.
    pub is_default: Option<bool>,
}

/// `inventory.costing_policy.set` — declares (the next version of) the
/// entity's weighted-average costing policy for a book. `method` other
/// than `WEIGHTED_AVERAGE` is `feature_unavailable`.
#[derive(Debug, Clone)]
pub struct CostingPolicySetSpec {
    pub book_id: Uuid,
    pub method: Option<String>,
    pub effective_from: AccountingDate,
}

/// One line of a source-document registration.
#[derive(Debug, Clone)]
pub struct SourceDocumentLineSpec {
    pub item_id: Uuid,
    pub qty: Decimal,
    pub uom: Option<String>,
    pub unit_cost: Option<Decimal>,
}

/// `inventory.source_document.register`.
#[derive(Debug, Clone)]
pub struct SourceDocumentRegisterSpec {
    pub kind: SourceDocumentKind,
    pub external_ref: Option<String>,
    pub party_id: Option<Uuid>,
    pub header_id: Option<Uuid>,
    pub lines: Vec<SourceDocumentLineSpec>,
}

/// `inventory.receipt` — fold stock in and post the goods-receipt
/// journal (DR inventory / CR `offset_account_number`, e.g. GRNI).
#[derive(Debug, Clone)]
pub struct ReceiptSpec {
    pub item_id: Uuid,
    pub warehouse_id: Uuid,
    /// `None` resolves the warehouse's default location.
    pub location_id: Option<Uuid>,
    /// Quantity in `uom` (default: the item's base UOM); must be `> 0`.
    pub qty: Decimal,
    pub uom: Option<String>,
    /// Unit cost in the book's functional currency — the value the
    /// receipt folds in at (`qty × unit_cost`, money-rounded).
    pub unit_cost: Decimal,
    /// The credit-side account number (GRNI/AP accrual/...).
    pub offset_account_number: String,
    pub accounting_date: AccountingDate,
    pub book_id: Uuid,
    pub source_document_id: Option<Uuid>,
    pub source_line_id: Option<Uuid>,
    /// `true` marks the movement `RETURN_RECEIPT` (a customer return to
    /// stock) — same fold shape, distinct kind for lineage.
    pub is_return: bool,
    /// The exact value to fold in. When present it replaces
    /// `round4(qty × unit_cost)`; the per-base unit cost on the movement is
    /// derived from it. `None` keeps the computed value.
    pub exact_value: Option<Decimal>,
    /// The movement this receipt reverses or follows (lineage only):
    /// validated as the same item in the same entity.
    pub source_movement_id: Option<Uuid>,
    /// The position of this movement inside a multi-line command. `None`
    /// and `Some(0)` keep the single-line identities (`movement:0`, journal
    /// key `receipt`); `Some(n)` gives each further line its own.
    pub slot: Option<u32>,
}

/// `inventory.issue` — remove stock at the layer's weighted average and
/// post COGS (DR cogs / CR inventory) in the same transaction.
#[derive(Debug, Clone)]
pub struct IssueSpec {
    pub item_id: Uuid,
    pub warehouse_id: Uuid,
    pub location_id: Option<Uuid>,
    /// Quantity in `uom` (default: base UOM); must be `> 0`.
    pub qty: Decimal,
    pub uom: Option<String>,
    /// Consume against an ACTIVE reservation — bypasses the
    /// `physical - reserved` availability check for the earmarked qty.
    pub reservation_id: Option<Uuid>,
    pub accounting_date: AccountingDate,
    pub book_id: Uuid,
    pub source_document_id: Option<Uuid>,
    pub source_line_id: Option<Uuid>,
    /// `true` marks `RETURN_ISSUE`: issued goods coming back into stock
    /// (a customer return). It is inbound: the quantity folds in at the
    /// layer's average, DR inventory / CR the caller's
    /// `offset_account_number`. Goods going back to a vendor leave through
    /// `movements::vendor_return` instead.
    pub is_return: bool,
    /// Credit-side account of a `RETURN_ISSUE`; ignored otherwise.
    pub offset_account_number: Option<String>,
    /// The position of this movement inside a multi-line command (see
    /// [`ReceiptSpec::slot`]).
    pub slot: Option<u32>,
}

/// `inventory.adjust` — the landed-cost / stock-take correction
/// command. `QTY` moves quantity at the current layer cost; `VALUE`
/// moves value at unchanged quantity; `QTY_AND_VALUE` applies both
/// explicit deltas (the value fold is verbatim — e.g. freight landed
/// onto a receipt).
#[derive(Debug, Clone)]
pub struct AdjustmentSpec {
    pub item_id: Uuid,
    pub warehouse_id: Uuid,
    pub location_id: Option<Uuid>,
    pub kind: AdjustmentKind,
    /// Signed quantity delta (required for `QTY`/`QTY_AND_VALUE`).
    pub qty_delta: Option<Decimal>,
    /// Signed value delta (required for `VALUE`/`QTY_AND_VALUE`; for
    /// `QTY` the value fold is derived — `qty_delta × unit_cost` — and
    /// an explicit value is refused).
    pub value_delta: Option<Decimal>,
    /// The counterpart account number (landed-cost clearing, shrink
    /// expense, ...).
    pub offset_account_number: String,
    pub accounting_date: AccountingDate,
    pub book_id: Uuid,
    pub source_document_id: Option<Uuid>,
    /// The inbound movement this correction attaches to (landed-cost
    /// lineage); validated same item — never reprices it.
    pub source_movement_id: Option<Uuid>,
    /// The `row_version` of the stock balance the caller read before it
    /// computed this adjustment (a count). When present and the locked
    /// balance has moved on, the command is refused `stale_count`, so a
    /// count never applies to stock it did not see. `None` keeps the
    /// unconditional behaviour (landed-cost and write-off callers).
    pub expected_balance_version: Option<i64>,
    /// Why the stock was counted, written off or revalued: 1 to 200
    /// characters, recorded in the journal's description so the entry
    /// explains itself. `None` leaves the standard description.
    pub reason: Option<String>,
    /// The position of this movement inside a multi-line command (see
    /// [`ReceiptSpec::slot`]).
    pub slot: Option<u32>,
}

/// The vendor return primitive: stock leaves at its cost under the book's
/// costing method, GRNI is relieved at the return line's purchase-order
/// value, and the difference posts to `difference_account_number`, all in
/// one balanced journal.
#[derive(Debug, Clone)]
pub struct VendorReturnSpec {
    pub item_id: Uuid,
    pub warehouse_id: Uuid,
    pub location_id: Option<Uuid>,
    /// Quantity in `uom` (default: base UOM); must be `> 0`.
    pub qty: Decimal,
    pub uom: Option<String>,
    pub grni_account_number: String,
    /// The value debited to GRNI (money scale 4, not negative).
    pub grni_value: Decimal,
    /// Takes `grni_value - cost`: credited when positive, debited when
    /// negative, no leg when zero.
    pub difference_account_number: String,
    pub accounting_date: AccountingDate,
    pub book_id: Uuid,
    pub source_document_id: Option<Uuid>,
    pub source_line_id: Option<Uuid>,
    /// The receipt movement this return sends back (lineage only).
    pub source_movement_id: Option<Uuid>,
    pub slot: Option<u32>,
}

/// `inventory.reserve` — earmark available stock for a demand.
#[derive(Debug, Clone)]
pub struct ReserveSpec {
    pub item_id: Uuid,
    pub warehouse_id: Uuid,
    pub location_id: Option<Uuid>,
    pub qty: Decimal,
    pub uom: Option<String>,
    pub source_document_id: Option<Uuid>,
    pub expires_on: Option<AccountingDate>,
}

/// `inventory.reservation.release` — free `qty` of the earmark
/// (`None` = the full outstanding).
#[derive(Debug, Clone)]
pub struct ReleaseReservationSpec {
    pub reservation_id: Uuid,
    pub qty: Option<Decimal>,
}

/// `inventory.transfer.dispatch` — move stock out of the origin
/// warehouse into transit (the value travels at the origin layer's
/// weighted average; no journal — same-entity asset move).
#[derive(Debug, Clone)]
pub struct TransferDispatchSpec {
    pub item_id: Uuid,
    pub from_warehouse_id: Uuid,
    pub from_location_id: Option<Uuid>,
    pub to_warehouse_id: Uuid,
    pub to_location_id: Option<Uuid>,
    pub qty: Decimal,
    pub uom: Option<String>,
    /// The book whose active costing policy the dispatch fold binds.
    pub book_id: Uuid,
    pub dispatch_date: AccountingDate,
    pub source_document_id: Option<Uuid>,
}

/// `inventory.transfer.receive` — fold `qty` of the in-transit stock
/// into the destination layer at the dispatch unit cost (`None` = all
/// remaining in-transit).
#[derive(Debug, Clone)]
pub struct TransferReceiveSpec {
    pub transfer_id: Uuid,
    pub qty: Option<Decimal>,
    pub receive_date: AccountingDate,
}

/// `inventory.transfer.cancel` — return all remaining in-transit
/// quantity to the origin layer (partial receives stay received).
#[derive(Debug, Clone)]
pub struct TransferCancelSpec {
    pub transfer_id: Uuid,
    pub cancel_date: AccountingDate,
}
