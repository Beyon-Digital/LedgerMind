//! Finance OS receivables lane (C03) — accounts receivable and the
//! customer open-item lifecycle (handoff §11, §25 C03).
//!
//! An open item materializes from an ISSUED receivable document — never
//! from a draft, never from a quote (non-posting kind). The item carries
//! the frozen origin facts (gross total, currency, due date derived from
//! payment terms at issue, the control account resolved through the
//! account-role mapping, the issue journal and snapshot digest).
//!
//! Every balance change is a typed command that writes an append-only
//! `ar_allocation_events` row: receipt applies, credit-note applies
//! (through C02's correction issuance), write-offs (which also post the
//! adjusting journal), and void absorptions. `open_amount` /
//! `allocated_total` / `residual` are derived figures — CHECK constraints
//! keep them arithmetically bound to the events so they can never drift
//! (§11.3 "the allocation rows are the truth").
//!
//! Reversals are new events, never edits (FIN-018): `allocation.reverse`
//! appends a REVERSAL that restores both residuals and reopens the item
//! exactly. The collections axis (dispute / promise-to-pay) is separate
//! from the money lifecycle — disputes raise WorkItems and block
//! write-off/close, never allocation.
//!
//! Deliberate bounds (recorded in `proposals/C03/contract-impact.md`):
//! receipts carry the declared arrival fact only — the bank/clearing
//! journal is the payments lane's (C05); functional currency only (E01);
//! `commercial_document_schedules.state` stays with the settlement lane —
//! its guard forbids leaving SETTLED, so this lane renders document-level
//! settlement truth through `commercial_document_payments` instead.

pub mod allocations;
pub mod conversions;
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
pub use error::ReceivableError;
pub use issue_hook::{materializes, on_document_issued, on_document_voided};
pub use service::{
    apply_allocation, close, convert_quote, dispute, get_open_item, get_open_item_by_header,
    get_settlement, list_open_items, materialize_open_item, promise, resolve_dispute,
    reverse_allocation, write_off, OpenItemDetail, SettlementDetail, OP_APPLY, OP_CLOSE,
    OP_CONVERT_QUOTE, OP_DISPUTE, OP_MATERIALIZE, OP_PROMISE, OP_RESOLVE_DISPUTE, OP_REVERSE,
    OP_WRITE_OFF,
};
