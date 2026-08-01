//! AI copilot for the unified FinOps backend.
//!
//! This is the only crate that depends on `dsir` (Requirement 1.12), so
//! `finops-core`, `finops-db`, and `finops-ledger` compile and test without that
//! dependency tree.

pub mod engine;

pub use engine::CopilotEngine;
