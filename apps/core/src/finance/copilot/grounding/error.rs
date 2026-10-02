//! `GroundingError` — the read-side error surface for the copilot grounding
//! lane (§16). Codes come from the locked 17-vocabulary
//! (`contracts/v1/error-vocabulary.md`) and `next_action` names the recovery,
//! matching the house convention. Command-path operations (`record_note`,
//! `bridge::execute`) surface `CommandError` instead — this error converts
//! into it losslessly for the write-side callers that nest here.

use std::fmt;

use sea_orm::DbErr;

use crate::finance::authorization::AuthorizationError;
use crate::finance::commands::error::CommandError;
use crate::finance::context::error::{self as vocab, ContextError};
use crate::finance::evidence::error::EvidenceError;
use crate::finance::posting::error::PostingError;
use crate::finance::workflow::error::WorkflowError;

/// One error: vocab code + machine-readable reason + recovery next-action.
#[derive(Debug)]
pub struct GroundingError {
    code: &'static str,
    reason: String,
    next_action: &'static str,
}

impl GroundingError {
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

    /// Authorization/validation rejection that can never succeed verbatim —
    /// this includes the unbounded-query refusal (a limit is structural, not
    /// retriable with the same payload).
    pub fn forbidden(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::FORBIDDEN,
            reason,
            "re-check authority and the bound scope before retrying",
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

    /// The surface exists but does not bridge this operation yet.
    pub fn feature_unavailable(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::FEATURE_UNAVAILABLE,
            reason,
            "use an operation the lane already bridges",
        )
    }
}

impl fmt::Display for GroundingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.reason)
    }
}

impl std::error::Error for GroundingError {}

impl From<DbErr> for GroundingError {
    fn from(err: DbErr) -> Self {
        GroundingError::retryable(err.to_string())
    }
}

impl From<crate::errors::PersistenceError> for GroundingError {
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

impl From<AuthorizationError> for GroundingError {
    fn from(e: AuthorizationError) -> Self {
        Self::new(e.code(), e.reason(), e.next_action())
    }
}

impl From<EvidenceError> for GroundingError {
    fn from(e: EvidenceError) -> Self {
        Self::new(e.code(), e.reason(), e.next_action())
    }
}

impl From<PostingError> for GroundingError {
    fn from(e: PostingError) -> Self {
        Self::new(e.code(), e.reason(), e.next_action())
    }
}

impl From<ContextError> for GroundingError {
    fn from(e: ContextError) -> Self {
        Self::new(e.code(), e.reason(), e.next_action())
    }
}

impl From<WorkflowError> for GroundingError {
    fn from(e: WorkflowError) -> Self {
        Self::new(e.code(), e.reason(), e.next_action())
    }
}

/// Command writes wrap grounding ops in the UoW — translate into the command
/// error surface keeping code/reason/next_action intact.
impl From<GroundingError> for CommandError {
    fn from(err: GroundingError) -> Self {
        CommandError::new(err.code(), err.reason(), err.next_action())
    }
}
