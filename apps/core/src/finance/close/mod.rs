//! Close + reopen orchestration (E07) — period-close definitions with
//! typed hard/soft checks, deterministic source-versioned readiness,
//! an evidence+signoff-gated commit driving the P04 lock protocol, and
//! reopen invalidation that records dependent-surface staleness as facts.
//!
//! Layout:
//!   * `types` — contract vocabulary (commands, effects, check kinds,
//!     verdicts, spec/row structs),
//!   * `rows` — every close_* SQL statement (param-typed, no
//!     identifier interpolation),
//!   * `definitions` — versioned close contracts (create/revise/
//!     activate/retire),
//!   * `checks` — the typed evaluators (AR/AP tie-out, bank recon,
//!     inventory/GL, suspense, scheduled postings, intercompany,
//!     control findings, work items) + their source-version tokens,
//!   * `readiness` — append-only snapshots/results + derived-at-read
//!     staleness (recompute token; a moved token is STALE, not green),
//!   * `runs` — run open, evidence binding (with the P9 link edge),
//!     signoff attestations bound to a snapshot,
//!   * `gate` — the commit gate: re-evaluates hard blockers under the
//!     period FOR UPDATE + calendar guard, applies exception policy,
//!     then drives `context::transition_period`,
//!   * `reopen` — bound-approval reopen through `context::reopen_period`
//!     + the append-only invalidation ledger + epoch bump,
//!   * `service` — the command surface through `uow::execute` + reads,
//!   * `ddl` — `TENANT_DDL` byte-identical to the proposal SQL,
//!   * `error` — `CloseError` in the locked 17-code vocabulary.
//!
//! Invariants (handoff §5.4/§14.7/§25-E07):
//!   * readiness is a deterministic SET of per-check results with
//!     source-version tokens — never a percentage;
//!   * cached readiness never bypasses the live gate — the commit
//!     re-evaluates every check under the period locks;
//!   * a posting/close race serializes on the period row (FOR SHARE vs
//!     FOR UPDATE): the posting lands in-period or fails, never both;
//!   * reopen invalidates dependent snapshots/reports as append-only
//!     facts — historical evidence is never mutated;
//!   * no external service calls inside the transaction.

pub mod checks;
pub mod ddl;
pub mod definitions;
pub mod error;
pub mod gate;
pub mod readiness;
pub mod reopen;
pub mod rows;
pub mod rowutil;
pub mod runs;
pub mod service;
pub mod types;
