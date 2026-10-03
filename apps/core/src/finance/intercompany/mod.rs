//! Finance OS — **E05 · Intercompany saga and counterpart reconciliation**
//! (handoff §14.5, §7, §25; ADR-07).
//!
//! An intercompany operation links two authorized entities under a stable
//! caller-provided `correlation_id`. Each entity carries its own
//! `ic_operations` row in its own data plane — either side may live on a
//! different database (pool or silo). The saga advances through explicit
//! states:
//!
//! ```text
//! PREPARED ──→ SIDE_A_COMMITTED ──┐                 REJECTED (B)
//!                (partial)        │
//!      PENDING_ACCEPTANCE (B) ────┴──→ SIDE_B_COMMITTED ──→ RECONCILED
//!                                   │
//!             COMPENSATION_REQUIRED ───→ COMPENSATED
//! ```
//!
//! Guarantees enforced here:
//!
//! - **Two-sided authorized intents** — `prepare_operation` pins the
//!   shared material (correlation id, counterpart identity, transaction
//!   currency, per-side role treatment) into an `intent_digest`; the same
//!   digest is validated on the receiving plane before any row exists.
//! - **No authorization impersonation** — the origin's context never
//!   touches the counterpart's books. The intent travels the outbox as a
//!   durable event; `IcTransport` records it into the counterpart's own
//!   inbox through catalog-derived routing, and the counterpart's OWN
//!   approval (`workflow::approval::request` — a capability quorum with
//!   SoD) is what commits side B. Sender capability never substitutes.
//! - **Partial visibility** — one side committing leaves the group in
//!   `SIDE_A_COMMITTED`/`PENDING_ACCEPTANCE` — `OperationView.partial =
//!   true`, and a `COUNTERPART_PENDING` work item makes the half-open
//!   state an operator-visible fact, not a hidden bit.
//! - **Replay safety** — outbox delivery dedupes on `event_key`; inbox
//!   dedupes on `(connector, external_event_id)`; journal effects dedupe
//!   on the unit-of-work idempotency key. Re-driving the saga produces
//!   zero new due-to/due-from postings.
//! - **Compensation, never deletion** — a committed side is unwound only
//!   by `compensate_operation`: a second authorized actor (SoD against
//!   the preparer) posts a mirrored journal as a NEW accounting effect.
//!   Rows are append-only (DELETE + identity-column updates are
//!   trigger-denied).
//! - **Cross-database, no fake atomicity** — no distributed transaction
//!   is simulated anywhere: each hop is a deduped durable step, and a
//!   crash between sides surfaces as an explicit
//!   `COMPENSATION_REQUIRED`/`IC_CONFLICT` work item for a second
//!   authorized actor to resolve.
//!
//! Money stays `NUMERIC(28,4)` rendered via `render::format_money`;
//! journal lines are always functional-currency (P07), with any needed
//! transaction→functional conversion bound through `fx::rates`
//! (rate-lock provenance recorded on the operation's `detail`).

pub mod ddl;
pub mod error;
pub mod rows;
pub mod rowutil;
pub mod saga;
pub mod service;
pub mod transport;
pub mod types;

pub use error::IcError;
pub use service::{
    accept_bound_digest, accept_counterpart, commit_side_a, compensate_operation, get_operation,
    intent_digest_of, list_operations, mark_compensation_required, prepare_operation,
    reconcile_operation, reject_counterpart,
};
pub use transport::{IcInbox, IcTransport};
pub use types::{OperationView, PrepareSpec, RecordedSide, SagaState, SideTreatment};

/// Tenant-schema DDL for `ic_operations` + its triggers (byte-identical
/// to `migrations/tenant.sql` via `include_str!`).
pub const TENANT_DDL: &str = ddl::TENANT_DDL;

#[cfg(test)]
mod tests {
    #[test]
    fn ddl_is_idempotent() {
        assert!(crate::finance::intercompany::ddl::TENANT_DDL
            .to_uppercase()
            .contains("IF NOT EXISTS"));
    }
}
