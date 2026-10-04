//! Lane error type — maps failures onto the §6.5 vocabulary the command
//! kernel records (FORBIDDEN / RESOURCE_NOT_FOUND / VERSION_CONFLICT /
//! IDEMPOTENCY_CONFLICT / FEATURE_UNAVAILABLE / RETRYABLE_CONFLICT /
//! DEPENDENCY_UNAVAILABLE). Same shape as the sibling lanes.

use std::fmt;

use crate::finance::commands::error::CommandError;
use crate::finance::context::error as vocab;

/// Simulation-surface error — a vocab code, a safe reason, and the next
/// action a caller should take.
#[derive(Debug)]
pub struct SimulationError {
    code: &'static str,
    reason: String,
    next_action: &'static str,
}

impl SimulationError {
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

    #[allow(dead_code)]
    pub fn next_action(&self) -> &'static str {
        self.next_action
    }

    pub fn forbidden(reason: impl Into<String>) -> Self {
        Self::new(vocab::FORBIDDEN, reason, "authorize")
    }

    pub fn not_found(kind: &str, id: impl fmt::Display) -> Self {
        Self::new(vocab::RESOURCE_NOT_FOUND, format!("{kind}:{id}"), "locate")
    }

    pub fn idempotency_conflict(kind: &str, id: impl fmt::Display) -> Self {
        Self::new(
            vocab::IDEMPOTENCY_CONFLICT,
            format!("{kind}:{id}"),
            "replay_same_payload",
        )
    }

    pub fn version_conflict(kind: &str, id: impl fmt::Display) -> Self {
        Self::new(vocab::VERSION_CONFLICT, format!("{kind}:{id}"), "refetch")
    }

    #[allow(dead_code)]
    pub fn feature_unavailable(feature: &str) -> Self {
        Self::new(
            vocab::FEATURE_UNAVAILABLE,
            format!("feature:{feature}"),
            "provision_feature",
        )
    }

    pub fn retryable(reason: impl Into<String>) -> Self {
        Self::new(vocab::RETRYABLE_CONFLICT, reason, "retry")
    }

    pub fn dependency(reason: impl Into<String>) -> Self {
        Self::new(vocab::DEPENDENCY_UNAVAILABLE, reason, "inspect_dependency")
    }

    pub fn storage(e: sea_orm::DbErr) -> Self {
        Self::new(vocab::DEPENDENCY_UNAVAILABLE, format!("db:{e}"), "retry")
    }

    /// Hand the failure to the kernel so nothing persists.
    pub fn into_command(self) -> CommandError {
        CommandError::new(self.code, self.reason, self.next_action)
    }
}

impl fmt::Display for SimulationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.reason)
    }
}

impl std::error::Error for SimulationError {}

impl From<SimulationError> for CommandError {
    fn from(e: SimulationError) -> Self {
        e.into_command()
    }
}

impl From<sea_orm::DbErr> for SimulationError {
    fn from(e: sea_orm::DbErr) -> Self {
        SimulationError::storage(e)
    }
}

impl From<crate::errors::PersistenceError> for SimulationError {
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

impl From<CommandError> for SimulationError {
    fn from(e: CommandError) -> Self {
        Self::new(e.code(), e.reason(), "authorize")
    }
}

impl From<crate::finance::authorization::error::AuthorizationError> for SimulationError {
    fn from(e: crate::finance::authorization::error::AuthorizationError) -> Self {
        Self::new(e.code(), format!("authorization:{e}"), "authorize")
    }
}

impl From<crate::finance::temporal::TemporalError> for SimulationError {
    fn from(e: crate::finance::temporal::TemporalError) -> Self {
        Self::new(e.code(), format!("temporal:{}", e.reason()), "authorize")
    }
}

impl From<crate::finance::context::error::ContextError> for SimulationError {
    fn from(e: crate::finance::context::error::ContextError) -> Self {
        Self::new(e.code(), format!("context:{}", e.reason()), "authorize")
    }
}

impl From<crate::finance::posting::error::PostingError> for SimulationError {
    fn from(e: crate::finance::posting::error::PostingError) -> Self {
        // The posting validator's verdict travels verbatim — a denied
        // hypothetical journal is the same denial through this command.
        Self::new(e.code(), format!("posting:{}", e.reason()), "authorize")
    }
}

impl From<crate::finance::workflow::error::WorkflowError> for SimulationError {
    fn from(e: crate::finance::workflow::error::WorkflowError) -> Self {
        Self::new(e.code(), format!("workflow:{}", e.reason()), "authorize")
    }
}
