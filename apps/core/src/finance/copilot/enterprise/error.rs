//! `EnterpriseError` — the error surface for the A03 enterprise agent
//! lane. Codes come from the locked 17-vocabulary
//! (`contracts/v1/error-vocabulary.md`) and `next_action` names the
//! recovery, matching the house convention (`SmeToolError`,
//! `ControlError`, …).

use std::fmt;

use sea_orm::DbErr;

use crate::finance::authorization::AuthorizationError;
use crate::finance::commands::error::CommandError;
use crate::finance::context::error::{self as vocab, ContextError};
use crate::finance::jobs::error::JobsError;
use crate::finance::workflow::error::WorkflowError;

use super::super::sme::error::SmeToolError;

/// One error: vocab code + machine-readable reason + recovery next-action.
#[derive(Debug)]
pub struct EnterpriseError {
    code: &'static str,
    reason: String,
    next_action: &'static str,
}

impl EnterpriseError {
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

    /// Authorization/contract rejection that can never succeed verbatim —
    /// profile allowlist/ceiling violations, mode violations, missing
    /// capability, bounds, activation of an unmapped import.
    pub fn forbidden(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::FORBIDDEN,
            reason,
            "re-check the profile's declared surface before retrying",
        )
    }

    /// No-oracle absent resource — identical to out-of-scope.
    pub fn not_found(kind: &str, id: impl fmt::Display) -> Self {
        Self::new(
            vocab::RESOURCE_NOT_FOUND,
            format!("{kind}:{id}"),
            "confirm the referenced resource exists in this scope",
        )
    }

    /// CAS / dedupe conflict on a state transition.
    pub fn idempotency_conflict(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::IDEMPOTENCY_CONFLICT,
            reason,
            "fetch the stored row; the conflicting write already exists",
        )
    }

    /// State-transition raced a concurrent write (`row_version` moved).
    pub fn version_conflict(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::VERSION_CONFLICT,
            reason,
            "refetch the row and retry on the fresh version",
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

    /// Storage-layer error (`DbErr`/`TryGetError`) — always retryable.
    pub fn storage(e: impl fmt::Display) -> Self {
        Self::retryable(e.to_string())
    }

    /// A structural dependency (catalog, routing target) could not serve.
    pub fn dependency(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::DEPENDENCY_UNAVAILABLE,
            reason,
            "restore the dependency; nothing was applied",
        )
    }

    /// The surface exists but does not carry this request — unknown
    /// profile or undeclared tool id.
    pub fn feature_unavailable(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::FEATURE_UNAVAILABLE,
            reason,
            "use a profile/tool the lane already declares",
        )
    }

    /// Hand the failure to the kernel so nothing persists.
    pub fn into_command(self) -> CommandError {
        CommandError::new(self.code, self.reason, self.next_action)
    }
}

impl fmt::Display for EnterpriseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.reason)
    }
}

impl std::error::Error for EnterpriseError {}

impl From<DbErr> for EnterpriseError {
    fn from(e: DbErr) -> Self {
        EnterpriseError::retryable(e.to_string())
    }
}

impl From<crate::errors::PersistenceError> for EnterpriseError {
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

impl From<AuthorizationError> for EnterpriseError {
    fn from(e: AuthorizationError) -> Self {
        Self::new(e.code(), e.reason(), e.next_action())
    }
}

impl From<ContextError> for EnterpriseError {
    fn from(e: ContextError) -> Self {
        Self::new(e.code(), e.reason(), e.next_action())
    }
}

impl From<CommandError> for EnterpriseError {
    fn from(e: CommandError) -> Self {
        Self::new(e.code(), e.reason(), e.next_action())
    }
}

impl From<WorkflowError> for EnterpriseError {
    fn from(e: WorkflowError) -> Self {
        Self::new(e.code(), e.reason(), e.next_action())
    }
}

impl From<JobsError> for EnterpriseError {
    fn from(e: JobsError) -> Self {
        Self::new(e.code(), e.reason(), e.next_action())
    }
}

impl From<SmeToolError> for EnterpriseError {
    fn from(e: SmeToolError) -> Self {
        Self::new(e.code(), e.reason(), e.next_action())
    }
}

impl From<EnterpriseError> for CommandError {
    fn from(e: EnterpriseError) -> Self {
        e.into_command()
    }
}
