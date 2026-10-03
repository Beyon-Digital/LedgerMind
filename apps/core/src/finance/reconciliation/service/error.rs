//! Reconciliation-service errors — the locked 17-code vocabulary
//! (contracts/v1/error-vocabulary.md) with `code + reason + next_action`,
//! mirroring `SettlementError`/`BankingError` so the command kernel wraps
//! domain outcomes in the same failure surface.

use std::fmt;

use crate::finance::commands::error::CommandError;
use crate::finance::context::error as vocab;

/// A reconciliation-domain failure. `code` is always one of the 17
/// contract codes; `reason` is a safe machine token; `next_action` tells
/// the caller the permitted class of retry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReconError {
    code: &'static str,
    reason: String,
    next_action: &'static str,
}

impl ReconError {
    /// Construct a coded domain rejection.
    pub fn new(code: &'static str, reason: impl Into<String>, next_action: &'static str) -> Self {
        Self {
            code,
            reason: reason.into(),
            next_action,
        }
    }

    /// The locked-vocabulary machine code.
    pub fn code(&self) -> &'static str {
        self.code
    }

    /// Stable reason token (envelope `reason` field).
    pub fn reason(&self) -> &str {
        &self.reason
    }

    /// The next permitted action the error envelope carries.
    pub fn next_action(&self) -> &'static str {
        self.next_action
    }

    /// Denied by authority or lifecycle state: missing capability, wrong
    /// state for the transition, session/line membership violations,
    /// construction faults in the declared spec.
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

    /// A member's residual cannot cover its proposed allocation.
    pub fn insufficient_residual(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::INSUFFICIENT_RESIDUAL,
            reason,
            "re-read the residuals and act within them",
        )
    }

    /// A well-formed but unconfigured value — e.g. the bank account has
    /// no ledger/clearing account to fund through, or the counterpart
    /// account number does not resolve in the book's chart.
    pub fn feature_unavailable(feature: &str) -> Self {
        Self::new(
            vocab::FEATURE_UNAVAILABLE,
            format!("feature_unavailable:{feature}"),
            "fix the configuration or reference before retrying",
        )
    }

    /// Transient contention — e.g. a second session opening on the same
    /// bank account — retry after the conflicting operation settles.
    pub fn retryable(reason: impl Into<String>) -> Self {
        Self::new(
            vocab::RETRYABLE_CONFLICT,
            reason,
            "retry after the conflicting operation settles",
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

    /// Storage error adapter.
    pub fn storage(e: sea_orm::DbErr) -> Self {
        Self::dependency(format!("db:{e}"))
    }

    /// Bridge the domain error into the command kernel's envelope.
    pub fn into_command(self) -> CommandError {
        CommandError::new(self.code, self.reason, self.next_action)
    }
}

impl From<ReconError> for CommandError {
    fn from(e: ReconError) -> Self {
        e.into_command()
    }
}

impl From<sea_orm::DbErr> for ReconError {
    fn from(e: sea_orm::DbErr) -> Self {
        ReconError::storage(e)
    }
}

impl From<crate::finance::context::ContextError> for ReconError {
    fn from(e: crate::finance::context::ContextError) -> Self {
        ReconError::new(e.code(), format!("context:{}", e.reason()), e.next_action())
    }
}

impl From<crate::finance::context::error::ValueError> for ReconError {
    fn from(e: crate::finance::context::error::ValueError) -> Self {
        let code = e.vocab_code().unwrap_or(vocab::FORBIDDEN);
        ReconError::new(
            code,
            format!("value:{}", e.reason()),
            "fix the referenced value before retrying",
        )
    }
}

impl From<crate::finance::reconciliation::engine::error::MatchError> for ReconError {
    fn from(e: crate::finance::reconciliation::engine::error::MatchError) -> Self {
        // Engine construction errors carry no vocabulary code — they are
        // FORBIDDEN-class domain rejections at the service boundary.
        ReconError::new(
            e.code().unwrap_or(vocab::FORBIDDEN),
            format!("match:{}", e.reason()),
            e.next_action(),
        )
    }
}

impl From<crate::finance::settlements::error::SettlementError> for ReconError {
    fn from(e: crate::finance::settlements::error::SettlementError) -> Self {
        ReconError::new(
            e.code(),
            format!("settlements:{}", e.reason()),
            e.next_action(),
        )
    }
}

impl From<crate::finance::workflow::WorkflowError> for ReconError {
    fn from(e: crate::finance::workflow::WorkflowError) -> Self {
        ReconError::new(
            e.code(),
            format!("workflow:{}", e.reason()),
            e.next_action(),
        )
    }
}

impl From<crate::finance::commercial::documents::error::DocumentError> for ReconError {
    fn from(e: crate::finance::commercial::documents::error::DocumentError) -> Self {
        ReconError::new(
            e.code(),
            format!("documents:{}", e.reason()),
            e.next_action(),
        )
    }
}

impl From<crate::finance::authorization::AuthorizationError> for ReconError {
    fn from(e: crate::finance::authorization::AuthorizationError) -> Self {
        ReconError::new(e.code(), format!("authz:{}", e.reason()), e.next_action())
    }
}

impl From<CommandError> for ReconError {
    fn from(e: CommandError) -> Self {
        ReconError::new(e.code(), format!("command:{}", e.reason()), e.next_action())
    }
}

impl From<crate::errors::PersistenceError> for ReconError {
    fn from(e: crate::errors::PersistenceError) -> Self {
        ReconError::dependency(format!("persistence:{e}"))
    }
}

impl fmt::Display for ReconError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}: {} (next: {})",
            self.code, self.reason, self.next_action
        )
    }
}

impl std::error::Error for ReconError {}
