//! Projects-lane errors — the locked 17-code vocabulary
//! (contracts/v1/error-vocabulary.md) with `code + reason + next_action`,
//! mirroring `ProcurementError` so the command kernel wraps domain
//! outcomes in the same failure surface.

use std::fmt;

use crate::finance::commands::error::CommandError;
use crate::finance::context::error as vocab;

/// A projects-domain failure. `code` is always one of the 17 contract
/// codes; `reason` is a safe machine token; `next_action` tells the
/// caller the permitted class of retry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectsError {
    code: &'static str,
    reason: String,
    next_action: &'static str,
}

impl ProjectsError {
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
    /// lifecycle for the transition, validation failures, write-once
    /// violations, currency mismatches.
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

    /// A draw exceeds the budget's remaining headroom under `HARD`
    /// enforcement, or a stage transition exceeds that stage's held
    /// amount — the typed refusal that keeps stages non-negative and
    /// budgets un-double-spent under concurrency.
    pub fn insufficient_residual(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::INSUFFICIENT_RESIDUAL,
            reason,
            "re-read the residuals and transact within them",
        )
    }

    /// A valid approval is required before this command can run.
    pub fn approval_required(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::APPROVAL_REQUIRED,
            reason,
            "request approval for this intent, then retry with approval_id",
        )
    }

    /// The bound approval went stale (expired, revoked, consumed, or its
    /// bound facts moved). Re-request approval — never retried as-is.
    pub fn approval_stale(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::APPROVAL_STALE,
            reason,
            "re-request approval for the changed intent",
        )
    }

    /// A well-formed but unconfigured value — e.g. an unsupported
    /// method or frequency.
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

impl From<ProjectsError> for CommandError {
    fn from(e: ProjectsError) -> Self {
        e.into_command()
    }
}

impl From<sea_orm::DbErr> for ProjectsError {
    fn from(e: sea_orm::DbErr) -> Self {
        ProjectsError::storage(e)
    }
}

impl From<crate::finance::context::ContextError> for ProjectsError {
    fn from(e: crate::finance::context::ContextError) -> Self {
        ProjectsError::new(e.code(), format!("context:{}", e.reason()), e.next_action())
    }
}

impl From<crate::finance::context::error::ValueError> for ProjectsError {
    fn from(e: crate::finance::context::error::ValueError) -> Self {
        let code = e.vocab_code().unwrap_or(vocab::FORBIDDEN);
        ProjectsError::new(
            code,
            format!("value:{}", e.reason()),
            "fix the referenced value before retrying",
        )
    }
}

impl From<crate::finance::workflow::WorkflowError> for ProjectsError {
    fn from(e: crate::finance::workflow::WorkflowError) -> Self {
        ProjectsError::new(
            e.code(),
            format!("workflow:{}", e.reason()),
            e.next_action(),
        )
    }
}

impl From<crate::finance::jobs::JobsError> for ProjectsError {
    fn from(e: crate::finance::jobs::JobsError) -> Self {
        ProjectsError::new(e.code(), format!("jobs:{}", e.reason()), e.next_action())
    }
}

impl From<crate::finance::commercial::documents::DocumentError> for ProjectsError {
    fn from(e: crate::finance::commercial::documents::DocumentError) -> Self {
        ProjectsError::new(
            e.code(),
            format!("documents:{}", e.reason()),
            e.next_action(),
        )
    }
}

impl From<CommandError> for ProjectsError {
    fn from(e: CommandError) -> Self {
        ProjectsError::new(e.code(), format!("command:{}", e.reason()), e.next_action())
    }
}

impl From<crate::errors::PersistenceError> for ProjectsError {
    fn from(e: crate::errors::PersistenceError) -> Self {
        ProjectsError::dependency(format!("persistence:{e}"))
    }
}

impl From<crate::finance::authorization::AuthorizationError> for ProjectsError {
    fn from(e: crate::finance::authorization::AuthorizationError) -> Self {
        ProjectsError::new(e.code(), format!("authz:{}", e.reason()), e.next_action())
    }
}
