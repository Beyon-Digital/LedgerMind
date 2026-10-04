//! Banking-lane errors — the locked 17-code vocabulary
//! (contracts/v1/error-vocabulary.md) with `code + reason + next_action`,
//! mirroring `MasterDataError`/`MigrationError` shape so the command
//! kernel can wrap domain outcomes in the same failure surface.

use std::fmt;

use crate::finance::commands::error::CommandError;
use crate::finance::context::error as vocab;

/// A banking failure. `code` is always one of the 17 contract codes;
/// `reason` is a safe machine token; `next_action` tells the caller the
/// permitted class of retry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BankingError {
    code: &'static str,
    reason: String,
    next_action: &'static str,
}

impl BankingError {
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

    /// Denied by authority or lifecycle state: missing `bank:import`
    /// capability, closed account, unknown parser pin, unbounded input,
    /// undeclared mapping/sign convention, validation failures.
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

    /// Same identity, different recorded material — an account_key reused
    /// under other details, a re-staged import whose pinned material
    /// diverges. Never retryable.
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

    /// A well-formed but unconfigured value — e.g. a parser name/version
    /// outside the reviewed allowlist.
    pub fn feature_unavailable(feature: &str) -> Self {
        Self::new(
            vocab::FEATURE_UNAVAILABLE,
            format!("feature_unavailable:{feature}"),
            "enable the capability or fix the reference before retrying",
        )
    }

    /// Transient contention — retry after backoff (serialized writers,
    /// unique-key races that a retry resolves).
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

impl From<BankingError> for CommandError {
    fn from(e: BankingError) -> Self {
        e.into_command()
    }
}

impl From<sea_orm::DbErr> for BankingError {
    fn from(e: sea_orm::DbErr) -> Self {
        BankingError::storage(e)
    }
}

impl From<crate::finance::context::ContextError> for BankingError {
    fn from(e: crate::finance::context::ContextError) -> Self {
        BankingError::new(e.code(), format!("context:{}", e.reason()), e.next_action())
    }
}

impl From<crate::finance::context::error::ValueError> for BankingError {
    fn from(e: crate::finance::context::error::ValueError) -> Self {
        // Construction-time value failures map onto the vocabulary's nearest
        // class; unmapped variants are caller-shape errors → FORBIDDEN.
        let code = e.vocab_code().unwrap_or(vocab::FORBIDDEN);
        BankingError::new(
            code,
            format!("value:{}", e.reason()),
            "fix the referenced value before retrying",
        )
    }
}

impl From<crate::finance::jobs::JobsError> for BankingError {
    fn from(e: crate::finance::jobs::JobsError) -> Self {
        BankingError::new(e.code(), format!("jobs:{}", e.reason()), e.next_action())
    }
}

impl From<crate::finance::workflow::WorkflowError> for BankingError {
    fn from(e: crate::finance::workflow::WorkflowError) -> Self {
        BankingError::new(
            e.code(),
            format!("workflow:{}", e.reason()),
            e.next_action(),
        )
    }
}

impl From<crate::finance::evidence::EvidenceError> for BankingError {
    fn from(e: crate::finance::evidence::EvidenceError) -> Self {
        BankingError::new(
            e.code(),
            format!("evidence:{}", e.reason()),
            e.next_action(),
        )
    }
}

impl From<CommandError> for BankingError {
    fn from(e: CommandError) -> Self {
        BankingError::new(e.code(), format!("command:{}", e.reason()), e.next_action())
    }
}

impl From<crate::errors::PersistenceError> for BankingError {
    fn from(e: crate::errors::PersistenceError) -> Self {
        BankingError::dependency(format!("persistence:{e}"))
    }
}

impl From<crate::finance::authorization::AuthorizationError> for BankingError {
    fn from(e: crate::finance::authorization::AuthorizationError) -> Self {
        BankingError::new(e.code(), format!("authz:{}", e.reason()), e.next_action())
    }
}
