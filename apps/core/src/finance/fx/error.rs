//! FX-lane errors — the locked 17-code vocabulary
//! (contracts/v1/error-vocabulary.md) with `code + reason + next_action`,
//! mirroring `SettlementError`/`ReceivableError` so the command kernel
//! wraps domain outcomes in the same failure surface.

use std::fmt;

use crate::finance::commands::error::CommandError;
use crate::finance::context::error as vocab;

/// An FX-domain failure. `code` is always one of the 17 contract codes;
/// `reason` is a safe machine token; `next_action` tells the caller the
/// permitted class of retry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FxError {
    code: &'static str,
    reason: String,
    next_action: &'static str,
}

impl FxError {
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
    /// lifecycle for the transition, validation failures, functional-
    /// currency routing, frozen-column violations.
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
            "report the posting inputs — this is a kernel defect",
        )
    }

    /// The transaction currency has no stored rate into the functional
    /// currency at the value date — the command blocks until a feed
    /// publishes one or `fx.rates.manual` records an approved manual
    /// rate. Never silently falls back (§14.1: no default 1:1, no
    /// today's-rate-on-replay).
    pub fn rate_required(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::RATE_REQUIRED,
            reason,
            "publish a feed rate or record an approved manual rate, then retry",
        )
    }

    /// An allocation exceeds the item's open residual or the settlement's
    /// unallocated residual.
    pub fn insufficient_residual(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::INSUFFICIENT_RESIDUAL,
            reason,
            "re-read the residuals and act within them",
        )
    }

    /// A valid approval is required before this command can run.
    pub fn approval_required(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::APPROVAL_REQUIRED,
            reason,
            "request approval for this intent, then retry",
        )
    }

    /// A well-formed but unconfigured value — e.g. an account-role
    /// mapping missing for the book.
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

impl From<FxError> for CommandError {
    fn from(e: FxError) -> Self {
        e.into_command()
    }
}

impl From<sea_orm::DbErr> for FxError {
    fn from(e: sea_orm::DbErr) -> Self {
        FxError::storage(e)
    }
}

impl From<crate::finance::context::ContextError> for FxError {
    fn from(e: crate::finance::context::ContextError) -> Self {
        FxError::new(e.code(), format!("context:{}", e.reason()), e.next_action())
    }
}

impl From<crate::finance::context::error::ValueError> for FxError {
    fn from(e: crate::finance::context::error::ValueError) -> Self {
        let code = e.vocab_code().unwrap_or(vocab::FORBIDDEN);
        FxError::new(
            code,
            format!("value:{}", e.reason()),
            "fix the referenced value before retrying",
        )
    }
}

impl From<crate::finance::posting::PostingError> for FxError {
    fn from(e: crate::finance::posting::PostingError) -> Self {
        FxError::new(e.code(), format!("posting:{}", e.reason()), e.next_action())
    }
}

impl From<crate::finance::workflow::WorkflowError> for FxError {
    fn from(e: crate::finance::workflow::WorkflowError) -> Self {
        FxError::new(
            e.code(),
            format!("workflow:{}", e.reason()),
            e.next_action(),
        )
    }
}

impl From<crate::finance::commercial::documents::error::DocumentError> for FxError {
    fn from(e: crate::finance::commercial::documents::error::DocumentError) -> Self {
        FxError::new(
            e.code(),
            format!("documents:{}", e.reason()),
            e.next_action(),
        )
    }
}

impl From<crate::finance::commercial::master_data::MasterDataError> for FxError {
    fn from(e: crate::finance::commercial::master_data::MasterDataError) -> Self {
        FxError::new(
            e.code(),
            format!("master_data:{}", e.reason()),
            e.next_action(),
        )
    }
}

impl From<crate::finance::receivables::ReceivableError> for FxError {
    fn from(e: crate::finance::receivables::ReceivableError) -> Self {
        FxError::new(
            e.code(),
            format!("receivables:{}", e.reason()),
            e.next_action(),
        )
    }
}

impl From<crate::finance::payables::PayableError> for FxError {
    fn from(e: crate::finance::payables::PayableError) -> Self {
        FxError::new(
            e.code(),
            format!("payables:{}", e.reason()),
            e.next_action(),
        )
    }
}

impl From<crate::finance::settlements::SettlementError> for FxError {
    fn from(e: crate::finance::settlements::SettlementError) -> Self {
        FxError::new(
            e.code(),
            format!("settlements:{}", e.reason()),
            e.next_action(),
        )
    }
}

impl From<crate::finance::jobs::JobsError> for FxError {
    fn from(e: crate::finance::jobs::JobsError) -> Self {
        FxError::new(e.code(), format!("jobs:{}", e.reason()), e.next_action())
    }
}

impl From<crate::finance::evidence::EvidenceError> for FxError {
    fn from(e: crate::finance::evidence::EvidenceError) -> Self {
        FxError::new(
            e.code(),
            format!("evidence:{}", e.reason()),
            e.next_action(),
        )
    }
}

impl From<CommandError> for FxError {
    fn from(e: CommandError) -> Self {
        FxError::new(e.code(), format!("command:{}", e.reason()), e.next_action())
    }
}

impl From<crate::errors::PersistenceError> for FxError {
    fn from(e: crate::errors::PersistenceError) -> Self {
        FxError::dependency(format!("persistence:{e}"))
    }
}

impl From<crate::finance::authorization::AuthorizationError> for FxError {
    fn from(e: crate::finance::authorization::AuthorizationError) -> Self {
        FxError::new(e.code(), format!("authz:{}", e.reason()), e.next_action())
    }
}
