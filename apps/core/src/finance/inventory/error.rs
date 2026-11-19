//! Inventory-lane errors — the locked 17-code vocabulary
//! (contracts/v1/error-vocabulary.md) with `code + reason + next_action`,
//! mirroring `PayableError`/`DocumentError` so the command kernel wraps
//! domain outcomes in the same failure surface.

use std::fmt;

use crate::finance::commands::error::CommandError;
use crate::finance::context::error as vocab;

/// An inventory-domain failure. `code` is always one of the 17 contract
/// codes; `reason` is a safe machine token; `next_action` tells the
/// caller the permitted class of retry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InventoryError {
    code: &'static str,
    reason: String,
    next_action: &'static str,
}

impl InventoryError {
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
    /// lifecycle for the transition, stock-policy violations that are
    /// policy-fixed (negative stock), backdated movements ahead of
    /// recorded issues, frozen-column violations.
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

    /// A count was computed from a balance that has since changed. The
    /// reason leads with `stale_count`, which the clients match on.
    pub fn stale_count(
        item_id: impl fmt::Display,
        warehouse_id: impl fmt::Display,
        expected: i64,
        actual: i64,
    ) -> Self {
        Self::new(
            vocab::VERSION_CONFLICT,
            format!("stale_count:{item_id}:{warehouse_id}:expected={expected}:actual={actual}"),
            "re-read the balance, count again and resubmit with its current version",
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

    /// A stock draw or reservation exceeds the resource's exact residual
    /// — the typed refusal that keeps quantities non-negative under
    /// concurrency (`insufficient_available` / `insufficient_physical` /
    /// `reservation_overallocate` reasons).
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

    /// A well-formed but unconfigured value — e.g. a costing method or
    /// stock policy the lane does not implement (weighted-average and
    /// non-negative are the only supported vocabularies).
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

impl From<InventoryError> for CommandError {
    fn from(e: InventoryError) -> Self {
        e.into_command()
    }
}

impl From<sea_orm::DbErr> for InventoryError {
    fn from(e: sea_orm::DbErr) -> Self {
        InventoryError::storage(e)
    }
}

impl From<crate::finance::context::ContextError> for InventoryError {
    fn from(e: crate::finance::context::ContextError) -> Self {
        InventoryError::new(e.code(), format!("context:{}", e.reason()), e.next_action())
    }
}

impl From<crate::finance::context::error::ValueError> for InventoryError {
    fn from(e: crate::finance::context::error::ValueError) -> Self {
        let code = e.vocab_code().unwrap_or(vocab::FORBIDDEN);
        InventoryError::new(
            code,
            format!("value:{}", e.reason()),
            "fix the referenced value before retrying",
        )
    }
}

impl From<crate::finance::posting::PostingError> for InventoryError {
    fn from(e: crate::finance::posting::PostingError) -> Self {
        InventoryError::new(e.code(), format!("posting:{}", e.reason()), e.next_action())
    }
}

impl From<CommandError> for InventoryError {
    fn from(e: CommandError) -> Self {
        InventoryError::new(e.code(), format!("command:{}", e.reason()), e.next_action())
    }
}

impl From<crate::errors::PersistenceError> for InventoryError {
    fn from(e: crate::errors::PersistenceError) -> Self {
        InventoryError::dependency(format!("persistence:{e}"))
    }
}

impl From<crate::finance::authorization::AuthorizationError> for InventoryError {
    fn from(e: crate::finance::authorization::AuthorizationError) -> Self {
        InventoryError::new(e.code(), format!("authz:{}", e.reason()), e.next_action())
    }
}
