//! Payables-lane errors — the locked 17-code vocabulary
//! (contracts/v1/error-vocabulary.md) with `code + reason + next_action`,
//! mirroring `DocumentError`/`MasterDataError`/`ReceivableError` so the
//! command kernel wraps domain outcomes in the same failure surface.

use std::fmt;

use crate::finance::commands::error::CommandError;
use crate::finance::context::error as vocab;

/// A payables-domain failure. `code` is always one of the 17 contract
/// codes; `reason` is a safe machine token; `next_action` tells the
/// caller the permitted class of retry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PayableError {
    code: &'static str,
    reason: String,
    next_action: &'static str,
}

impl PayableError {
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
    /// lifecycle/hold state for the transition, validation failures,
    /// frozen-column violations, beneficiary-pin drift.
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
            "report the allocation inputs — this is a kernel defect",
        )
    }

    /// An allocation exceeds the item's open residual or the settlement's
    /// unallocated residual — the typed refusal that keeps balances
    /// non-negative under concurrency.
    pub fn insufficient_residual(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::INSUFFICIENT_RESIDUAL,
            reason,
            "re-read the residuals and allocate within them",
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

    /// A well-formed but unconfigured value — e.g. an allocation in a
    /// currency the entity does not book.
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

impl From<PayableError> for CommandError {
    fn from(e: PayableError) -> Self {
        e.into_command()
    }
}

impl From<sea_orm::DbErr> for PayableError {
    fn from(e: sea_orm::DbErr) -> Self {
        PayableError::storage(e)
    }
}

impl From<crate::finance::context::ContextError> for PayableError {
    fn from(e: crate::finance::context::ContextError) -> Self {
        PayableError::new(e.code(), format!("context:{}", e.reason()), e.next_action())
    }
}

impl From<crate::finance::context::error::ValueError> for PayableError {
    fn from(e: crate::finance::context::error::ValueError) -> Self {
        let code = e.vocab_code().unwrap_or(vocab::FORBIDDEN);
        PayableError::new(
            code,
            format!("value:{}", e.reason()),
            "fix the referenced value before retrying",
        )
    }
}

impl From<crate::finance::posting::PostingError> for PayableError {
    fn from(e: crate::finance::posting::PostingError) -> Self {
        PayableError::new(e.code(), format!("posting:{}", e.reason()), e.next_action())
    }
}

impl From<crate::finance::workflow::WorkflowError> for PayableError {
    fn from(e: crate::finance::workflow::WorkflowError) -> Self {
        PayableError::new(
            e.code(),
            format!("workflow:{}", e.reason()),
            e.next_action(),
        )
    }
}

impl From<crate::finance::commercial::documents::error::DocumentError> for PayableError {
    fn from(e: crate::finance::commercial::documents::error::DocumentError) -> Self {
        PayableError::new(
            e.code(),
            format!("documents:{}", e.reason()),
            e.next_action(),
        )
    }
}

impl From<crate::finance::commercial::master_data::MasterDataError> for PayableError {
    fn from(e: crate::finance::commercial::master_data::MasterDataError) -> Self {
        PayableError::new(
            e.code(),
            format!("master_data:{}", e.reason()),
            e.next_action(),
        )
    }
}

impl From<CommandError> for PayableError {
    fn from(e: CommandError) -> Self {
        PayableError::new(e.code(), format!("command:{}", e.reason()), e.next_action())
    }
}

impl From<crate::errors::PersistenceError> for PayableError {
    fn from(e: crate::errors::PersistenceError) -> Self {
        PayableError::dependency(format!("persistence:{e}"))
    }
}

impl From<crate::finance::authorization::AuthorizationError> for PayableError {
    fn from(e: crate::finance::authorization::AuthorizationError) -> Self {
        PayableError::new(e.code(), format!("authz:{}", e.reason()), e.next_action())
    }
}

// The issue hook returns failures into C02's error surface; the impl
// lives here so the documents crate stays lane-free until wiring.
impl From<PayableError> for crate::finance::commercial::documents::error::DocumentError {
    fn from(e: PayableError) -> Self {
        Self::new(
            e.code(),
            format!("payables:{}", e.reason()),
            e.next_action(),
        )
    }
}
