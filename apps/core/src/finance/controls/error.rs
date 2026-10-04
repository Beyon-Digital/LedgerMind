//! Lane error type — maps failures onto the §6.5 vocabulary the command
//! kernel records (FORBIDDEN / RESOURCE_NOT_FOUND / VERSION_CONFLICT /
//! IDEMPOTENCY_CONFLICT / FEATURE_UNAVAILABLE / RETRYABLE_CONFLICT /
//! DEPENDENCY_UNAVAILABLE).

use std::fmt;

use crate::finance::commands::error::CommandError;
use crate::finance::context::error as vocab;

/// Control-surface error — a vocab code, a safe reason, and the next
/// action a caller should take.
#[derive(Debug)]
pub struct ControlError {
    code: &'static str,
    reason: String,
    next_action: &'static str,
}

impl ControlError {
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

impl fmt::Display for ControlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.reason)
    }
}

impl std::error::Error for ControlError {}

impl From<ControlError> for CommandError {
    fn from(e: ControlError) -> Self {
        e.into_command()
    }
}

impl From<sea_orm::DbErr> for ControlError {
    fn from(e: sea_orm::DbErr) -> Self {
        ControlError::storage(e)
    }
}

impl From<crate::errors::PersistenceError> for ControlError {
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

impl From<crate::finance::authorization::AuthorizationError> for ControlError {
    fn from(e: crate::finance::authorization::AuthorizationError) -> Self {
        Self::new(e.code(), e.reason(), e.next_action())
    }
}

impl From<CommandError> for ControlError {
    fn from(e: CommandError) -> Self {
        ControlError::new(
            match e.code() {
                c if c == vocab::FORBIDDEN => vocab::FORBIDDEN,
                c if c == vocab::RESOURCE_NOT_FOUND => vocab::RESOURCE_NOT_FOUND,
                c if c == vocab::VERSION_CONFLICT => vocab::VERSION_CONFLICT,
                c if c == vocab::IDEMPOTENCY_CONFLICT => vocab::IDEMPOTENCY_CONFLICT,
                c if c == vocab::RETRYABLE_CONFLICT => vocab::RETRYABLE_CONFLICT,
                c if c == vocab::FEATURE_UNAVAILABLE => vocab::FEATURE_UNAVAILABLE,
                _ => vocab::DEPENDENCY_UNAVAILABLE,
            },
            e.reason().to_string(),
            e.next_action(),
        )
    }
}

impl From<crate::finance::workflow::WorkflowError> for ControlError {
    fn from(e: crate::finance::workflow::WorkflowError) -> Self {
        ControlError::new(
            match e.code() {
                c if c == vocab::FORBIDDEN => vocab::FORBIDDEN,
                c if c == vocab::RESOURCE_NOT_FOUND => vocab::RESOURCE_NOT_FOUND,
                c if c == vocab::VERSION_CONFLICT => vocab::VERSION_CONFLICT,
                c if c == vocab::RETRYABLE_CONFLICT => vocab::RETRYABLE_CONFLICT,
                _ => vocab::DEPENDENCY_UNAVAILABLE,
            },
            format!("workflow:{}", e.reason()),
            e.next_action(),
        )
    }
}
