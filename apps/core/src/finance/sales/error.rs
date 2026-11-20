//! Sales-lane errors — the locked 17-code vocabulary
//! (contracts/v1/error-vocabulary.md) with `code + reason + next_action`,
//! mirroring `ProcurementError` so the command kernel wraps domain outcomes in
//! the same failure surface.

use std::fmt;

use crate::finance::commands::error::CommandError;
use crate::finance::context::error as vocab;

/// A sales-domain failure. `code` is always one of the 17 contract codes;
/// `reason` is a safe machine token; `next_action` tells the caller the
/// permitted class of retry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SalesError {
    code: &'static str,
    reason: String,
    next_action: &'static str,
}

impl SalesError {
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
    /// lifecycle for the transition, validation failures, currency or party
    /// mismatches.
    pub fn forbidden(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::FORBIDDEN,
            reason,
            "re-check authority and the resource lifecycle before retrying",
        )
    }

    /// Referenced row does not exist in this entity scope. A row of another
    /// entity reads exactly like an unknown id, so no existence oracle leaks.
    pub fn not_found(kind: &str, id: impl fmt::Display) -> Self {
        Self::new(
            vocab::RESOURCE_NOT_FOUND,
            format!("{kind}:{id}"),
            "confirm the referenced resource exists in this scope",
        )
    }

    /// Same identity, different recorded material: never retryable.
    pub fn idempotency_conflict(kind: &str, id: impl fmt::Display) -> Self {
        Self::new(
            vocab::IDEMPOTENCY_CONFLICT,
            format!("{kind}:{id}"),
            "do not retry with different material under the same identity",
        )
    }

    /// The row moved since the caller read it; retry after re-reading.
    pub fn version_conflict(kind: &str, id: impl fmt::Display) -> Self {
        Self::new(
            vocab::VERSION_CONFLICT,
            format!("{kind}:{id}"),
            "re-read the current row and resubmit with a fresh expected version",
        )
    }

    /// A quantity asked for exceeds what the order has left.
    pub fn insufficient_residual(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::INSUFFICIENT_RESIDUAL,
            reason,
            "re-read the residuals and transact within them",
        )
    }

    /// Storage or dependency fault: the environment failed the operation.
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

impl From<SalesError> for CommandError {
    fn from(e: SalesError) -> Self {
        e.into_command()
    }
}

impl From<sea_orm::DbErr> for SalesError {
    fn from(e: sea_orm::DbErr) -> Self {
        SalesError::storage(e)
    }
}

impl From<crate::finance::context::ContextError> for SalesError {
    fn from(e: crate::finance::context::ContextError) -> Self {
        SalesError::new(e.code(), format!("context:{}", e.reason()), e.next_action())
    }
}

impl From<crate::finance::context::error::ValueError> for SalesError {
    fn from(e: crate::finance::context::error::ValueError) -> Self {
        let code = e.vocab_code().unwrap_or(vocab::FORBIDDEN);
        SalesError::new(
            code,
            format!("value:{}", e.reason()),
            "fix the referenced value before retrying",
        )
    }
}

impl From<crate::finance::commercial::master_data::MasterDataError> for SalesError {
    fn from(e: crate::finance::commercial::master_data::MasterDataError) -> Self {
        SalesError::new(
            e.code(),
            format!("master_data:{}", e.reason()),
            e.next_action(),
        )
    }
}

impl From<crate::finance::inventory::error::InventoryError> for SalesError {
    fn from(e: crate::finance::inventory::error::InventoryError) -> Self {
        SalesError::new(
            e.code(),
            format!("inventory:{}", e.reason()),
            e.next_action(),
        )
    }
}

impl From<crate::finance::commercial::documents::DocumentError> for SalesError {
    fn from(e: crate::finance::commercial::documents::DocumentError) -> Self {
        SalesError::new(
            e.code(),
            format!("document:{}", e.reason()),
            e.next_action(),
        )
    }
}

impl From<CommandError> for SalesError {
    fn from(e: CommandError) -> Self {
        SalesError::new(e.code(), format!("command:{}", e.reason()), e.next_action())
    }
}

impl From<crate::errors::PersistenceError> for SalesError {
    fn from(e: crate::errors::PersistenceError) -> Self {
        SalesError::dependency(format!("persistence:{e}"))
    }
}

/// A delivery made on behalf of an invoice fails with the sales lane's own code
/// and reason, unchanged: the reason is what the caller maps to words. The
/// conversion lives here, not in the documents lane, so that lane's error type
/// does not depend on the sales lane.
impl From<SalesError> for crate::finance::commercial::documents::DocumentError {
    fn from(e: SalesError) -> Self {
        Self::new(e.code(), e.reason().to_string(), e.next_action())
    }
}
