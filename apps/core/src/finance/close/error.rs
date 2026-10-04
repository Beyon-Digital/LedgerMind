//! Close-domain errors — the locked 17-code vocabulary
//! (contracts/v1/error-vocabulary.md) with `code + reason + next_action`,
//! mirroring `ConsError`/`IcError` so the command kernel wraps domain
//! outcomes in the same failure surface.

use std::fmt;

use crate::finance::commands::error::CommandError;
use crate::finance::context::error as vocab;

/// A close-domain failure. `code` is always one of the 17 contract
/// codes; `reason` is a safe machine token; `next_action` tells the
/// caller the permitted class of retry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloseError {
    code: &'static str,
    reason: String,
    next_action: &'static str,
}

impl CloseError {
    /// Build a domain error directly (internal use).
    pub fn new(code: &'static str, reason: impl Into<String>, next_action: &'static str) -> Self {
        Self {
            code,
            reason: reason.into(),
            next_action,
        }
    }

    /// Contract code.
    pub fn code(&self) -> &'static str {
        self.code
    }

    /// Safe machine-readable reason token.
    pub fn reason(&self) -> &str {
        &self.reason
    }

    /// Permitted retry class hint.
    pub fn next_action(&self) -> &'static str {
        self.next_action
    }

    /// Denied by authority or lifecycle state: missing capability, wrong
    /// status for the transition, validation failures, hard blockers.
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

    /// The command needs a bound approval — request one first.
    pub fn approval_required(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::APPROVAL_REQUIRED,
            reason,
            "request and bind an approval for this intent before retrying",
        )
    }

    /// The bound approval's facts moved (expiry, revocation, version
    /// drift) — re-request rather than retry.
    pub fn approval_stale(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::APPROVAL_STALE,
            reason,
            "re-request approval against the current resource version",
        )
    }

    /// The command's outcome is unknown after a boundary loss.
    pub fn outcome_unknown(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::OUTCOME_UNKNOWN,
            reason,
            "resolve the outcome through the receipt store before retrying",
        )
    }

    /// Transient DB/lock contention; safe to retry as submitted.
    pub fn retryable(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::RETRYABLE_CONFLICT,
            reason,
            "retry with the same idempotency key",
        )
    }

    /// A required sibling surface is absent or unreachable.
    pub fn dependency(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::DEPENDENCY_UNAVAILABLE,
            reason,
            "restore the missing dependency; do not retry until present",
        )
    }

    /// Storage-level failure (never leaks driver internals).
    pub fn storage(reason: impl Into<String>) -> Self {
        Self::new(vocab::DEPENDENCY_UNAVAILABLE, reason, "retry later")
    }

    /// Convert into the kernel error surface.
    pub fn into_command(self) -> CommandError {
        CommandError::new(self.code, self.reason, self.next_action)
    }
}

impl From<CloseError> for CommandError {
    fn from(e: CloseError) -> Self {
        e.into_command()
    }
}

impl From<sea_orm::DbErr> for CloseError {
    fn from(e: sea_orm::DbErr) -> Self {
        CloseError::retryable(format!("db:{e:?}"))
    }
}

impl From<crate::finance::context::ContextError> for CloseError {
    fn from(e: crate::finance::context::ContextError) -> Self {
        CloseError::new(e.code(), e.reason().to_string(), e.next_action())
    }
}

impl From<crate::finance::context::error::ValueError> for CloseError {
    fn from(e: crate::finance::context::error::ValueError) -> Self {
        CloseError::forbidden(format!("value:{e:?}"))
    }
}

impl From<crate::finance::workflow::error::WorkflowError> for CloseError {
    fn from(e: crate::finance::workflow::error::WorkflowError) -> Self {
        CloseError::new(e.code(), e.reason().to_string(), e.next_action())
    }
}

impl From<crate::finance::evidence::error::EvidenceError> for CloseError {
    fn from(e: crate::finance::evidence::error::EvidenceError) -> Self {
        CloseError::new(e.code(), e.reason().to_string(), e.next_action())
    }
}

impl From<crate::finance::reporting::sme::SmeReportError> for CloseError {
    fn from(e: crate::finance::reporting::sme::SmeReportError) -> Self {
        CloseError::new(e.code(), e.reason().to_string(), e.next_action())
    }
}

impl From<CommandError> for CloseError {
    fn from(e: CommandError) -> Self {
        CloseError::new(e.code(), e.reason().to_string(), e.next_action())
    }
}

impl From<crate::errors::PersistenceError> for CloseError {
    fn from(_e: crate::errors::PersistenceError) -> Self {
        CloseError::retryable("persistence")
    }
}

impl From<crate::finance::authorization::AuthorizationError> for CloseError {
    fn from(e: crate::finance::authorization::AuthorizationError) -> Self {
        CloseError::forbidden(format!("authz:{e:?}"))
    }
}

impl std::fmt::Display for CloseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.reason)
    }
}

impl std::error::Error for CloseError {}
