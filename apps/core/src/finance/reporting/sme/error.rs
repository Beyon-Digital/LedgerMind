//! SME-reporting errors — the locked 17-code vocabulary
//! (contracts/v1/error-vocabulary.md) with `code + reason + next_action`,
//! mirroring `ReceivableError`/`SettlementError` so the command kernel
//! and read perimeter wrap read outcomes in the same failure surface.

use std::fmt;

use crate::finance::commands::error::CommandError;
use crate::finance::context::error as vocab;

/// An sme-reporting failure. `code` is always one of the 17 contract
/// codes; `reason` is a safe machine token; `next_action` tells the
/// caller the permitted class of retry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmeReportError {
    code: &'static str,
    reason: String,
    next_action: &'static str,
}

impl SmeReportError {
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

    /// Denied by authority or argument shape: missing capability, a
    /// malformed/incompatible cursor, an inverted date range, or a
    /// bucket-shape violation.
    pub fn forbidden(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::FORBIDDEN,
            reason,
            "re-check authority and the request shape before retrying",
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

    /// A well-formed but unconfigured value — e.g. an account role with
    /// no mapping in this book/currency.
    pub fn feature_unavailable(feature: &str) -> Self {
        Self::new(
            vocab::FEATURE_UNAVAILABLE,
            format!("feature_unavailable:{feature}"),
            "map the account role or fix the reference before retrying",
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

impl From<SmeReportError> for CommandError {
    fn from(e: SmeReportError) -> Self {
        e.into_command()
    }
}

impl From<sea_orm::DbErr> for SmeReportError {
    fn from(e: sea_orm::DbErr) -> Self {
        SmeReportError::storage(e)
    }
}

impl From<crate::finance::context::ContextError> for SmeReportError {
    fn from(e: crate::finance::context::ContextError) -> Self {
        SmeReportError::new(e.code(), format!("context:{}", e.reason()), e.next_action())
    }
}

impl From<crate::finance::context::error::ValueError> for SmeReportError {
    fn from(e: crate::finance::context::error::ValueError) -> Self {
        let code = e.vocab_code().unwrap_or(vocab::FORBIDDEN);
        SmeReportError::new(
            code,
            format!("value:{}", e.reason()),
            "fix the referenced value before retrying",
        )
    }
}

impl From<crate::finance::authorization::AuthorizationError> for SmeReportError {
    fn from(e: crate::finance::authorization::AuthorizationError) -> Self {
        SmeReportError::new(e.code(), format!("authz:{}", e.reason()), e.next_action())
    }
}

impl From<crate::finance::commercial::master_data::MasterDataError> for SmeReportError {
    fn from(e: crate::finance::commercial::master_data::MasterDataError) -> Self {
        SmeReportError::new(
            e.code(),
            format!("master_data:{}", e.reason()),
            e.next_action(),
        )
    }
}

impl From<crate::errors::PersistenceError> for SmeReportError {
    fn from(e: crate::errors::PersistenceError) -> Self {
        SmeReportError::dependency(format!("persistence:{e}"))
    }
}

impl From<CommandError> for SmeReportError {
    fn from(e: CommandError) -> Self {
        SmeReportError::new(e.code(), format!("command:{}", e.reason()), e.next_action())
    }
}
