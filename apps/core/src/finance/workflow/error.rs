//! Workflow-kernel errors — the locked 17-code vocabulary
//! (contracts/v1/error-vocabulary.md) with `code + reason + next_action`,
//! mirroring `JobsError`/`EvidenceError` shape so domain lanes can wrap
//! workflow outcomes in the same failure surface.

use std::fmt;

use crate::finance::context::error as vocab;

/// A workflow-kernel failure. `code` is always one of the 17 contract
/// codes; `reason` is a safe machine token; `next_action` tells the caller
/// the permitted class of retry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowError {
    code: &'static str,
    reason: String,
    next_action: &'static str,
}

impl WorkflowError {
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

    /// Denied by authority: scope mismatch, self-approval, approver
    /// ineligibility, terminal-state mutation, required-control dismissal.
    pub fn forbidden(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::FORBIDDEN,
            reason,
            "re-check authority and the bound scope before retrying",
        )
    }

    /// The requester tried to decide their own request while another
    /// eligible approver exists (or the sole-approver waiver does not
    /// apply). The stable code/reason stay `FORBIDDEN`/`self_approval`; the
    /// next action says what the caller can do about it.
    pub fn self_approval() -> Self {
        Self::new(
            vocab::FORBIDDEN,
            "self_approval",
            "another eligible approver must decide this request",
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
            "re-read the current row and retry the transition",
        )
    }

    /// Fencing/lease token no longer matches — the owner moved on.
    pub fn lease_lost(kind: &str, id: impl fmt::Display) -> Self {
        Self::new(
            vocab::VERSION_CONFLICT,
            format!("lease_lost:{kind}:{id}"),
            "claim is stale; re-claim under the current fencing token",
        )
    }

    /// Approval authority was required but the bound approval does not
    /// authorize (pending, rejected, or absent).
    pub fn approval_required(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::APPROVAL_REQUIRED,
            reason,
            "obtain a valid approval for this exact intent before executing",
        )
    }

    /// The bound approval or preview's authoritative facts moved —
    /// expiry, consumed, source version, beneficiary, policy revision, or
    /// authorization revision drift.
    pub fn approval_stale(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::APPROVAL_STALE,
            reason,
            "materialize a fresh preview/approval for the current state",
        )
    }

    /// Terminal outcome unknown after transport loss — reconcile via the
    /// recorded receipt/audit trail rather than re-issuing blindly.
    pub fn outcome_unknown(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::OUTCOME_UNKNOWN,
            reason,
            "reconcile the recorded outcome before retrying",
        )
    }

    /// Transient contention — retry after backoff.
    pub fn retryable(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::RETRYABLE_CONFLICT,
            reason,
            "retry after the contending transaction settles",
        )
    }

    /// A required upstream (catalog, routing, contract surface) is not
    /// reachable — retry only after it recovers.
    pub fn dependency(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::DEPENDENCY_UNAVAILABLE,
            reason,
            "restore the upstream dependency before retrying",
        )
    }

    /// The requested operation is not available in this deployment.
    pub fn feature_unavailable(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::FEATURE_UNAVAILABLE,
            reason,
            "enable the feature before retrying",
        )
    }

    /// Storage-layer failure.
    pub fn storage(err: impl fmt::Display) -> Self {
        Self::new(
            vocab::DEPENDENCY_UNAVAILABLE,
            format!("db:{err}"),
            "restore storage before retrying",
        )
    }
}

impl fmt::Display for WorkflowError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.reason)
    }
}

impl std::error::Error for WorkflowError {}

impl From<sea_orm::DbErr> for WorkflowError {
    fn from(err: sea_orm::DbErr) -> Self {
        WorkflowError::retryable(err.to_string())
    }
}

/// Command writes wrap workflow ops in the UoW — translate into the
/// command error surface keeping code/reason/next_action intact.
impl From<WorkflowError> for crate::finance::commands::CommandError {
    fn from(err: WorkflowError) -> Self {
        crate::finance::commands::CommandError::new(err.code(), err.reason(), err.next_action())
    }
}

impl From<crate::finance::jobs::JobsError> for WorkflowError {
    fn from(e: crate::finance::jobs::JobsError) -> Self {
        Self::new(e.code(), e.reason(), e.next_action())
    }
}

impl From<crate::finance::evidence::EvidenceError> for WorkflowError {
    fn from(e: crate::finance::evidence::EvidenceError) -> Self {
        Self::new(e.code(), e.reason(), e.next_action())
    }
}

impl From<crate::errors::PersistenceError> for WorkflowError {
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

impl From<crate::finance::authorization::AuthorizationError> for WorkflowError {
    fn from(e: crate::finance::authorization::AuthorizationError) -> Self {
        Self::new(e.code(), e.reason(), e.next_action())
    }
}
