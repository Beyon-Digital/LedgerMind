//! Consolidation-lane errors — the locked 17-code vocabulary
//! (contracts/v1/error-vocabulary.md) with `code + reason + next_action`,
//! mirroring `IcError`/`FxError` so the command kernel wraps domain
//! outcomes in the same failure surface.

use std::fmt;

use crate::finance::commands::error::CommandError;
use crate::finance::context::error as vocab;

/// A consolidation-domain failure. `code` is always one of the 17
/// contract codes; `reason` is a safe machine token; `next_action` tells
/// the caller the permitted class of retry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsError {
    code: &'static str,
    reason: String,
    next_action: &'static str,
}

impl ConsError {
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

    /// Denied by authority or lifecycle state: missing capability, wrong
    /// status for the transition, separation-of-duties violations,
    /// cross-organization members, validation failures.
    pub fn forbidden(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::FORBIDDEN,
            reason,
            "re-check authority and the resource lifecycle before retrying",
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

    /// Same identity, different recorded material — never retryable.
    pub fn idempotency_conflict(kind: &str, id: impl fmt::Display) -> Self {
        Self::new(
            vocab::IDEMPOTENCY_CONFLICT,
            format!("{kind}:{id}"),
            "do not retry with different material under the same identity",
        )
    }

    /// Optimistic/fenced write lost a race; retry after re-reading.
    pub fn version_conflict(kind: &str, id: impl fmt::Display) -> Self {
        Self::new(
            vocab::VERSION_CONFLICT,
            format!("{kind}:{id}"),
            "re-read the current row and resubmit with a fresh expected version",
        )
    }

    /// A source functional amount needs a stored translation rate the
    /// pinned set lacks — publish/bind a rate, never fall back 1:1.
    pub fn rate_required(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::RATE_REQUIRED,
            reason,
            "publish a feed rate or record an approved manual rate, then retry",
        )
    }

    /// A bounded, not-yet-supported treatment — minority ownership,
    /// historical equity translation, multi-book members.
    pub fn feature_unavailable(feature: &str) -> Self {
        Self::new(
            vocab::FEATURE_UNAVAILABLE,
            format!("feature_unavailable:{feature}"),
            "wait for the accounting-profile review to enable this treatment",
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

impl From<ConsError> for CommandError {
    fn from(e: ConsError) -> Self {
        e.into_command()
    }
}

impl From<sea_orm::DbErr> for ConsError {
    fn from(e: sea_orm::DbErr) -> Self {
        ConsError::storage(e)
    }
}

impl From<crate::finance::context::ContextError> for ConsError {
    fn from(e: crate::finance::context::ContextError) -> Self {
        ConsError::new(e.code(), format!("context:{}", e.reason()), e.next_action())
    }
}

impl From<crate::finance::context::error::ValueError> for ConsError {
    fn from(e: crate::finance::context::error::ValueError) -> Self {
        let code = e.vocab_code().unwrap_or(vocab::FORBIDDEN);
        ConsError::new(
            code,
            format!("value:{}", e.reason()),
            "fix the referenced value before retrying",
        )
    }
}

impl From<crate::finance::fx::error::FxError> for ConsError {
    fn from(e: crate::finance::fx::error::FxError) -> Self {
        ConsError::new(e.code(), format!("fx:{}", e.reason()), e.next_action())
    }
}

impl From<CommandError> for ConsError {
    fn from(e: CommandError) -> Self {
        ConsError::new(e.code(), format!("command:{}", e.reason()), e.next_action())
    }
}

impl From<crate::errors::PersistenceError> for ConsError {
    fn from(e: crate::errors::PersistenceError) -> Self {
        ConsError::dependency(format!("persistence:{e}"))
    }
}

impl From<crate::finance::authorization::AuthorizationError> for ConsError {
    fn from(e: crate::finance::authorization::AuthorizationError) -> Self {
        ConsError::new(e.code(), format!("authz:{}", e.reason()), e.next_action())
    }
}
