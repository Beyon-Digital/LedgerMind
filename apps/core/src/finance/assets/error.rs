//! Schedules-lane domain errors — the locked vocabulary
//! (`contracts/v1/error-vocabulary.md`), never a minted code.
//!
//! `AssetsError` mirrors `BooksError`: a typed rejection raised inside the
//! handler, mapped onto the kernel's `CommandError` at the UoW boundary.
//! Reasons are safe machine tokens — callers match on `code`, never on
//! text.

use std::fmt;

use sea_orm::DbErr;

use crate::finance::commands::error::CommandError;
use crate::finance::context::error as vocab;
use crate::finance::context::{ContextError, ValueError};
use crate::finance::fx::error::FxError;
use crate::finance::posting::PostingError;
use crate::finance::workflow::WorkflowError;

/// A schedules-lane rejection. `code` is always one of the locked
/// contract codes; `reason` is a stable machine token; `next_action`
/// names the permitted retry class.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetsError {
    code: &'static str,
    reason: String,
    next_action: &'static str,
}

impl AssetsError {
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

    /// Denied by authority, kind, or scope (a capability miss, a
    /// cross-entity resource, a lifecycle violation).
    pub fn forbidden(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::FORBIDDEN,
            reason,
            "re-check authority and the bound scope before retrying",
        )
    }

    pub fn not_found(kind: &str, id: impl fmt::Display) -> Self {
        Self::new(
            vocab::RESOURCE_NOT_FOUND,
            format!("{kind}:{id}"),
            "confirm the referenced resource exists in this scope",
        )
    }

    /// The covering period is absent or not `OPEN` on the target book.
    pub fn period_closed(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::PERIOD_CLOSED,
            reason,
            "post into an OPEN period or obtain an authorized adjustment",
        )
    }

    /// A posting body or spec failed validation: empty lines, a negative
    /// or two-sided amount, an unbalanced grid, or a malformed spec.
    pub fn unbalanced(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::UNBALANCED_POSTING,
            reason,
            "correct the posting lines and resubmit with a new idempotency key",
        )
    }

    /// A malformed ISO 4217 currency code (`INVALID_CURRENCY`).
    pub fn invalid_currency(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::INVALID_CURRENCY,
            reason,
            "supply a valid ISO 4217 currency code",
        )
    }

    /// A book currency conversion has no bound stored rate
    /// (`RATE_REQUIRED`).
    pub fn rate_required(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::RATE_REQUIRED,
            reason,
            "publish or pin a rate version covering the pair and value date",
        )
    }

    /// A version the commit was bound against moved underneath it.
    pub fn version_conflict(kind: &str, id: impl fmt::Display) -> Self {
        Self::new(
            vocab::VERSION_CONFLICT,
            format!("{kind}:{id}"),
            "re-read the resource and resubmit with a fresh expected version",
        )
    }

    /// Transient conflict — the same request may be retried.
    pub fn retryable(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::RETRYABLE_CONFLICT,
            reason,
            "retry the identical request",
        )
    }

    /// A structural requirement of this deployment is missing.
    pub fn dependency(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::DEPENDENCY_UNAVAILABLE,
            reason,
            "restore the dependency; the command was not applied",
        )
    }

    /// The command needs an approved bound approval that is missing,
    /// pending, or rejected (`APPROVAL_REQUIRED`).
    pub fn approval_required(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::APPROVAL_REQUIRED,
            reason,
            "obtain an approved approval bound to this exact intent",
        )
    }

    /// The bound approval exists but no longer covers the intent
    /// (`APPROVAL_STALE` — expired, revoked, consumed, or out-moved).
    pub fn approval_stale(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::APPROVAL_STALE,
            reason,
            "request a fresh approval for the current intent",
        )
    }

    /// The requested feature is explicitly not implemented — an
    /// unreviewed lease profile, an unimplemented adapter, or an
    /// unsupported allocation method (`FEATURE_UNAVAILABLE`). This lane
    /// reports unavailability rather than approximating a claim.
    pub fn feature_unavailable(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::FEATURE_UNAVAILABLE,
            reason,
            "enable a reviewed profile/adapter or choose a supported method",
        )
    }

    pub fn storage(e: DbErr) -> Self {
        Self::new(
            vocab::DEPENDENCY_UNAVAILABLE,
            format!("storage:{e}"),
            "the write did not commit; resolve the receipt before retrying",
        )
    }
}

impl fmt::Display for AssetsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.reason)
    }
}

impl std::error::Error for AssetsError {}

impl From<DbErr> for AssetsError {
    fn from(e: DbErr) -> Self {
        Self::storage(e)
    }
}

impl From<ContextError> for AssetsError {
    fn from(e: ContextError) -> Self {
        Self::new(e.code(), e.reason(), e.next_action())
    }
}

impl From<PostingError> for AssetsError {
    fn from(e: PostingError) -> Self {
        Self::new(e.code(), e.reason(), e.next_action())
    }
}

impl From<ValueError> for AssetsError {
    fn from(e: ValueError) -> Self {
        match e.vocab_code() {
            Some(vocab::INVALID_CURRENCY) => {
                Self::invalid_currency(format!("amount_currency:{}", e.reason()))
            }
            Some(code) => Self::new(code, e.reason(), "supply valid posting inputs"),
            None => Self::unbalanced(format!("amount_invalid:{}", e.reason())),
        }
    }
}

impl From<WorkflowError> for AssetsError {
    fn from(e: WorkflowError) -> Self {
        Self::new(e.code(), e.reason().to_string(), e.next_action())
    }
}

impl From<FxError> for AssetsError {
    fn from(e: FxError) -> Self {
        Self::new(e.code(), e.reason().to_string(), e.next_action())
    }
}

impl From<AssetsError> for CommandError {
    fn from(e: AssetsError) -> Self {
        CommandError::new(e.code, e.reason, e.next_action)
    }
}

impl From<CommandError> for AssetsError {
    fn from(e: CommandError) -> Self {
        AssetsError::new(e.code(), format!("command:{}", e.reason()), e.next_action())
    }
}

impl From<crate::errors::PersistenceError> for AssetsError {
    fn from(e: crate::errors::PersistenceError) -> Self {
        AssetsError::dependency(format!("persistence:{e}"))
    }
}

impl From<crate::finance::authorization::AuthorizationError> for AssetsError {
    fn from(e: crate::finance::authorization::AuthorizationError) -> Self {
        AssetsError::new(e.code(), format!("authz:{}", e.reason()), e.next_action())
    }
}

impl From<crate::finance::books::BooksError> for AssetsError {
    fn from(e: crate::finance::books::BooksError) -> Self {
        // `BooksError` exposes only code/reason — keep its code verbatim
        // and name the permitted retry class explicitly.
        AssetsError::new(
            e.code(),
            e.reason().to_string(),
            "correct the underlying books projection issue and retry",
        )
    }
}
