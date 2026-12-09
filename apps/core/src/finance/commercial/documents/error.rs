//! Commercial document-kernel errors — the locked 17-code vocabulary
//! (contracts/v1/error-vocabulary.md) with `code + reason + next_action`,
//! mirroring `MasterDataError` so the command kernel wraps domain
//! outcomes in the same failure surface.

use std::fmt;

use crate::finance::commands::error::CommandError;
use crate::finance::context::error as vocab;

/// A document-kernel failure. `code` is always one of the 17 contract
/// codes; `reason` is a safe machine token; `next_action` tells the
/// caller the permitted class of retry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentError {
    code: &'static str,
    reason: String,
    next_action: &'static str,
}

impl DocumentError {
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
    /// status for the transition, validation failures on input material,
    /// frozen-column violations.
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

    /// The accounting period covering the posting date is not open.
    pub fn period_closed(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::PERIOD_CLOSED,
            reason,
            "post in an open period or reopen the period through its own command",
        )
    }

    /// The assembled journal does not balance — a construction fault in
    /// the posting adapter, never silently persisted.
    pub fn unbalanced_posting(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::UNBALANCED_POSTING,
            reason,
            "report the document inputs — this is a kernel defect",
        )
    }

    /// The document currency is well-formed but not the entity's
    /// functional currency; foreign-currency documents need conversion
    /// provenance (E01 bound).
    pub fn rate_required(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::RATE_REQUIRED,
            reason,
            "supply conversion provenance or the functional currency",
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

    /// A well-formed but unconfigured value — e.g. a currency code
    /// outside the reviewed supported table.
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
        let reason = reason.into();
        // A missing account choice is the workspace's to fix, not a fault.
        let next_action = if reason.starts_with("role_unmapped:") {
            "choose an account for this posting role, then retry"
        } else {
            "inspect storage/dependency health before retrying"
        };
        Self::new(vocab::DEPENDENCY_UNAVAILABLE, reason, next_action)
    }

    pub fn storage(e: sea_orm::DbErr) -> Self {
        Self::dependency(format!("db:{e}"))
    }

    /// Bridge the domain error into the command kernel's envelope.
    pub fn into_command(self) -> CommandError {
        CommandError::new(self.code, self.reason, self.next_action)
    }
}

impl From<DocumentError> for CommandError {
    fn from(e: DocumentError) -> Self {
        e.into_command()
    }
}

impl From<sea_orm::DbErr> for DocumentError {
    fn from(e: sea_orm::DbErr) -> Self {
        DocumentError::storage(e)
    }
}

impl From<crate::finance::context::ContextError> for DocumentError {
    fn from(e: crate::finance::context::ContextError) -> Self {
        DocumentError::new(e.code(), format!("context:{}", e.reason()), e.next_action())
    }
}

impl From<crate::finance::context::error::ValueError> for DocumentError {
    fn from(e: crate::finance::context::error::ValueError) -> Self {
        let code = e.vocab_code().unwrap_or(vocab::FORBIDDEN);
        DocumentError::new(
            code,
            format!("value:{}", e.reason()),
            "fix the referenced value before retrying",
        )
    }
}

impl From<crate::finance::posting::PostingError> for DocumentError {
    fn from(e: crate::finance::posting::PostingError) -> Self {
        DocumentError::new(e.code(), format!("posting:{}", e.reason()), e.next_action())
    }
}

impl From<crate::finance::workflow::WorkflowError> for DocumentError {
    fn from(e: crate::finance::workflow::WorkflowError) -> Self {
        DocumentError::new(
            e.code(),
            format!("workflow:{}", e.reason()),
            e.next_action(),
        )
    }
}

impl From<crate::finance::evidence::EvidenceError> for DocumentError {
    fn from(e: crate::finance::evidence::EvidenceError) -> Self {
        DocumentError::new(
            e.code(),
            format!("evidence:{}", e.reason()),
            e.next_action(),
        )
    }
}

impl From<crate::finance::commercial::master_data::MasterDataError> for DocumentError {
    fn from(e: crate::finance::commercial::master_data::MasterDataError) -> Self {
        DocumentError::new(
            e.code(),
            format!("master_data:{}", e.reason()),
            e.next_action(),
        )
    }
}

impl From<crate::finance::receivables::ReceivableError> for DocumentError {
    fn from(e: crate::finance::receivables::ReceivableError) -> Self {
        DocumentError::new(
            e.code(),
            format!("receivables:{}", e.reason()),
            e.next_action(),
        )
    }
}

impl From<crate::finance::fx::error::FxError> for DocumentError {
    fn from(e: crate::finance::fx::error::FxError) -> Self {
        DocumentError::new(e.code(), format!("fx:{}", e.reason()), e.next_action())
    }
}

impl From<CommandError> for DocumentError {
    fn from(e: CommandError) -> Self {
        DocumentError::new(e.code(), format!("command:{}", e.reason()), e.next_action())
    }
}

impl From<crate::errors::PersistenceError> for DocumentError {
    fn from(e: crate::errors::PersistenceError) -> Self {
        DocumentError::dependency(format!("persistence:{e}"))
    }
}

impl From<crate::finance::authorization::AuthorizationError> for DocumentError {
    fn from(e: crate::finance::authorization::AuthorizationError) -> Self {
        DocumentError::new(e.code(), format!("authz:{}", e.reason()), e.next_action())
    }
}
