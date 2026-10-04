//! Temporal-reporting errors — the locked 17-code vocabulary
//! (contracts/v1/error-vocabulary.md) with `code + reason + next_action`,
//! mirroring `SmeReportError` so the command kernel and read perimeter
//! wrap read outcomes in the same failure surface.

use std::fmt;

use crate::finance::commands::error::CommandError;
use crate::finance::context::error as vocab;

/// A temporal-reporting failure. `code` is always one of the 17 contract
/// codes; `reason` is a safe machine token; `next_action` tells the
/// caller the permitted class of retry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemporalError {
    code: &'static str,
    reason: String,
    next_action: &'static str,
}

impl TemporalError {
    pub fn new(code: &'static str, reason: impl Into<String>, next_action: &'static str) -> Self {
        Self {
            code,
            reason: reason.into(),
            next_action,
        }
    }

    pub fn code(&self) -> &'static str {
        self.code
    }

    pub fn reason(&self) -> &str {
        &self.reason
    }

    pub fn next_action(&self) -> &'static str {
        self.next_action
    }

    /// Denied by authority or argument shape: missing capability, a
    /// malformed/incompatible cursor, an inverted date range, an
    /// incompatible manifest, or a book-scope violation.
    pub fn forbidden(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::FORBIDDEN,
            reason,
            "re-check authority and the request shape before retrying",
        )
    }

    /// Referenced row does not exist in this entity scope.
    pub fn not_found(kind: &str, id: impl fmt::Display) -> Self {
        Self::new(
            vocab::RESOURCE_NOT_FOUND,
            format!("{kind}:{id}"),
            "confirm the referenced resource exists in this scope",
        )
    }

    /// Transient contention — retry after backoff.
    pub fn retryable(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::RETRYABLE_CONFLICT,
            reason,
            "retry after re-reading current state",
        )
    }

    /// Storage/dependency fault — the environment failed the operation.
    pub fn dependency(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::DEPENDENCY_UNAVAILABLE,
            reason,
            "inspect storage/dependency health before retrying",
        )
    }

    pub fn storage(e: sea_orm::DbErr) -> Self {
        Self::dependency(format!("db:{e}"))
    }

    /// Bridge the domain error into the command kernel's envelope.
    pub fn into_command(self) -> CommandError {
        CommandError::new(self.code, self.reason, self.next_action)
    }
}

impl From<TemporalError> for CommandError {
    fn from(e: TemporalError) -> Self {
        e.into_command()
    }
}

impl From<sea_orm::DbErr> for TemporalError {
    fn from(e: sea_orm::DbErr) -> Self {
        TemporalError::storage(e)
    }
}

impl From<crate::finance::context::ContextError> for TemporalError {
    fn from(e: crate::finance::context::ContextError) -> Self {
        TemporalError::new(e.code(), format!("context:{}", e.reason()), e.next_action())
    }
}

impl From<crate::finance::context::error::ValueError> for TemporalError {
    fn from(e: crate::finance::context::error::ValueError) -> Self {
        let code = e.vocab_code().unwrap_or(vocab::FORBIDDEN);
        TemporalError::new(
            code,
            format!("value:{}", e.reason()),
            "fix the referenced value before retrying",
        )
    }
}

impl From<crate::finance::authorization::AuthorizationError> for TemporalError {
    fn from(e: crate::finance::authorization::AuthorizationError) -> Self {
        TemporalError::new(e.code(), format!("authz:{}", e.reason()), e.next_action())
    }
}

impl From<crate::errors::PersistenceError> for TemporalError {
    fn from(e: crate::errors::PersistenceError) -> Self {
        TemporalError::dependency(format!("persistence:{e}"))
    }
}

impl From<CommandError> for TemporalError {
    fn from(e: CommandError) -> Self {
        TemporalError::new(e.code(), format!("command:{}", e.reason()), e.next_action())
    }
}
