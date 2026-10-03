//! `SmeToolError` — the error surface for the SME copilot tool lane
//! (§16). Codes come from the locked 17-vocabulary
//! (`contracts/v1/error-vocabulary.md`) and `next_action` names the
//! recovery, matching the house convention (`GroundingError`,
//! `SmeReportError`, ...).

use std::fmt;

use sea_orm::DbErr;

use crate::finance::authorization::AuthorizationError;
use crate::finance::commands::error::CommandError;
use crate::finance::commercial::documents::error::DocumentError;
use crate::finance::context::error::{self as vocab, ContextError};
use crate::finance::evidence::error::EvidenceError;
use crate::finance::payables::error::PayableError;
use crate::finance::posting::error::PostingError;
use crate::finance::receivables::error::ReceivableError;
use crate::finance::reconciliation::service::error::ReconError;
use crate::finance::reporting::sme::error::SmeReportError;
use crate::finance::settlements::error::SettlementError;
use crate::finance::workflow::error::WorkflowError;

/// One error: vocab code + machine-readable reason + recovery next-action.
#[derive(Debug)]
pub struct SmeToolError {
    code: &'static str,
    reason: String,
    next_action: &'static str,
}

impl SmeToolError {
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
    /// unknown args, mode violations, missing capability, bounds.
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

    /// The surface exists but does not carry this request — unknown tool,
    /// or a domain the lane has no accepted service for.
    pub fn feature_unavailable(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::FEATURE_UNAVAILABLE,
            reason,
            "use a tool the lane already declares",
        )
    }
}

impl fmt::Display for SmeToolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.reason)
    }
}

impl std::error::Error for SmeToolError {}

impl From<DbErr> for SmeToolError {
    fn from(err: DbErr) -> Self {
        SmeToolError::retryable(err.to_string())
    }
}

impl From<crate::errors::PersistenceError> for SmeToolError {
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

impl From<AuthorizationError> for SmeToolError {
    fn from(e: AuthorizationError) -> Self {
        Self::new(e.code(), e.reason(), e.next_action())
    }
}

impl From<ContextError> for SmeToolError {
    fn from(e: ContextError) -> Self {
        Self::new(e.code(), e.reason(), e.next_action())
    }
}

impl From<EvidenceError> for SmeToolError {
    fn from(e: EvidenceError) -> Self {
        Self::new(e.code(), e.reason(), e.next_action())
    }
}

impl From<PostingError> for SmeToolError {
    fn from(e: PostingError) -> Self {
        Self::new(e.code(), e.reason(), e.next_action())
    }
}

impl From<WorkflowError> for SmeToolError {
    fn from(e: WorkflowError) -> Self {
        Self::new(e.code(), e.reason(), e.next_action())
    }
}

impl From<CommandError> for SmeToolError {
    fn from(e: CommandError) -> Self {
        Self::new(e.code(), e.reason(), e.next_action())
    }
}

impl From<SmeReportError> for SmeToolError {
    fn from(e: SmeReportError) -> Self {
        Self::new(e.code(), e.reason(), e.next_action())
    }
}

impl From<ReceivableError> for SmeToolError {
    fn from(e: ReceivableError) -> Self {
        Self::new(e.code(), e.reason(), e.next_action())
    }
}

impl From<PayableError> for SmeToolError {
    fn from(e: PayableError) -> Self {
        Self::new(e.code(), e.reason(), e.next_action())
    }
}

impl From<SettlementError> for SmeToolError {
    fn from(e: SettlementError) -> Self {
        Self::new(e.code(), e.reason(), e.next_action())
    }
}

impl From<ReconError> for SmeToolError {
    fn from(e: ReconError) -> Self {
        Self::new(e.code(), e.reason(), e.next_action())
    }
}

impl From<DocumentError> for SmeToolError {
    fn from(e: DocumentError) -> Self {
        Self::new(e.code(), e.reason(), e.next_action())
    }
}
