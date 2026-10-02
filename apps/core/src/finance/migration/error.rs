//! Migration-operator errors — the locked 17-code vocabulary
//! (contracts/v1/error-vocabulary.md) with `code + reason + next_action`,
//! mirroring `WorkflowError`/`PostingError` shape so the command kernel can
//! wrap migration outcomes in the same failure surface.

use std::fmt;

use crate::finance::commands::error::CommandError;
use crate::finance::context::error as vocab;

/// A migration-operator failure. `code` is always one of the 17 contract
/// codes; `reason` is a safe machine token; `next_action` tells the caller
/// the permitted class of retry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrationError {
    code: &'static str,
    reason: String,
    next_action: &'static str,
}

impl MigrationError {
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

    /// Denied by authority, scope, or lifecycle state: an out-of-order
    /// phase transition, a replay-context violation, a rollback after
    /// activation, or a fabricated permission set.
    pub fn forbidden(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::FORBIDDEN,
            reason,
            "re-check authority, the operation state, and the replay scope before retrying",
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
            "re-read the current row and retry the transition",
        )
    }

    /// Approval authority was required but the bound approval does not
    /// authorize (pending, rejected, or absent).
    pub fn approval_required(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::APPROVAL_REQUIRED,
            reason,
            "obtain a valid approval for this exact activation before executing",
        )
    }

    /// The bound approval's authoritative facts moved — expiry,
    /// revocation, consumption, or the operation's recorded version.
    pub fn approval_stale(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::APPROVAL_STALE,
            reason,
            "request a fresh approval against the current operation state",
        )
    }

    /// The capability the command needs is not enabled for this scope —
    /// e.g. a batch claim against a rolled-back operation.
    pub fn feature_unavailable(feature: &str) -> Self {
        Self::new(
            vocab::FEATURE_UNAVAILABLE,
            format!("feature_unavailable:{feature}"),
            "enable the capability or reconcile the operation state before retrying",
        )
    }

    /// Transient contention — retry after backoff (serialized writers,
    /// terminated connections, unique-key races that a retry resolves).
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

impl From<MigrationError> for CommandError {
    fn from(e: MigrationError) -> Self {
        e.into_command()
    }
}

impl From<sea_orm::DbErr> for MigrationError {
    fn from(e: sea_orm::DbErr) -> Self {
        MigrationError::storage(e)
    }
}

impl From<crate::finance::context::ContextError> for MigrationError {
    fn from(e: crate::finance::context::ContextError) -> Self {
        MigrationError::new(e.code(), format!("context:{}", e.reason()), e.next_action())
    }
}

impl From<crate::finance::jobs::JobsError> for MigrationError {
    fn from(e: crate::finance::jobs::JobsError) -> Self {
        MigrationError::new(e.code(), format!("jobs:{}", e.reason()), e.next_action())
    }
}

impl From<crate::finance::workflow::WorkflowError> for MigrationError {
    fn from(e: crate::finance::workflow::WorkflowError) -> Self {
        MigrationError::new(
            e.code(),
            format!("workflow:{}", e.reason()),
            e.next_action(),
        )
    }
}

impl From<crate::finance::evidence::EvidenceError> for MigrationError {
    fn from(e: crate::finance::evidence::EvidenceError) -> Self {
        MigrationError::new(
            e.code(),
            format!("evidence:{}", e.reason()),
            e.next_action(),
        )
    }
}

impl From<crate::finance::commands::error::CommandError> for MigrationError {
    fn from(e: CommandError) -> Self {
        MigrationError::new(e.code(), format!("command:{}", e.reason()), e.next_action())
    }
}

impl From<crate::errors::PersistenceError> for MigrationError {
    fn from(e: crate::errors::PersistenceError) -> Self {
        MigrationError::dependency(format!("persistence:{e}"))
    }
}

impl From<crate::finance::posting::PostingError> for MigrationError {
    fn from(e: crate::finance::posting::PostingError) -> Self {
        MigrationError::new(e.code(), format!("posting:{}", e.reason()), e.next_action())
    }
}

impl From<crate::finance::authorization::AuthorizationError> for MigrationError {
    fn from(e: crate::finance::authorization::AuthorizationError) -> Self {
        MigrationError::new(e.code(), format!("authz:{}", e.reason()), e.next_action())
    }
}
