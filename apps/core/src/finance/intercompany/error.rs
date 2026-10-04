//! Intercompany-lane errors — the locked 17-code vocabulary
//! (contracts/v1/error-vocabulary.md) with `code + reason + next_action`,
//! mirroring `FxError`/`SettlementError` so the command kernel wraps
//! domain outcomes in the same failure surface.

use std::fmt;

use crate::finance::commands::error::CommandError;
use crate::finance::context::error as vocab;

/// An intercompany-domain failure. `code` is always one of the 17
/// contract codes; `reason` is a safe machine token; `next_action` tells
/// the caller the permitted class of retry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IcError {
    code: &'static str,
    reason: String,
    next_action: &'static str,
}

impl IcError {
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

    /// Denied by authority or lifecycle state: missing capability, wrong
    /// saga state for the transition, validation failures, separation-of-
    /// duties violations, cross-organization counterpart links.
    pub fn forbidden(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::FORBIDDEN,
            reason,
            "re-check authority and the operation lifecycle before retrying",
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

    /// The accounting period covering the posting date is not open.
    pub fn period_closed(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::PERIOD_CLOSED,
            reason,
            "post in an open period or reopen the period through its own command",
        )
    }

    /// A transaction-currency leg has no stored rate into the side's
    /// functional currency — a bound E01 rate (or an approved manual one)
    /// is required. Never silently falls back to 1:1.
    pub fn rate_required(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::RATE_REQUIRED,
            reason,
            "publish a feed rate or record an approved manual rate, then retry",
        )
    }

    /// A valid counterpart-acceptance approval is required.
    pub fn approval_required(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::APPROVAL_REQUIRED,
            reason,
            "decide the bound approval, then retry",
        )
    }

    /// The bound approval's facts moved — expiry, revocation, or prior
    /// consumption by another command.
    pub fn approval_stale(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::APPROVAL_STALE,
            reason,
            "re-request approval for the intent before retrying",
        )
    }

    /// A well-formed but unconfigured value — e.g. an account-role
    /// mapping missing for the side's book.
    pub fn feature_unavailable(feature: &str) -> Self {
        Self::new(
            vocab::FEATURE_UNAVAILABLE,
            format!("feature_unavailable:{feature}"),
            "enable the capability or fix the reference before retrying",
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

impl From<IcError> for CommandError {
    fn from(e: IcError) -> Self {
        e.into_command()
    }
}

impl From<sea_orm::DbErr> for IcError {
    fn from(e: sea_orm::DbErr) -> Self {
        IcError::storage(e)
    }
}

impl From<crate::finance::context::ContextError> for IcError {
    fn from(e: crate::finance::context::ContextError) -> Self {
        IcError::new(e.code(), format!("context:{}", e.reason()), e.next_action())
    }
}

impl From<crate::finance::context::error::ValueError> for IcError {
    fn from(e: crate::finance::context::error::ValueError) -> Self {
        let code = e.vocab_code().unwrap_or(vocab::FORBIDDEN);
        IcError::new(
            code,
            format!("value:{}", e.reason()),
            "fix the referenced value before retrying",
        )
    }
}

impl From<crate::finance::posting::PostingError> for IcError {
    fn from(e: crate::finance::posting::PostingError) -> Self {
        IcError::new(e.code(), format!("posting:{}", e.reason()), e.next_action())
    }
}

impl From<crate::finance::workflow::WorkflowError> for IcError {
    fn from(e: crate::finance::workflow::WorkflowError) -> Self {
        IcError::new(
            e.code(),
            format!("workflow:{}", e.reason()),
            e.next_action(),
        )
    }
}

impl From<crate::finance::commercial::documents::error::DocumentError> for IcError {
    fn from(e: crate::finance::commercial::documents::error::DocumentError) -> Self {
        IcError::new(
            e.code(),
            format!("documents:{}", e.reason()),
            e.next_action(),
        )
    }
}

impl From<crate::finance::fx::error::FxError> for IcError {
    fn from(e: crate::finance::fx::error::FxError) -> Self {
        IcError::new(e.code(), format!("fx:{}", e.reason()), e.next_action())
    }
}

impl From<crate::finance::jobs::JobsError> for IcError {
    fn from(e: crate::finance::jobs::JobsError) -> Self {
        IcError::new(e.code(), format!("jobs:{}", e.reason()), e.next_action())
    }
}

impl From<CommandError> for IcError {
    fn from(e: CommandError) -> Self {
        IcError::new(e.code(), format!("command:{}", e.reason()), e.next_action())
    }
}

impl From<crate::errors::PersistenceError> for IcError {
    fn from(e: crate::errors::PersistenceError) -> Self {
        IcError::dependency(format!("persistence:{e}"))
    }
}

impl From<crate::finance::authorization::AuthorizationError> for IcError {
    fn from(e: crate::finance::authorization::AuthorizationError) -> Self {
        IcError::new(e.code(), format!("authz:{}", e.reason()), e.next_action())
    }
}
