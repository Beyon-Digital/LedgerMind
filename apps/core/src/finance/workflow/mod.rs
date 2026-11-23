//! Finance OS workflow kernel (P10) — the policy surface, the shared bound
//! approval, the WorkItem attention queue, and the action-preview engine.
//!
//! Layout mirrors the P06/P08/P09 lanes:
//! - `policy` — §8.1: a versioned declarative rule set evaluated
//!   deterministically over (principal, scopes, target, payload digest,
//!   declared facts); every decision is recorded + explainable.
//! - `approval` — §8.2 + contracts/v1/approval-binding.md: one approval
//!   object binding the exact intent digest; lifecycle transitions are
//!   command-UoW-atomic; execution-claim revalidation fails closed on
//!   digest/scope/revision drift.
//! - `workitem` — §8.3: durable attention rows created inside UoW,
//!   single-owner leased claims (P08's triple), recorded terminal states,
//!   source-authoritative resolution, and the `workitems`-channel drain
//!   that projects `substrate.dead_lettered` events into review items.
//! - `preview` — §17.3: the materialized plan a command would execute —
//!   resolved context, policy decision, intended effects, validity window —
//!   itself an evidence artifact; stale previews (authorization, policy,
//!   or entity state moved) never execute.
//! - `service` — the `workflow.*` command surface over `uow::execute`,
//!   including `workflow.execute`, the reference bound-executor.
//!
//! Wiring: `pub mod workflow;` belongs at the end of
//! `apps/core/src/finance/mod.rs` (controller-owned file — the exact line
//! is in `docs/finance-os/proposals/P10/registration.md`).

pub mod approval;
pub mod autonomy;
pub mod ddl;
pub mod digest;
pub mod error;
pub mod inbox;
pub mod needs_you;
pub mod policy;
pub mod preview;
mod rowutil;
pub mod service;
pub mod types;
pub mod workitem;

/// Property 5 lives beside the module it proves but is declared here: the
/// container suite `#[path]`-includes `approval.rs` and has no `proptest`.
#[cfg(test)]
#[path = "approval/eligibility_tests.rs"]
mod eligibility_tests;

pub use approval::{DecideOutcome, RequestOutcome};
pub use error::WorkflowError;
pub use types::*;
