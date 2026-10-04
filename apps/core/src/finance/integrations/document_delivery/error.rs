//! Document-delivery errors — the locked 17-code vocabulary
//! (contracts/v1/error-vocabulary.md) with `code + reason + next_action`,
//! mirroring `DocumentError` so the command kernel wraps domain outcomes
//! in the same failure surface.

use std::fmt;

use crate::finance::commands::error::CommandError;
use crate::finance::context::error as vocab;

/// A document-delivery failure. `code` is always one of the 17 contract
/// codes; `reason` is a safe machine token; `next_action` tells the
/// caller the permitted class of retry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliveryError {
    code: &'static str,
    reason: String,
    next_action: &'static str,
}

impl DeliveryError {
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

    /// Denied by authority or lifecycle state: missing capability,
    /// unissued/voided document, missing or invalid recipient, frozen
    /// intent, malformed spec.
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

    /// A well-formed but unconfigured value — e.g. a delivery channel
    /// outside the v1 set.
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

impl From<DeliveryError> for CommandError {
    fn from(e: DeliveryError) -> Self {
        e.into_command()
    }
}

impl From<sea_orm::DbErr> for DeliveryError {
    fn from(e: sea_orm::DbErr) -> Self {
        DeliveryError::storage(e)
    }
}

impl From<crate::finance::context::ContextError> for DeliveryError {
    fn from(e: crate::finance::context::ContextError) -> Self {
        DeliveryError::new(e.code(), format!("context:{}", e.reason()), e.next_action())
    }
}

impl From<crate::finance::context::error::ValueError> for DeliveryError {
    fn from(e: crate::finance::context::error::ValueError) -> Self {
        let code = e.vocab_code().unwrap_or(vocab::FORBIDDEN);
        DeliveryError::new(
            code,
            format!("value:{}", e.reason()),
            "fix the referenced value before retrying",
        )
    }
}

impl From<crate::finance::commercial::documents::DocumentError> for DeliveryError {
    fn from(e: crate::finance::commercial::documents::DocumentError) -> Self {
        DeliveryError::new(
            e.code(),
            format!("documents:{}", e.reason()),
            e.next_action(),
        )
    }
}

impl From<crate::finance::commercial::master_data::MasterDataError> for DeliveryError {
    fn from(e: crate::finance::commercial::master_data::MasterDataError) -> Self {
        DeliveryError::new(
            e.code(),
            format!("master_data:{}", e.reason()),
            e.next_action(),
        )
    }
}

impl From<crate::finance::evidence::EvidenceError> for DeliveryError {
    fn from(e: crate::finance::evidence::EvidenceError) -> Self {
        DeliveryError::new(
            e.code(),
            format!("evidence:{}", e.reason()),
            e.next_action(),
        )
    }
}

impl From<crate::finance::jobs::error::JobsError> for DeliveryError {
    fn from(e: crate::finance::jobs::error::JobsError) -> Self {
        DeliveryError::new(e.code(), format!("jobs:{}", e.reason()), e.next_action())
    }
}

impl From<crate::finance::workflow::WorkflowError> for DeliveryError {
    fn from(e: crate::finance::workflow::WorkflowError) -> Self {
        DeliveryError::new(
            e.code(),
            format!("workflow:{}", e.reason()),
            e.next_action(),
        )
    }
}

impl From<CommandError> for DeliveryError {
    fn from(e: CommandError) -> Self {
        DeliveryError::new(e.code(), format!("command:{}", e.reason()), e.next_action())
    }
}

impl From<crate::errors::PersistenceError> for DeliveryError {
    fn from(e: crate::errors::PersistenceError) -> Self {
        DeliveryError::dependency(format!("persistence:{e}"))
    }
}

impl From<crate::finance::authorization::AuthorizationError> for DeliveryError {
    fn from(e: crate::finance::authorization::AuthorizationError) -> Self {
        DeliveryError::new(e.code(), format!("authz:{}", e.reason()), e.next_action())
    }
}
