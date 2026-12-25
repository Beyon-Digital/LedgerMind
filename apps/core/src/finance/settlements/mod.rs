//! `finance::settlements` — the money side of Finance OS (handoff §11,
//! lane C05).
//!
//! Owns payment/receipt **recording** (`payment_records` +
//! `payment_events`), provider source identity dedupe
//! (`payment_source_events`), and the payment-intent contract
//! (`payment_intents` + `payment_intent_events`) — and DRIVES the
//! existing typed allocation commands (`receivables::allocations`,
//! `payables::allocations`) inside the same `uow::execute` transaction.
//! The `ar_*`/`ap_*` event tables stay the balance truth; this module
//! adds no third open-item/allocation table.
//!
//! - Receipts/payments book `funding ↔ control + advance`; the excess
//!   lands as the settlement residual (first-class unapplied cash /
//!   vendor advance — never a negative document outstanding).
//! - `payments.unapplied.apply` allocates parked residual through the
//!   same locked path (settlement row + items `FOR UPDATE` in stable ID
//!   order — the lanes do the locking; this module composes in-tx).
//! - Reversal appends REVERSAL events via the owning lane and reclasses
//!   the money leg back to unapplied — allocation amounts are never
//!   edited.
//! - Refunds/chargebacks are separate money-OUT events linked to the
//!   original receipt, gated on its unapplied residual; chargebacks
//!   always raise a review WorkItem.
//! - `payments.prepare`/`approve`/`release` implement the intent
//!   contract: the intent digest is computed once at PREPARED and the
//!   approval binds it exactly — stale material denies. Live release is
//!   disabled truthfully (`RELEASE_DISABLED` + WorkItem); the sandbox
//!   connector executes in-tx and books the payment.
//! - `payment_source_events` dedupes provider/bank source identity
//!   domain-wide — a fresh idempotency key never rebooks the same
//!   external transfer. Uncontrolled manual receipts raise a
//!   `payments.duplicate_review` WorkItem instead of silent dedupe.

pub mod corrections;
pub mod ddl;
pub mod digest;
pub mod error;
pub mod intents;
pub mod payments;
pub mod rows;
pub mod rowutil;
pub mod service;
pub mod types;
pub mod withholding;

pub use error::SettlementError;
pub use types::*;
