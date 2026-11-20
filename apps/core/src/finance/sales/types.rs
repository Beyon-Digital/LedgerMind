//! Typed rows and command specs of the sales lane. Money and quantities are
//! exact `Decimal`s; ids are `Uuid`s; the lane is serde-free (payloads are
//! `serde_json::json!` values built in `service`).

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use uuid::Uuid;

use crate::finance::context::AccountingDate;

// ---------------------------------------------------------------------------
// Vocabulary
// ---------------------------------------------------------------------------

/// Where a sales order is. `Draft` is editable; `Closed` and `Cancelled` are
/// terminal; the three live states between them are derived from the lines'
/// delivered, returned and cancelled quantities.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrderLifecycle {
    Draft,
    Confirmed,
    PartiallyDelivered,
    Delivered,
    Closed,
    Cancelled,
}

impl OrderLifecycle {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Draft => "DRAFT",
            Self::Confirmed => "CONFIRMED",
            Self::PartiallyDelivered => "PARTIALLY_DELIVERED",
            Self::Delivered => "DELIVERED",
            Self::Closed => "CLOSED",
            Self::Cancelled => "CANCELLED",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "DRAFT" => Some(Self::Draft),
            "CONFIRMED" => Some(Self::Confirmed),
            "PARTIALLY_DELIVERED" => Some(Self::PartiallyDelivered),
            "DELIVERED" => Some(Self::Delivered),
            "CLOSED" => Some(Self::Closed),
            "CANCELLED" => Some(Self::Cancelled),
            _ => None,
        }
    }

    /// Confirmed and not yet closed or cancelled: the states a delivery moves.
    pub fn is_live(&self) -> bool {
        matches!(
            self,
            Self::Confirmed | Self::PartiallyDelivered | Self::Delivered
        )
    }
}

/// The kinds of the append-only `sales_order_events` journal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrderEventKind {
    Created,
    Updated,
    Confirmed,
    Delivered,
    Returned,
    Cancelled,
    Closed,
    ReservationReleased,
}

impl OrderEventKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Created => "CREATED",
            Self::Updated => "UPDATED",
            Self::Confirmed => "CONFIRMED",
            Self::Delivered => "DELIVERED",
            Self::Returned => "RETURNED",
            Self::Cancelled => "CANCELLED",
            Self::Closed => "CLOSED",
            Self::ReservationReleased => "RESERVATION_RELEASED",
        }
    }
}

// ---------------------------------------------------------------------------
// Rows
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct SalesOrder {
    pub sales_order_id: Uuid,
    pub entity_id: Uuid,
    pub book_id: Uuid,
    pub party_id: Uuid,
    /// `SO-000001`, assigned at confirm; `None` while a draft.
    pub order_number: Option<String>,
    pub order_ref: Option<String>,
    pub order_ref_norm: Option<String>,
    pub order_date: AccountingDate,
    pub requested_date: Option<AccountingDate>,
    pub currency: String,
    pub warehouse_id: Option<Uuid>,
    pub lifecycle: OrderLifecycle,
    pub reserve_stock: bool,
    /// Σ line extended amounts, before tax.
    pub ordered_total: Decimal,
    pub memo: Option<String>,
    pub confirmed_command_id: Option<Uuid>,
    pub confirmed_at: Option<DateTime<Utc>>,
    pub closed_command_id: Option<Uuid>,
    pub closed_at: Option<DateTime<Utc>>,
    pub event_seq: i64,
    pub created_command_id: Uuid,
    pub created_by_kind: String,
    pub created_by_id: Uuid,
    pub row_version: i64,
}

#[derive(Debug, Clone)]
pub struct SalesLine {
    pub sales_line_id: Uuid,
    pub entity_id: Uuid,
    pub sales_order_id: Uuid,
    pub seq: i32,
    pub catalog_item_id: Option<Uuid>,
    /// The stock item the catalog item links to, frozen at confirm.
    pub inv_item_id: Option<Uuid>,
    pub description: String,
    pub uom_code: Option<String>,
    pub ordered_qty: Decimal,
    /// Base units per line unit, frozen with `inv_item_id` at confirm.
    pub base_qty_per_uom: Option<Decimal>,
    pub unit_price: Decimal,
    pub discount_percent: Decimal,
    pub tax_code: Option<String>,
    pub extended_amount: Decimal,
    pub delivered_qty: Decimal,
    pub returned_qty: Decimal,
    pub cancelled_qty: Decimal,
    pub reservation_id: Option<Uuid>,
    pub row_version: i64,
}

