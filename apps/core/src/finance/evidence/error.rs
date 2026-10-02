//! Error surface — the locked 17-code vocabulary
//! (contracts/v1/error-vocabulary.md) with `code + reason + next_action`,
//! mirroring `CommandError`/`ContextError`.
//!
//! Out-of-scope and missing references collapse to the same
//! `RESOURCE_NOT_FOUND` answer — a reference that escapes the caller's
//! entity/book scope fails closed *without leaking existence* (the §9 "no
//! oracle" rule, same as `cross_actor_replay_is_forbidden_without_leak`).

use std::fmt;

use sea_orm::DbErr;

use crate::finance::commands::error::CommandError;
use crate::finance::context::error as vocab;

/// An evidence-kernel failure. `code` is always one of the locked contract
/// codes; `reason` is a safe machine token; `next_action` is the permitted
/// retry class.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvidenceError {
    code: &'static str,
    reason: String,
    next_action: &'static str,
}

impl EvidenceError {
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

    /// Scope-safe "not here" — the identical answer whether the row is
    /// absent or belongs to another entity/book.
    pub fn not_found(kind: &str, id: impl fmt::Display) -> Self {
        Self::new(
            vocab::RESOURCE_NOT_FOUND,
            format!("{kind}:{id}"),
            "confirm the referenced resource exists in this scope",
        )
    }

    /// Authorization/validation rejection that can never succeed verbatim.
    pub fn forbidden(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::FORBIDDEN,
            reason,
            "re-check authority and the bound scope before retrying",
        )
    }

    /// Transient storage/driver failure — the same request may be retried.
    pub fn retryable(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::RETRYABLE_CONFLICT,
            reason,
            "retry the identical request",
        )
    }

    /// A structural dependency (catalog, routing target) could not serve.
    pub fn dependency(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::DEPENDENCY_UNAVAILABLE,
            reason,
            "restore the dependency; nothing was applied",
        )
    }

    /// Optimistic-concurrency failure on a mutable evidence row.
    pub fn version_conflict(kind: &str, id: impl fmt::Display) -> Self {
        Self::new(
            vocab::VERSION_CONFLICT,
            format!("{kind}:{id}"),
            "re-read the resource and resubmit with a fresh expected version",
        )
    }
}

impl fmt::Display for EvidenceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.reason)
    }
}

impl std::error::Error for EvidenceError {}

impl From<DbErr> for EvidenceError {
    fn from(err: DbErr) -> Self {
        EvidenceError::retryable(err.to_string())
    }
}

/// Command writes wrap evidence ops in the UoW — translate into the command
/// error surface keeping code/reason/next_action intact.
impl From<EvidenceError> for CommandError {
    fn from(err: EvidenceError) -> Self {
        CommandError::new(err.code(), err.reason(), err.next_action())
    }
}

impl From<crate::errors::PersistenceError> for EvidenceError {
    fn from(e: crate::errors::PersistenceError) -> Self {
        use crate::errors::PersistenceError as P;
        match e {
            P::TenantResolution(_) => {
                Self::new(vocab::RESOURCE_NOT_FOUND, e.to_string(), "check tenant id")
            }
            P::SiloRouting(_) | P::Config(_) | P::Storage(_) => Self::new(
                vocab::DEPENDENCY_UNAVAILABLE,
                e.to_string(),
                "restore tenant routing before retrying",
            ),
        }
    }
}

impl From<crate::finance::authorization::AuthorizationError> for EvidenceError {
    fn from(e: crate::finance::authorization::AuthorizationError) -> Self {
        Self::new(e.code(), e.reason(), e.next_action())
    }
}
