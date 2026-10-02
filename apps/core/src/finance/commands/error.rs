//! Command kernel errors — the locked 17-code vocabulary
//! (contracts/v1/error-vocabulary.md) with `code + reason + next_action`,
//! mirroring the `AuthorizationError`/`ContextError` shape.

use std::fmt;

use crate::finance::context::error as vocab;

/// A command-kernel failure. `code` is always one of the 17 contract codes;
/// `reason` is a safe machine token; `next_action` tells the caller the
/// permitted class of retry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandError {
    code: &'static str,
    reason: String,
    next_action: &'static str,
}

impl CommandError {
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

    /// Denied by authority: scope mismatch, claim rejection, cross-actor
    /// receipt access.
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

    /// Same idempotency key, different recorded payload — never retryable.
    pub fn idempotency_conflict() -> Self {
        Self::new(
            vocab::IDEMPOTENCY_CONFLICT,
            "payload_digest_mismatch",
            "do not retry with this key; issue a new idempotency key",
        )
    }

    /// A committed receipt exists in the (impossible) in-flight state, or a
    /// same-key submission is provably still executing.
    pub fn write_in_progress() -> Self {
        Self::new(
            vocab::WRITE_IN_PROGRESS,
            "receipt_in_flight",
            "poll the receipt; do not submit a duplicate",
        )
    }

    /// The outcome cannot be established (uncertain commit acknowledgement);
    /// resolve by stable receipt/effect identity before retrying.
    pub fn outcome_unknown() -> Self {
        Self::new(
            vocab::OUTCOME_UNKNOWN,
            "commit_acknowledgement_uncertain",
            "resolve the receipt by (operation, idempotency_key) before retrying",
        )
    }

    /// Transient conflict (claim race, lock timeout, serialization) — the
    /// same request may be retried.
    pub fn retryable(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::RETRYABLE_CONFLICT,
            reason,
            "retry the identical request",
        )
    }

    /// A structural requirement of this deployment is missing (routing,
    /// catalog authority, local schema).
    pub fn dependency(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::DEPENDENCY_UNAVAILABLE,
            reason,
            "restore the dependency; the command was not applied",
        )
    }

    /// The operation is not available in this deployment/configuration.
    pub fn feature_unavailable(feature: &str) -> Self {
        Self::new(
            vocab::FEATURE_UNAVAILABLE,
            feature.to_string(),
            "do not retry without enabling the feature",
        )
    }

    /// A version the command was bound against moved underneath it.
    pub fn version_conflict(kind: &str, id: impl fmt::Display) -> Self {
        Self::new(
            vocab::VERSION_CONFLICT,
            format!("{kind}:{id}"),
            "re-read the resource and resubmit with a fresh expected version",
        )
    }

    pub fn storage(e: sea_orm::DbErr) -> Self {
        Self::new(
            vocab::DEPENDENCY_UNAVAILABLE,
            format!("storage:{e}"),
            "the write did not commit; resolve the receipt before retrying",
        )
    }
}

impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.reason)
    }
}

impl std::error::Error for CommandError {}

impl From<sea_orm::DbErr> for CommandError {
    fn from(e: sea_orm::DbErr) -> Self {
        Self::storage(e)
    }
}

impl From<crate::errors::PersistenceError> for CommandError {
    fn from(e: crate::errors::PersistenceError) -> Self {
        use crate::errors::PersistenceError as P;
        match e {
            P::TenantResolution(_) => {
                Self::new(vocab::RESOURCE_NOT_FOUND, e.to_string(), "check tenant id")
            }
            P::SiloRouting(_) | P::Config(_) | P::Storage(_) => Self::new(
                vocab::DEPENDENCY_UNAVAILABLE,
                e.to_string(),
                "restore tenant routing before retrying",
            ),
        }
    }
}

impl From<crate::finance::authorization::AuthorizationError> for CommandError {
    fn from(e: crate::finance::authorization::AuthorizationError) -> Self {
        // Authorization errors already carry the locked vocabulary.
        Self::new(e.code(), e.reason(), e.next_action())
    }
}

impl From<crate::finance::context::ContextError> for CommandError {
    fn from(e: crate::finance::context::ContextError) -> Self {
        // Context errors already carry a locked-vocabulary code.
        Self::new(e.code(), e.reason(), e.next_action())
    }
}
