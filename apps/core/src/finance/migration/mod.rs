//! Migration + rollout operator (handoff §18, package P11).
//!
//! The expand → backfill → verify → activate state machine that moves a
//! legacy tenant onto the book-aware ledger without touching retained
//! event bytes:
//!
//! * `migration_operations` — the per-tenant ledger/checkpoint row
//!   (resumable; `resume_state` + `driver_epoch` make a killed driver
//!   restartable without replaying committed batches).
//! * `migration_event_map` — durable per-event classification
//!   (MAPPED / ACCOUNTED / UNSUPPORTED / NEEDS_REVIEW) — the claim that
//!   makes an interrupted backfill resume with zero duplicated postings.
//! * `migration_parity_reports` — the §18.1.5 parity evidence per
//!   verify run (row counts, exact per-account totals, lineage, stream
//!   fingerprints), recorded as P09 evidence objects.
//!
//! Discipline baked in:
//!
//! * every step is a `uow::execute` command with a receipt — the batch
//!   driver claims leased jobs, then runs `migration.backfill.batch` as
//!   a real command (receipt lineage, never ad-hoc writes);
//! * backfill runs under a [`ReplayContext`] — a marker-scoped resolved
//!   context bound to a dedicated `migration-replay` service principal
//!   whose membership carries an EMPTY scope set (zero capabilities, so
//!   replay can project but never dispatch outbox/webhook/mail/payment/
//!   AI work — §18.2 (b)(c));
//! * activation is an approval-bound flip (P10 `verify_binding` +
//!   `consume_binding` inside the same UoW) gated on a PASS parity
//!   report — the profile `migration_state` moves MAPPED → EXPANDED →
//!   VERIFIED → ACTIVE;
//! * rollback is pre-activation only and destructive-contraction-free:
//!   it disables the capability surface and cancels pending batch jobs —
//!   never deletes posted rows, truncates a projection, or drops a
//!   populated table (§18.4);
//! * missing original data lands in `NEEDS_REVIEW` — history is never
//!   fabricated from header-only rows (§18.2).
//!
//! Wiring: the controller adds `pub mod migration;` to `finance/mod.rs`
//! and registers `migrations/tenant.sql` (canonical DDL lives in
//! `ddl.rs`; the proposal pair sits in `docs/finance-os/rollout/P11/`).

pub mod activate;
pub mod backfill;
pub mod ddl;
pub mod digest;
pub mod error;
pub mod expand;
pub mod operation;
pub mod replay;
pub mod rowutil;
pub mod service;
pub mod types;
pub mod verify;

pub use error::MigrationError;
pub use service::{
    activate_operation, expand_operation, open_operation, resume_operation,
    rollback_operation, run_backfill_once, verify_operation, ACTIVATE_OPERATION,
    BACKFILL_OPERATION, EXPAND_OPERATION, OPEN_OPERATION, RESUME_OPERATION,
    ROLLBACK_OPERATION, VERIFY_OPERATION,
};
pub use types::{
    BatchRun, Disposition, EventMapRow, MigrationOperation, NewMigrationOperation,
    OperationState, ParityReport, ReplayContext, SourceEventRow,
};
