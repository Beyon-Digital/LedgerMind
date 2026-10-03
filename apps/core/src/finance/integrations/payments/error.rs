//! `finance::integrations::payments::error` — the typed error surface.
//! Mirrors the P01 error vocabulary (`error-vocabulary.md`): every denial
//! carries one of the 17 codes plus a safe `reason` token — never a raw
//! provider response or secret.

use std::fmt;

use crate::finance::commands::CommandError;
use crate::finance::context::ContextError;
use crate::finance::evidence::EvidenceError;
use crate::finance::jobs::JobsError;
use crate::finance::settlements::SettlementError;
use crate::finance::workflow::WorkflowError;

/// One typed error — `code` is the fixed vocabulary, `reason` is a safe
/// `snake_case`/`psp.*` token, `next_action` tells the caller what may
/// happen next.
#[derive(Debug)]
pub struct ProviderError {
    code: &'static str,
    reason: String,
    next_action: &'static str,
}

impl ProviderError {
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

    pub fn forbidden(reason: impl Into<String>) -> Self {
        Self::new("FORBIDDEN", reason, "fix_and_retry")
    }
    pub fn not_found(what: &'static str, id: impl fmt::Display) -> Self {
        Self::new(
            "RESOURCE_NOT_FOUND",
            format!("{what}:{id}"),
            "check_reference",
        )
    }
    pub fn version_conflict(table: &'static str, id: impl fmt::Display) -> Self {
        Self::new(
            "VERSION_CONFLICT",
            format!("{table}:{id}"),
            "refetch_and_retry",
        )
    }
    pub fn idempotency_conflict(reason: impl Into<String>) -> Self {
        Self::new("IDEMPOTENCY_CONFLICT", reason, "replay_same_key")
    }
    pub fn retryable(reason: impl Into<String>) -> Self {
        Self::new("RETRYABLE_CONFLICT", reason, "retry_later")
    }
    pub fn approval_required(reason: impl Into<String>) -> Self {
        Self::new("APPROVAL_REQUIRED", reason, "obtain_approval")
    }
    pub fn approval_stale(reason: impl Into<String>) -> Self {
        Self::new("APPROVAL_STALE", reason, "reissue_and_approve")
    }
    pub fn dependency(reason: impl Into<String>) -> Self {
        Self::new("DEPENDENCY_UNAVAILABLE", reason, "retry_or_escalate")
    }
    pub fn outcome_unknown(reason: impl Into<String>) -> Self {
        Self::new("OUTCOME_UNKNOWN", reason, "reconcile_dispatch")
    }
    pub fn storage(e: sea_orm::DbErr) -> Self {
        Self::new(
            "DEPENDENCY_UNAVAILABLE",
            format!("db:{e}"),
            "retry_or_escalate",
        )
    }
    /// Fold into the command substrate's error type — the UoW converts
    /// this into a DENIED/FAILED receipt.
    pub fn into_command(self) -> CommandError {
        CommandError::new(self.code, self.reason, self.next_action)
    }
}

impl fmt::Display for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{} ({})", self.code, self.reason, self.next_action)
    }
}

impl std::error::Error for ProviderError {}

impl From<sea_orm::DbErr> for ProviderError {
    fn from(e: sea_orm::DbErr) -> Self {
        ProviderError::storage(e)
    }
}
impl From<ContextError> for ProviderError {
    fn from(e: ContextError) -> Self {
        ProviderError::new(e.code(), e.reason().to_string(), e.next_action())
    }
}
impl From<SettlementError> for ProviderError {
    fn from(e: SettlementError) -> Self {
        ProviderError::new(e.code(), e.reason().to_string(), e.next_action())
    }
}
impl From<JobsError> for ProviderError {
    fn from(e: JobsError) -> Self {
        ProviderError::new(e.code(), e.reason().to_string(), e.next_action())
    }
}
impl From<WorkflowError> for ProviderError {
    fn from(e: WorkflowError) -> Self {
        ProviderError::new(e.code(), e.reason().to_string(), e.next_action())
    }
}
impl From<EvidenceError> for ProviderError {
    fn from(e: EvidenceError) -> Self {
        ProviderError::new(e.code(), e.reason().to_string(), e.next_action())
    }
}
impl From<crate::finance::banking::BankingError> for ProviderError {
    fn from(e: crate::finance::banking::BankingError) -> Self {
        ProviderError::new(e.code(), e.reason().to_string(), e.next_action())
    }
}
impl From<crate::finance::commercial::master_data::MasterDataError> for ProviderError {
    fn from(e: crate::finance::commercial::master_data::MasterDataError) -> Self {
        ProviderError::new(e.code(), e.reason().to_string(), e.next_action())
    }
}
impl From<CommandError> for ProviderError {
    fn from(e: CommandError) -> Self {
        ProviderError::new(e.code(), e.reason().to_string(), e.next_action())
    }
}
