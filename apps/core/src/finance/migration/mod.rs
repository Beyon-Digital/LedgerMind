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
//!   it disables the capability surface, lifts the quiesce fence (the
//!   pre-activation coordinated restore), and cancels pending batch
//!   jobs — never deletes posted rows, truncates a projection, or drops
//!   a populated table (§18.4);
//! * missing original data lands in `NEEDS_REVIEW` — history is never
//!   fabricated from header-only rows (§18.2).
//!
//! HC08 (§7 hard cutover) adds the operator plane on top:
//!
//! * `migration.backup` / `migration.rehearse_restore` — secrets-free
//!   coherent recovery set + scratch-schema restoration rehearsal;
//! * `migration.preflight` — admission battery + the real dry-run diff
//!   (the same `backfill::classify` transform), PASS / NEEDS_REVIEW /
//!   BLOCKED;
//! * `migration.quiesce` — `migration_fences` + DB-level write-fence
//!   triggers on every financial surface (a process that ignores flags
//!   still cannot write); accepted work drains into
//!   `migration_quiesced_work`;
//! * `migration.external_scan` — parked provider-effect + quarantined
//!   inbox reporting (never auto-resends);
//! * `migration.approve` — governed consent bound to watermark, stream
//!   digest, parity report, schema head, build id — drift invalidates;
//! * `migration.postcheck` — savepoint-scoped negative tests + the
//!   canonical write rehearsal;
//! * `migration.status` — member-visible inspection (operator-only
//!   mutating commands; `migration:operate` capability).
//!
//! Wiring: the controller adds `pub mod migration;` to `finance/mod.rs`
//! and registers `migrations/tenant.sql` (canonical DDL lives in
//! `ddl.rs`; the proposal pair sits in `docs/finance-os/rollout/P11/`).

pub mod activate;
pub mod approve;
pub mod backfill;
pub mod ddl;
pub mod digest;
pub mod error;
pub mod expand;
pub mod external;
pub mod fence;
pub mod operation;
pub mod postcheck;
pub mod preflight;
pub mod recovery;
pub mod replay;
pub mod rowutil;
pub mod service;
pub mod status;
pub mod transition;
pub mod types;
pub mod verify;

pub use error::MigrationError;
pub use service::{
    activate_operation, approve_operation, backup_operation, expand_operation,
    external_scan_operation, list_operations, open_operation, postcheck_operation,
    preflight_operation, quiesce_operation, rehearse_operation, resume_operation,
    rollback_operation, run_backfill_once, status_operation, verify_operation,
    ACTIVATE_OPERATION, APPROVE_OPERATION, BACKFILL_OPERATION, BACKUP_OPERATION,
    EXPAND_OPERATION, EXTERNAL_SCAN_OPERATION, MIGRATION_OPERATOR_SCOPE, OPEN_OPERATION,
    POSTCHECK_OPERATION, PREFLIGHT_OPERATION, QUIESCE_OPERATION, REHEARSE_OPERATION,
    RESUME_OPERATION, ROLLBACK_OPERATION, STATUS_OPERATION, VERIFY_OPERATION,
};
pub use transition::TRANSITION_SPEC_VERSION;
pub use types::{
    BatchRun, Disposition, EventMapRow, FenceRow, MigrationOperation,
    NewMigrationOperation, OperationState, ParityReport, ReplayContext, SourceEventRow,
};
