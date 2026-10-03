//! Finance OS deterministic financial controls (X01 — §15.1).
//!
//! A **versioned control registry**: each control is a data row —
//! ID, version, typed source query, effective-dated threshold policy,
//! evaluation cutoff, evidence ref, severity, dedupe key, owner — never
//! a hardcoded heuristic. `controls.evaluate` runs a control's typed
//! source query inside the command UoW, records an append-only
//! `control_evaluations` row carrying the policy revision + inputs that
//! produced the verdict, and materializes anomaly subjects as
//! dedupe-keyed `control_findings` rows + P10 WorkItems — never a
//! parallel alert table.
//!
//! Semantics enforced end-to-end:
//! - **ack ≠ repaired** — `alerts.acknowledge` only marks the finding
//!   ACKED (and optionally snoozes its WorkItem); resolution happens
//!   solely when a later evaluation's fresh source read no longer
//!   produces the anomaly.
//! - **stale sources cannot produce clean state** — a missing table or a
//!   watermark older than `source_max_age_secs` yields `UNAVAILABLE`
//!   (never an authoritative CLEAN) and leaves findings untouched.
//! - **no autonomous financial effects** — controls observe accepted
//!   surfaces and write only their own registry rows; a verdict alone
//!   never posts, pays, files, or corrects anything.
//!
//! Layout mirrors the P10 lane:
//! - `definitions` — the registry + threshold-policy windows.
//! - `sources` — the eight typed §15.1 source queries (read-only).
//! - `evaluate` — verdicts + finding/WorkItem materialization loop.
//! - `findings` — the dedupe-keyed anomaly rows (OPEN/ACKED/RESOLVED).
//! - `health` — read models: findings, evaluations, per-control health.
//! - `service` — `controls.*` commands over `uow::execute`
//!   (`policy:manage`) + `audit:read` reads.
//!
//! Wiring: `pub mod controls;` belongs at the end of
//! `apps/core/src/finance/mod.rs` (controller-owned file — the exact
//! line is in `docs/finance-os/proposals/X01/registration.md`).

pub mod ddl;
mod definitions;
mod digest;
mod error;
mod evaluate;
mod findings;
mod health;
mod rowutil;
pub mod service;
mod sources;
pub mod types;

pub use error::ControlError;
pub use types::*;
