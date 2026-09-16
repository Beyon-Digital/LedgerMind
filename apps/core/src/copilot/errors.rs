//! Exception hierarchy for the AI Copilot subsystem.
//!
//! Port of `finops_api.copilot.errors`: one distinct failure mode each, so
//! callers and property tests can assert on the precise cause. Each variant
//! carries the offending identifier both as a structured field and inside its
//! human-readable message.

use std::fmt;

/// A required LM configuration variable was absent/empty at engine init — the
/// copilot fails fast naming the variable and issues no LM request
/// (Requirements 2.2, 1.2 posture).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopilotConfigError {
    pub variable_name: String,
}

impl CopilotConfigError {
    pub fn new(variable_name: impl Into<String>) -> Self {
        Self {
            variable_name: variable_name.into(),
        }
    }
}

impl fmt::Display for CopilotConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} is missing or empty", self.variable_name)
    }
}

impl std::error::Error for CopilotConfigError {}

/// The acting tenant's grounding could not be assembled (routing failure) —
/// the request fails closed: no advisory output, no command submission
/// (Requirement 11.2 fail-closed posture / Req 3.6 of the copilot spec).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroundingUnavailableError {
    pub tenant_id: String,
}

impl GroundingUnavailableError {
    pub fn new(tenant_id: impl Into<String>) -> Self {
        Self {
            tenant_id: tenant_id.into(),
        }
    }
}

impl fmt::Display for GroundingUnavailableError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Grounding is unavailable: the Connection_Resolver returned no \
             connection for tenant_id={:?}",
            self.tenant_id
        )
    }
}

impl std::error::Error for GroundingUnavailableError {}

/// The append-only audit store could not record an action — the action is
/// blocked: no advisory output and no command submission until it recovers
/// (Requirement 11.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditUnavailableError {
    pub tenant_id: String,
}

impl AuditUnavailableError {
    pub fn new(tenant_id: impl Into<String>) -> Self {
        Self {
            tenant_id: tenant_id.into(),
        }
    }
}

impl fmt::Display for AuditUnavailableError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "AI action audit store is unavailable; blocking the action for \
             tenant_id={:?}",
            self.tenant_id
        )
    }
}

impl std::error::Error for AuditUnavailableError {}

/// A scope-gated action lacked its required operation scope in the acting
/// context — denied before submission: no command, no ledger change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthorizationDeniedError {
    pub required_scope: String,
    pub action: Option<String>,
}

impl AuthorizationDeniedError {
    pub fn new(required_scope: impl Into<String>, action: Option<String>) -> Self {
        Self {
            required_scope: required_scope.into(),
            action,
        }
    }
}

impl fmt::Display for AuthorizationDeniedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.action {
            None => write!(
                f,
                "Authorization denied: missing required scope {:?}",
                self.required_scope
            ),
            Some(action) => write!(
                f,
                "Authorization denied for action {:?}: missing required scope {:?}",
                action, self.required_scope
            ),
        }
    }
}

impl std::error::Error for AuthorizationDeniedError {}

/// Store-layer failure: either the persistence stack failed (routed as such)
/// or the requested row does not exist in the acting tenant's scope (the
/// reference `KeyError`, Requirement 6.5-style isolation).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CopilotStoreError {
    Persistence(crate::errors::PersistenceError),
    NotFound(String),
}

impl fmt::Display for CopilotStoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CopilotStoreError::Persistence(e) => write!(f, "{e}"),
            CopilotStoreError::NotFound(what) => write!(f, "not found: {what}"),
        }
    }
}

impl std::error::Error for CopilotStoreError {}

impl From<crate::errors::PersistenceError> for CopilotStoreError {
    fn from(e: crate::errors::PersistenceError) -> Self {
        CopilotStoreError::Persistence(e)
    }
}
