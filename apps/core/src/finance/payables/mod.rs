//! Finance OS payables lane (C04) — accounts payable and the bill
//! approval lifecycle (handoff §11.2, §25 C04).
//!
//! A received vendor bill registers against a vendor party with the
//! vendor's own reference, then enters the P10 approval lifecycle:
//! `submit` binds the would-be post's digest into an approval request
//! (capability `bill:approve`, SoD `requester_neq_approver`), `decide`
//! applies the approver's typed decision, and only an APPROVED bill may
//! `post` — which verifies the binding (document version + beneficiary
//! pin), issues the draft through C02 (which re-verifies and consumes
//! the approval), and materializes the payable open item in the same
//! transaction. Never a generic `status=APPROVED` write.
//!
//! Duplicate detection is not silent: an identical vendor+reference
//! re-registration dedupes onto the serial-0 anchor bill, a collision
//! with different declared facts parks a required
//! `payables.duplicate_conflict` WorkItem, and a fuzzy near-match flags
//! the bill SUSPECT with a `payables.duplicate_review` WorkItem — the
//! reviewer's `resolve_duplicate` decision is itself a typed command.
//!
//! Every payable balance change is a typed command writing an
//! append-only `ap_allocation_events` row: declared-payment applies
//! (beneficiary pin re-verified — a bank-detail move blocks the
//! payment's use), vendor debit-note applies, write-offs (which post the
//! relief journal), and void absorptions. `open_amount` /
//! `allocated_total` / `residual` are derived figures — CHECK
//! constraints keep them arithmetically bound to the events (§11.3 "the
//! allocation rows are the truth").
//!
//! Reversals are new events, never edits (FIN-018). The hold axis is
//! the payment-prep brake — held items refuse allocation and raise
//! WorkItems, and a voided origin document absorbs its residual through
//! the same settlement lifecycle.
//!
//! Deliberate bounds (recorded in `proposals/C04/contract-impact.md`):
//! payment declaration carries the intended disbursal + beneficiary pin
//! — the bank-side movement and release authorization are the payments
//! lane's (C05); functional currency only (E01); payment prep, batch
//! runs, and bank reconciliation are out of this lane's scope.

pub mod allocations;
pub mod bills;
pub mod ddl;
pub mod digest;
pub mod error;
pub mod issue_hook;
pub mod lifecycle;
pub mod materialize;
pub mod rows;
pub mod rowutil;
pub mod service;
pub mod types;
pub mod withholding;

pub use ddl::TENANT_DDL;
pub use error::PayableError;
pub use issue_hook::{materializes, on_document_issued};
pub use service::{
    apply_allocation, cancel_bill, close, decide_bill, get_bill, get_open_item,
    get_open_item_by_header, get_settlement, hold, list_bills, list_open_items,
    materialize_open_item, post_bill, register_bill, release_hold, resolve_duplicate_bill,
    reverse_allocation, submit_bill, vendor_statement, write_off, BillDetail, OpenItemDetail,
    SettlementDetail, VendorStatement, OP_APPLY, OP_CANCEL, OP_CLOSE, OP_DECIDE, OP_HOLD,
    OP_MATERIALIZE, OP_POST, OP_REGISTER, OP_RELEASE_HOLD, OP_RESOLVE_DUPLICATE, OP_REVERSE,
    OP_SUBMIT, OP_WRITE_OFF,
};
