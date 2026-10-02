//! Jobs substrate errors — the locked 17-code vocabulary
//! (contracts/v1/error-vocabulary.md) with `code + reason + next_action`,
//! mirroring `commands::CommandError`/`authorization::AuthorizationError`.

use std::fmt;

use crate::finance::context::error as vocab;

/// A substrate failure. `code` is always one of the 17 contract codes;
/// `reason` is a safe machine token; `next_action` names the permitted
/// class of retry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobsError {
    code: &'static str,
    reason: String,
    next_action: &'static str,
}

impl JobsError {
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

    /// Input/binding rejected: bound violations, mismatched digests on a
    /// claimed identity, cross-scope references.
    pub fn forbidden(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::FORBIDDEN,
            reason,
            "correct the rejected input/binding before retrying",
        )
    }

    pub fn not_found(kind: &str, id: impl fmt::Display) -> Self {
        Self::new(
            vocab::RESOURCE_NOT_FOUND,
            format!("{kind}:{id}"),
            "confirm the referenced row exists in this scope",
        )
    }

    /// Same dedupe/identity key, different recorded payload — never
    /// retryable (inbox digest mismatch, outbox restage drift).
    pub fn idempotency_conflict(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::IDEMPOTENCY_CONFLICT,
            reason,
            "do not retry with this identity; issue a new key",
        )
    }

    /// A fenced write missed — the lease it carries no longer owns the row
    /// (reclaimed by a live worker, or terminally resolved). The expired
    /// worker must not retry the write.
    pub fn lease_lost(kind: &str, id: impl fmt::Display) -> Self {
        Self::new(
            vocab::VERSION_CONFLICT,
            format!("lease_lost:{kind}:{id}"),
            "the row belongs to a newer lease; abandon this write",
        )
    }

    /// An optimistic-concurrency check failed that is not lease-shaped
    /// (e.g. an illegal state transition the row moved past).
    pub fn version_conflict(kind: &str, id: impl fmt::Display) -> Self {
        Self::new(
            vocab::VERSION_CONFLICT,
            format!("{kind}:{id}"),
            "re-read the row and resubmit against the current state",
        )
    }

    /// The outcome of an external effect cannot be established — park for
    /// reconciliation, never blindly retry (§7.3).
    pub fn outcome_unknown(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::OUTCOME_UNKNOWN,
            reason,
            "reconcile by the stable execution identity before retrying",
        )
    }

    /// Transient conflict (claim race, lock timeout) — retryable as-is.
    pub fn retryable(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::RETRYABLE_CONFLICT,
            reason,
            "retry the identical request",
        )
    }

    /// Structural dependency missing (storage, routing, decode drift).
    pub fn dependency(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::DEPENDENCY_UNAVAILABLE,
            reason,
            "restore the dependency; the write did not commit",
        )
    }

    /// A handler/connector outside the allowlist was referenced.
    pub fn feature_unavailable(feature: &str) -> Self {
        Self::new(
            vocab::FEATURE_UNAVAILABLE,
            feature.to_string(),
            "do not retry without registering the handler",
        )
    }

    pub fn storage(e: sea_orm::DbErr) -> Self {
        Self::new(
            vocab::DEPENDENCY_UNAVAILABLE,
            format!("storage:{e}"),
            "the write did not commit; resolve the row before retrying",
        )
    }
}

impl fmt::Display for JobsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.reason)
    }
}

impl std::error::Error for JobsError {}

impl From<sea_orm::DbErr> for JobsError {
    fn from(e: sea_orm::DbErr) -> Self {
        Self::storage(e)
    }
}

impl From<crate::errors::PersistenceError> for JobsError {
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

impl From<crate::finance::authorization::AuthorizationError> for JobsError {
    fn from(e: crate::finance::authorization::AuthorizationError) -> Self {
        Self::new(e.code(), e.reason(), e.next_action())
    }
}
