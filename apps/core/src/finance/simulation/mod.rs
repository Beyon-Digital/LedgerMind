//! Finance OS isolated experimental scenario engine (X04 — §15.4,
//! §25): scenario evaluation over pinned X03 snapshots, quarantined to
//! the `simulation_*` namespace.
//!
//! **Isolation in types, service registration, and storage.**
//! [`SimulationContext`] is a one-way downgrade of
//! `ResolvedExecutionContext` — no capabilities, no route, no claims,
//! no conversion back — so scenario-domain functions can never reach
//! the command kernel, the ledger, or live provider/payment adapters.
//! `simulation.*` operations register only their own handlers and
//! never the posting surface. And every write-path transaction sets
//! `app.simulation_run = 'on'`, engaging guard triggers that reject
//! ANY write to `events`, `projected_ledger_entries`, the `book_*`
//! projections, books, fiscal calendar or chart — the hostile-write
//! proof holds at storage level, not just at the type surface.
//!
//! **Pinned snapshot input.** A scenario exists only over an X03
//! `temporal_snapshot_manifests` row; the run materializes its
//! committed prefix (`head_seq <= head`, inside the accounting window)
//! into `simulation_baseline_lines` — the fold never re-selects the
//! live postings.
//!
//! **Hypothetical commands.** `simulation.scenario.post` reuses the
//! real posting validator (`posting::plan::decode` + book/profile/
//! chart checks) but writes only `simulation_journal_*` rows.
//! `simulation.scenario.run` folds baseline + hypothetical into a
//! `simulation_diff_reports` artifact under explicit row/time caps —
//! a breach parks the run, it never runs unbounded.
//!
//! **Proposals-only promotion.** `simulation.scenario.apply` emits one
//! P10 approval (+ approver work item) per hypothetical batch, bound
//! to the batch's verbatim `journal.post` intent — recorded in
//! `simulation_proposals`. No history, journal, head or balance row is
//! ever merged into production; the decide + command path stands
//! between a proposal and any booked entry.
//!
//! **Disclosure.** Every artifact row CHECK-enforces
//! `HYPOTHETICAL_SCENARIO_NOT_BOOKED` and carries the scenario's
//! assumptions + `source_cutoff` (the manifest's pin).
//!
//! Experimental boundary: the lane is NOT a prerequisite for SME
//! release and must never widen authority.
//!
//! Wiring: `pub mod simulation;` belongs at the end of
//! `apps/core/src/finance/mod.rs` (controller-owned file — the exact
//! line is in `docs/finance-os/proposals/X04/registration.md`).

mod apply;
mod baseline;
mod context;
pub mod ddl;
mod diff;
mod digest;
mod error;
mod hypothetical;
mod pin;
mod rows;
mod rowutil;
pub mod service;
pub mod types;

pub use context::SimulationContext;
pub use error::SimulationError;
pub use types::{
    ApplySpec, OpenSpec, PostSpec, PromotionPlan, RunSpec, SimulationLimits, BATCH_HYPOTHETICAL,
    BATCH_PROMOTED, RUN_COMPLETED, RUN_PARKED, SCENARIO_DISCLOSURE, SIMULATION_GUC, SPEC_VERSION,
    STATUS_ABANDONED, STATUS_OPEN, STATUS_PROMOTED,
};
