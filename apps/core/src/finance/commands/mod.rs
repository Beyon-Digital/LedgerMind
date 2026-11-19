//! Finance OS command kernel (P06) — the command envelope, the unit-of-work
//! executor, idempotency receipts, effect identities, and the audit log.
//!
//! One command = one tenant transaction (handoff §6.4). `execute` validates
//! the envelope, verifies the execution binding, replays a committed
//! receipt verbatim when one exists, consumes the P05 authorization claim
//! for bound operations, claims the `(operation, idempotency_key)` receipt
//! row as the linearization point, takes declared period guards in lock
//! order, runs the domain handler, then writes effects + receipt + audit —
//! committed atomically by `db::routing::with_tenant_connection`.
//!
//! Domain lanes supply the handler; this module owns no business rules
//! (handoff §21 ownership table: `commands` = envelope, receipts, effects,
//! UoW, result semantics). No REST wiring here — the controller integrates
//! the adapter per `docs/finance-os/proposals/P06/registration.md`.

pub mod audit;
pub mod authority;
pub mod ddl;
pub mod digest;
pub mod effects;
pub mod envelope;
pub mod error;
pub mod principal;
#[cfg(test)]
mod principal_tests;
pub mod receipts;
pub mod types;
pub mod uow;

pub use envelope::{
    CommandEnvelope, CommandTarget, PostingScope, SourceRef, MAX_COMMAND_TYPE_LEN,
    MAX_IDEMPOTENCY_KEY_LEN, MAX_PAYLOAD_BYTES, MAX_SOURCE_REFS,
};
pub use error::CommandError;
pub use principal::{require_user_principal, PERSON_ONLY_OPS};
pub use types::{
    AuditEvent, AuditPhase, BusinessId, CommandEffect, CommandReceipt, HandlerOutcome, NewEffect,
    OutcomeKind, ReceiptState,
};
pub use uow::{
    execute, resolve_by_command_id, resolve_outcome, Execution, Invocation, ResolvedOutcome,
};
