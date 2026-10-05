//! Secondary-books domain errors — the locked vocabulary
//! (`contracts/v1/error-vocabulary.md`), never a minted code.
//!
//! `BooksError` mirrors `PostingError`: a typed rejection raised inside the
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

/// A secondary-books rejection. `code` is always one of the locked
/// contract codes; `reason` is a stable machine token; `next_action`
/// names the permitted retry class.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BooksError {
    code: &'static str,
    reason: String,
    next_action: &'static str,
}

impl BooksError {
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

    /// Denied by authority, kind, or scope (a non-SECONDARY book in a
    /// secondary-only path, a cross-entity book, a capability miss).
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

    /// The journal/map body failed validation: empty lines, a negative or
    /// two-sided amount, an unequal per-book balance, a malformed
    /// treatment, or a non-64-hex digest.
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

    /// A book currency conversion has no bound stored rate (`RATE_REQUIRED`).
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

    pub fn storage(e: DbErr) -> Self {
        Self::new(
            vocab::DEPENDENCY_UNAVAILABLE,
            format!("storage:{e}"),
            "the write did not commit; resolve the receipt before retrying",
        )
    }
}

impl fmt::Display for BooksError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.reason)
    }
}

impl std::error::Error for BooksError {}

impl From<DbErr> for BooksError {
    fn from(e: DbErr) -> Self {
        Self::storage(e)
    }
}

impl From<ContextError> for BooksError {
    fn from(e: ContextError) -> Self {
        // Context errors already carry a locked-vocabulary code.
        Self::new(e.code(), e.reason(), e.next_action())
    }
}

impl From<PostingError> for BooksError {
    fn from(e: PostingError) -> Self {
        Self::new(e.code(), e.reason(), e.next_action())
    }
}

impl From<ValueError> for BooksError {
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

impl From<WorkflowError> for BooksError {
    fn from(e: WorkflowError) -> Self {
        Self::new(e.code(), e.reason().to_string(), e.next_action())
    }
}

impl From<FxError> for BooksError {
    fn from(e: FxError) -> Self {
        Self::new(e.code(), e.reason().to_string(), e.next_action())
    }
}

impl From<BooksError> for CommandError {
    fn from(e: BooksError) -> Self {
        CommandError::new(e.code, e.reason, e.next_action)
    }
}

impl From<CommandError> for BooksError {
    fn from(e: CommandError) -> Self {
        BooksError::new(e.code(), format!("command:{}", e.reason()), e.next_action())
    }
}

impl From<crate::errors::PersistenceError> for BooksError {
    fn from(e: crate::errors::PersistenceError) -> Self {
        BooksError::dependency(format!("persistence:{e}"))
    }
}

impl From<crate::finance::authorization::AuthorizationError> for BooksError {
    fn from(e: crate::finance::authorization::AuthorizationError) -> Self {
        BooksError::new(e.code(), format!("authz:{}", e.reason()), e.next_action())
    }
}
