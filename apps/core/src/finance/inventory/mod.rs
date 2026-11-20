//! Finance OS inventory lane (O03) — quantities, reservations, and
//! weighted-average costing (handoff §13.3, §25 O03).
//!
//! Multi-warehouse identity from day one: warehouses hold locations and
//! every balance/movement is keyed (entity, item, warehouse, location)
//! — a caller may run one warehouse initially, the grain is not
//! single-warehouse.
//!
//! Weighted-average costing ONLY — the versioned `inv_costing_policies`
//! row names `WEIGHTED_AVERAGE` explicitly (a CHECK-bound one-value
//! vocabulary), every movement stamps the policy it folded under, and
//! there is no FIFO/LIFO/standard-cost path anywhere in the lane.
//!
//! The fold model: `inv_stock_balances` is the lockable stock resource
//! carrying exact non-negative `qty_physical` / `qty_reserved` and the
//! running layer `(value, unit_cost)`; `inv_stock_movements` is the
//! append-only spine (receipt/issue/transfer/adjust + returns) and
//! `inv_valuation_layers` the layer state each fold produced. Receipt
//! adds qty+value at its declared unit cost; issue removes qty+value at
//! the layer's weighted average AND posts COGS through the posting
//! bridge inside the same transaction — a failed issue changes NEITHER
//! stock nor ledger (one UoW). Transfers dispatch into in-transit and
//! receive at the dispatch cost basis — the group's quantity and value
//! are preserved exactly. `available = physical - reserved`; a
//! reservation that would over-allocate fails. Landed-cost and
//! stock-take corrections ride the `ADJUST` movement kinds with
//! deterministic replay rules.
//!
//! Backdating: a movement dated before the latest priced outbound
//! (issue/return-issue/transfer-out/vendor-return) on the same balance resource is
//! rejected `backdated_before_issue` — until a reviewed revaluation
//! workflow exists, the lane never silently reprices previously posted
//! COGS.
//!
//! Lock order (contract order preserved): entity profile (posting
//! commands) → stock balance rows `FOR UPDATE`, sorted by
//! (item, warehouse, location) → the bridge's own account/head locks.
//! A command over several documents or stock rows (a delivery, a receipt
//! with many lines) first takes the document it processes, its header and
//! lines by `seq`, then the profile, then every balance sorted before the
//! first journal, then reservations by id: `lock_trace` records that order in
//! tests and checks it. No raw ledger writes — every journal goes through
//! `posting::bridge::run` inside the command transaction.
//!
//! Turnaround (inventory spec S10): `replenishment.rs` holds the reorder rule
//! command, `turnaround.rs` the pure exact arithmetic (suggestions, turns, days
//! on hand, cycle statistics, aging) and `turnaround_data.rs` the reads that
//! feed it from the movement spine and the order tables. Every figure is
//! computed on read; nothing is stored beyond the rules.
//!
//! Deliberate bounds (recorded in `proposals/O03/contract-impact.md`):
//! functional currency only (E01); per-item/per-warehouse lot tracking
//! and FEFO/expiry allocation are out of scope; reservations are
//! quantity earmarks (no bin-level assignment); the revaluation
//! workflow is a later lane.

pub mod ddl;
pub mod digest;
pub mod error;
pub mod lock_trace;
pub mod master;
pub mod movements;
pub mod posting;
pub mod replenishment;
pub mod reservations;
pub mod rows;
pub mod rowutil;
pub mod service;
pub mod stock;
pub mod transfers;
pub mod turnaround;
pub mod turnaround_data;
pub mod types;

pub use ddl::TENANT_DDL;
pub use error::InventoryError;
pub use service::{
    adjust, create_item, create_location, create_warehouse, deactivate_warehouse, get_balance,
    get_costing_policy, get_item, get_movement, get_reservation, get_transfer, issue,
    list_balances, list_movements, list_reservations, list_transfers, receipt,
    register_source_document, release_reservation, reserve, set_costing_policy, set_replenishment,
    transfer_cancel, transfer_dispatch, transfer_receive, update_item, OP_ADJUST, OP_ISSUE,
    OP_ITEM_CREATE, OP_ITEM_UPDATE, OP_LOCATION_CREATE, OP_POLICY_SET, OP_RECEIPT, OP_RELEASE,
    OP_REPLENISHMENT_SET, OP_RESERVE, OP_SOURCE_DOC_REGISTER, OP_TRANSFER_CANCEL,
    OP_TRANSFER_DISPATCH, OP_TRANSFER_RECEIVE, OP_WAREHOUSE_CREATE, OP_WAREHOUSE_DEACTIVATE,
};
pub use types::*;
