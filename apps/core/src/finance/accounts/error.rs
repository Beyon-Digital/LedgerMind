//! Account-master errors — the locked 17-code vocabulary
//! (contracts/v1/error-vocabulary.md) with `code + reason + next_action`,
//! mirroring `MigrationError`/`TreasuryError` shape so the command kernel
//! wraps account outcomes in the same failure surface.

use std::fmt;

use crate::finance::commands::error::CommandError;
use crate::finance::context::error as vocab;

/// An account-master failure. `code` is always one of the 17 contract
/// codes; `reason` is a safe machine token; `next_action` tells the
/// caller the permitted class of retry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountsError {
    code: &'static str,
    reason: String,
    next_action: &'static str,
}

impl AccountsError {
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

    pub fn next_action(&self) -> &str {
        self.next_action
    }

    /// Spec rejected by validation, capability, or lifecycle — the
    /// vocabulary has no `VALIDATION` code, so the v1 route's validation
    /// denials land here as `FORBIDDEN` with a `field:reason` token (the
    /// same mapping sibling lanes use for `invalid_role`-style rejects).
    pub fn forbidden(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::FORBIDDEN,
            reason,
            "fix the account payload and retry",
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

    /// Transient contention — retry after re-reading.
    pub fn retryable(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::RETRYABLE_CONFLICT,
            reason,
            "retry after re-reading current state",
        )
    }

    /// Storage/dependency fault — the environment failed the command.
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

impl From<AccountsError> for CommandError {
    fn from(e: AccountsError) -> Self {
        e.into_command()
    }
}

impl From<sea_orm::DbErr> for AccountsError {
    fn from(e: sea_orm::DbErr) -> Self {
        AccountsError::storage(e)
    }
}

impl From<crate::errors::PersistenceError> for AccountsError {
    fn from(e: crate::errors::PersistenceError) -> Self {
        AccountsError::dependency(format!("persistence:{e}"))
    }
}

impl From<crate::finance::commands::error::CommandError> for AccountsError {
    fn from(e: CommandError) -> Self {
        AccountsError::new(e.code(), e.reason(), e.next_action())
    }
}
