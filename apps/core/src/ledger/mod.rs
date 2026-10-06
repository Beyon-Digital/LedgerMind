//! Ledger domain — the native CQRS write path.

pub mod command;
pub mod dispatch;
pub mod projections;

pub use command::{
    commit, validate_expected_version, CommitCommand, CommitOutcome,
    EXECUTION_CODE_VALIDATION_ERROR,
};
