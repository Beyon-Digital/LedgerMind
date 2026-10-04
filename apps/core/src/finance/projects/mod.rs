//! Projects lane (O05): the project/job model with a single project
//! budget authority, effective-dated rate profiles, occurrence-keyed
//! recurring schedules, gated WIP evaluations, bounded allocation
//! drivers, and a privacy-aware project P&L projection (handoff §13.4,
//! §13.5, §25).
//!
//! Invariants this lane owns:
//!
//! - **Time is not money until priced.** `proj_time_entries` carry no
//!   monetary value while operational; pricing stamps a rate version +
//!   unit price + exact `NUMERIC(28,4)` amount, and the priced columns
//!   are write-once (DB-enforced). Billable time is never recognized
//!   revenue.
//! - **One budget authority per project budget.** Disjoint pipeline
//!   stages (reserved → committed → accrued → invoiced → paid) with a
//!   `released` disposal counter; `remaining` is derived. HARD budgets
//!   refuse overspend — racing commitments serialize on the budget row
//!   lock; SOFT/ADVISORY budgets draw and report negative headroom.
//! - **Recurring templates never post.** Each period emits a new draft
//!   (or a bound approval intent) keyed by a stable occurrence key; the
//!   `proj_recur_occurrences` UNIQUE is the dedupe anchor, so retried
//!   workers/commands can never duplicate a generated invoice. Missed
//!   occurrences stay visible (`PENDING`/`FAILED`) and repairable.
//! - **Prospective versioning only.** Template and rate changes land as
//!   new version rows priced by effective-date resolution; generated
//!   occurrences are immutable history (DB-enforced), never rewritten.
//! - **P&L separation.** `posted` (priced/billed/issued facts),
//!   `committed` (open commitments + committed stage), and `forecast`
//!   (scheduled occurrences) are separate labeled buckets — never
//!   blended into one total.
//! - **Privacy in aggregation.** Worker-level detail is role-gated:
//!   without `audit:read`, aggregate reads mask worker identity with a
//!   deterministic pseudonym.
//!
//! Every write is a typed command through `commands::uow::execute`
//! (receipt + effects + audit + outbox staged in the same tx).
//! Capability, idempotency and boundary rules are recorded in
//! `docs/finance-os/proposals/O05/contract-impact.md`.

pub mod allocations;
pub mod budgets;
pub mod commitments;
pub mod ddl;
pub mod digest;
pub mod entries;
pub mod error;
pub mod jobs;
pub mod pnl;
pub mod project;
pub mod rates;
pub mod recurring;
pub mod rows;
pub mod rowutil;
pub mod service;
pub mod types;
pub mod wip;

pub use error::ProjectsError;
pub use types::*;
