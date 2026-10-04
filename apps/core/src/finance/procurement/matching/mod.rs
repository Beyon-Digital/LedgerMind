//! O04 — procurement/stock/bill two-way + three-way matching.
//!
//! The match ledger binds a C04 bill's commercial lines to O02 PO
//! lines and the posted receipt quantity that funds them:
//!
//! - **Two-way (PO↔bill)**: the bill line names its PO line; the
//!   adapter FIFO-allocates the line's posted `GOODS_RECEIPT` /
//!   `SERVICE_ACCEPTANCE` receipt quantity.
//! - **Three-way (PO↔receipt↔bill)**: the bill line names its PO line
//!   *and* explicit `receipt_line` quantities — caller-pinned funding.
//!
//! Either way `billed_qty` = Σ the consumption rows this match wrote —
//! the same append-only `proc_match_consumptions` ledger every apply
//! bounds against under the sorted `FOR UPDATE` bill→PO→PO-line lock
//! chain, so a racing second bill on the same receipt can never
//! double-consume.
//!
//! Tolerance is policy-driven and explicit: inside the active
//! `proc_match_policies` tolerances the match applies with its
//! variance recorded (audited pass); outside it parks
//! `PENDING_TOLERANCE` behind a required `procurement.match_tolerance`
//! WorkItem and only an approver's `match.decide` resolves it —
//! apply on approval, terminal rejection otherwise. No silent pass.
//!
//! `match.receive` is the procurement→inventory fold adapter: a POSTED
//! goods receipt's lines become stock bound to a deduped
//! `PURCHASE_RECEIPT` source document (DR inventory / CR GRNI).
//! `match.tie_out` reconciles the receipt-side accrual against the
//! billed relief for the C08 control surface.

pub mod ddl;
pub mod digest;
pub mod matcher;
pub mod policy;
mod rows;
mod rowutil;
pub mod service;
pub mod stock;
pub mod tieout;
pub mod types;
