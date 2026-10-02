//! Posting-domain errors — the locked 17-code vocabulary
//! (`contracts/v1/error-vocabulary.md`), never a minted code.
//!
//! `PostingError` is the typed rejection raised by the plan decode and the
//! execution-boundary checks inside the handler; `From` maps it onto the
//! kernel's `CommandError` at the UoW boundary. Reasons are safe machine
//! tokens (`posting_unbalanced`, `account_inactive`, …) — callers match on
//! `code`, never on text.

use std::fmt;

use sea_orm::DbErr;

use crate::finance::commands::error::CommandError;
use crate::finance::context::error as vocab;
use crate::finance::context::{ContextError, ValueError};

/// A posting-domain rejection. `code` is always one of the locked contract
/// codes; `reason` is a stable machine token; `next_action` names the
/// permitted retry class.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostingError {
    code: &'static str,
    reason: String,
    next_action: &'static str,
}

impl PostingError {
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

    /// Denied by authority or scope (inactive account, scope mismatch,
    /// posting scope absent on a journal command).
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

    /// The covering period is absent or not `OPEN` — the §5 period gate.
    /// A present-but-closed period flows through
    /// `ContextError::period_not_open`; this is the no-coverage form.
    pub fn period_closed(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::PERIOD_CLOSED,
            reason,
            "post into an OPEN period or obtain an authorized adjustment",
        )
    }

    /// The journal body failed validation: empty lines, a negative or
    /// two-sided amount, malformed amount text, or unequal totals. One code
    /// for the posting-shape class; `reason` carries the exact rule.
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

    /// A well-formed non-functional currency requires conversion provenance
    /// the plan does not carry (`RATE_REQUIRED`; FX packs gate in E01).
    pub fn rate_required(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::RATE_REQUIRED,
            reason,
            "supply conversion provenance or post in the book's functional currency",
        )
    }

    /// The operation is not enabled in this deployment (unmapped command
    /// types never fall through to the legacy record-only path).
    pub fn feature_unavailable(feature: &str) -> Self {
        Self::new(
            vocab::FEATURE_UNAVAILABLE,
            feature.to_string(),
            "do not retry without enabling the feature",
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

    pub fn storage(e: DbErr) -> Self {
        Self::new(
            vocab::DEPENDENCY_UNAVAILABLE,
            format!("storage:{e}"),
            "the write did not commit; resolve the receipt before retrying",
        )
    }
}

impl fmt::Display for PostingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.reason)
    }
}

impl std::error::Error for PostingError {}

impl From<DbErr> for PostingError {
    fn from(e: DbErr) -> Self {
        Self::storage(e)
    }
}

impl From<ContextError> for PostingError {
    fn from(e: ContextError) -> Self {
        // Context errors already carry a locked-vocabulary code.
        Self::new(e.code(), e.reason(), e.next_action())
    }
}

impl From<ValueError> for PostingError {
    fn from(e: ValueError) -> Self {
        // Currency-class errors carry a genuine vocabulary code; the rest of
        // `ValueError` is posting-shape construction below the vocabulary's
        // granularity — reported under UNBALANCED_POSTING with the value's
        // own reason token preserved.
        match e.vocab_code() {
            Some(vocab::INVALID_CURRENCY) => {
                Self::invalid_currency(format!("amount_currency:{}", e.reason()))
            }
            Some(code) => Self::new(code, e.reason(), "supply valid posting inputs"),
            None => Self::unbalanced(format!("amount_invalid:{}", e.reason())),
        }
    }
}

impl From<PostingError> for CommandError {
    fn from(e: PostingError) -> Self {
        CommandError::new(e.code, e.reason, e.next_action)
    }
}
