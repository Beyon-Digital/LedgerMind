//! O02 — Procurement commitments and partial receipts (handoff §13.2,
//! §25).
//!
//! The commitment side of the procurement chain: requisition → budget
//! reservation → approved purchase order → goods/service receipt →
//! (O04 matching handoff) → payable → payment. A purchase order is a
//! *commitment*, never an expense — no command in this lane declares a
//! posting scope, so approving, receiving, billing, or paying against a
//! PO produces zero ledger/journal effect by construction. Money facts
//! enter the ledger only when C04 posts a bill (or O04 wires matching
//! adapters through the `mark_billed`/`mark_paid` hooks).
//!
//! Budget authority is single and partitioned: `proc_budgets` tracks
//! `limit`, the pipeline stages `reserved → committed → accrued →
//! invoiced → paid`, the `released` disposal counter, and derives
//! `remaining = limit − Σ(pipeline)` on read — every currency unit
//! sits in exactly one stage at a time, so figures are never summed
//! across overlapping stages twice. `proc_budget_events` is the
//! append-only journal of stage transitions; each transition is a
//! single `(from_stage → to_stage, amount)` move idempotent on a
//! caller-natural `dedupe_key`, and enforcement (`HARD|SOFT|ADVISORY`)
//! applies only when drawing from available headroom. Two approvals
//! racing on the same remaining hard-limit budget serialize on the
//! budget row's `FOR UPDATE` lock: the first reserves/commits, the
//! second parks as a recorded `INSUFFICIENT_RESIDUAL` denial plus a
//! required WorkItem — never a double spend.
//!
//! Explicit states the contract requires are rows, not comments:
//! partial receipt (`po_lines.received_qty` vs `ordered_qty` +
//! `PARTIALLY_RECEIVED` lifecycle), partial bill (`billed_qty` +
//! `billing_state PARTIAL`), returns (`proc_receipts doc_kind RETURN`
//! moving `accrued → committed` back), cancelled quantities
//! (`cancelled_qty` releasing only the outstanding committed portion),
//! over-receipt tolerance breaches (`PENDING_TOLERANCE` receipts +
//! `breach_state` on the line + a required WorkItem + a separate
//! approver decide), and service acceptance (`SERVICE` PO lines
//! receive through `SERVICE_ACCEPTANCE` receipt lines; services are
//! not returnable).
//!
//! Layout mirrors the sibling lanes: `types` rows/specs, `error` the
//! locked 17-code vocabulary, `digest` deterministic identities,
//! `rowutil`/`rows` statement-layer persistence, `ddl` the canonical
//! tenant DDL (byte-identical to the proposed migration), `budget`
//! the stage-transition primitive, `requisitions`/`orders`/`receipts`/
//! `billing` the domain transitions, `service` the typed command
//! surface (every write through `uow::execute`, reads under
//! `party:read`). Serde-free: payloads are `serde_json::json!` values.
//!
//! Out of scope: PO↔receipt↔bill matching adapters (O04 owns
//! `finance/procurement/matching`), payment execution (C05), bill
//! posting and its journals (C04/C02).

pub mod billing;
pub mod budget;
pub mod ddl;
pub mod digest;
pub mod error;
pub mod matching;
pub mod orders;
pub mod receipts;
pub mod receiving;
pub mod requisitions;
pub mod rows;
mod rowutil;
pub mod service;
pub mod types;

pub use error::ProcurementError;
pub use service::*;
pub use types::*;
