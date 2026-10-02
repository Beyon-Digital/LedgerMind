//! Finance OS verification harness — work package P02.
//!
//! Real-DB race, replay, and fault-injection support for the Finance OS
//! program (handoff §4, §6, §22). Everything here runs against real
//! PostgreSQL via testcontainers — a mock repository cannot prove locking,
//! rollback, or constraint behavior (§22.2).
//!
//! Layout:
//! - [`docker`] — the no-Docker failure gate for mandatory financial
//!   integration jobs (a skipped suite is BLOCKED, not PASS).
//! - [`fixtures`] — isolated pool/silo tenant fixtures on one container,
//!   unique per run, leaving no customer data.
//! - [`barriers`] — deterministic release barriers for concurrent proofs.
//! - [`staged`] — hook-point driver replicating the `ledger::commit`
//!   statement sequence so tests park transactions at named stages.
//! - [`failpoints`] — deterministic fault injection via real PostgreSQL
//!   mechanisms (backend termination, lock/deadlock timeouts).
//! - [`assertions`] — unchanged-state helpers for balances, events,
//!   receipts, and outbox tables.
//! - [`payloads`] — `CommitCommand` fixture builders.
//!
//! Conventions: no timing-sleep-only race proofs (barriers/hook points
//! only, §22.2), no live provider calls, no mock repositories.

#![allow(dead_code)]

pub mod assertions;
pub mod barriers;
pub mod docker;
pub mod failpoints;
pub mod fixtures;
pub mod payloads;
pub mod staged;
