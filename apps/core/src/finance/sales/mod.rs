//! Sales orders (inventory and order turnaround, `.kiro/specs/inventory-orders/`).
//!
//! A sales order is a commitment to a customer, shaped like the purchase order:
//! `DRAFT -> CONFIRMED -> PARTIALLY_DELIVERED -> DELIVERED -> CLOSED`, with
//! `CANCELLED` from a draft or a confirmed order the customer holds nothing of.
//! It posts nothing. The three live states are derived from each line's
//! delivered, returned and cancelled quantities; deliveries (a later slice)
//! issue stock and post cost of goods sold, and an invoice is drafted from what
//! was delivered.
//!
//! A confirmed order's lines are never edited: what is not delivered is
//! cancelled (the whole order, before anything is held) or closed short. Stock
//! is earmarked at confirm only when the person asks, at the order's warehouse.
//! Confirming warns, and never refuses, when the customer's open receivables
//! and open orders pass their credit limit.
//!
//! Layout mirrors the sibling lanes: `types` rows and specs, `error` the locked
//! 17-code vocabulary, `digest` deterministic identities, `rowutil` and `rows`
//! statement-layer persistence, `orders` the lifecycle, `service` the typed
//! command surface (every write through `uow::execute`). The tables are the
//! `sales_orders` migration (`m20261120_000402_sales_orders`).

pub mod digest;
pub mod error;
pub mod orders;
pub mod rows;
mod rowutil;
pub mod service;
pub mod types;

pub use error::SalesError;
pub use service::*;
pub use types::*;