impl SalesLine {
    /// What is held by the customer now: delivered less returned.
    pub fn net_delivered(&self) -> Decimal {
        self.delivered_qty - self.returned_qty
    }

    /// What can still be delivered: ordered, less what was cancelled, less what
    /// the customer holds. Never negative (the table CHECK forbids it).
    pub fn outstanding(&self) -> Decimal {
        self.ordered_qty - self.cancelled_qty - self.net_delivered()
    }

    /// Whether the line is a stock line (its catalog item linked a stock item
    /// when the order was confirmed).
    pub fn is_stock(&self) -> bool {
        self.inv_item_id.is_some()
    }
}

// ---------------------------------------------------------------------------
// Specs
// ---------------------------------------------------------------------------

/// One order line as the caller writes it. The price and the discount are the
/// caller's; the extension, the stock link and the unit factor are derived.
#[derive(Debug, Clone)]
pub struct SalesLineSpec {
    pub catalog_item_id: Option<Uuid>,
    pub description: String,
    pub uom_code: Option<String>,
    pub ordered_qty: Decimal,
    pub unit_price: Decimal,
    /// Percent, 0 to 100, at most six decimal places.
    pub discount_percent: Decimal,
    pub tax_code: Option<String>,
}

/// `sales.order.create` — a DRAFT order. `currency` defaults to the entity's
/// functional currency, the only one orders carry in this phase.
#[derive(Debug, Clone)]
pub struct SalesOrderCreateSpec {
    pub book_id: Option<Uuid>,
    pub party_id: Uuid,
    pub order_ref: Option<String>,
    pub order_date: AccountingDate,
    pub requested_date: Option<AccountingDate>,
    pub currency: Option<String>,
    pub warehouse_id: Option<Uuid>,
    pub reserve_stock: bool,
    pub memo: Option<String>,
    pub lines: Vec<SalesLineSpec>,
}

/// `sales.order.update` — replaces a draft's terms and lines at the version
/// the caller read.
#[derive(Debug, Clone)]
pub struct SalesOrderUpdateSpec {
    pub sales_order_id: Uuid,
    pub expected_version: i64,
    pub party_id: Uuid,
    pub order_ref: Option<String>,
    pub order_date: AccountingDate,
    pub requested_date: Option<AccountingDate>,
    pub warehouse_id: Option<Uuid>,
    pub reserve_stock: bool,
    pub memo: Option<String>,
    pub lines: Vec<SalesLineSpec>,
}

/// `sales.order.confirm`. A version, when given, must be the one the caller
/// read.
#[derive(Debug, Clone)]
pub struct SalesOrderConfirmSpec {
    pub sales_order_id: Uuid,
    pub expected_version: Option<i64>,
}

/// `sales.order.cancel` — a draft, or a confirmed order with nothing held by
/// the customer.
#[derive(Debug, Clone)]
pub struct SalesOrderCancelSpec {
    pub sales_order_id: Uuid,
    pub expected_version: Option<i64>,
    pub reason: Option<String>,
}

/// `sales.order.close` — closes a part-delivered or delivered order short:
/// what is still outstanding is cancelled.
#[derive(Debug, Clone)]
pub struct SalesOrderCloseSpec {
    pub sales_order_id: Uuid,
    pub expected_version: Option<i64>,
    pub reason: Option<String>,
}

/// The customer's credit position when an order was confirmed, reported only
/// when the exposure passes the limit. It warns; it never refuses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreditWarning {
    pub credit_limit: Decimal,
    /// Open receivable items in the order's currency.
    pub open_receivables: Decimal,
    /// What the customer's other live orders have yet to deliver, plus this
    /// order's total.
    pub open_orders: Decimal,
}

impl CreditWarning {
    pub fn exposure(&self) -> Decimal {
        self.open_receivables + self.open_orders
    }
}
