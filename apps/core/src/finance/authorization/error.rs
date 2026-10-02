//! Error envelope for the authorization kernel — same (code, reason,
//! next_action) shape as `context::ContextError`, restricted to the locked
//! §8.5 vocabulary (17 codes, reused via `finance::context::error` consts —
//! single source, no drift).

use std::fmt;

use sea_orm::DbErr;

use crate::finance::context::error as vocab;

/// Authorization-layer failure. `code` is a locked vocabulary code; `reason`
/// is a stable `snake_case` token machines can assert on; `next_action`
/// names the caller's defined recovery path.
#[derive(Debug)]
pub struct AuthorizationError {
    code: &'static str,
    reason: String,
    next_action: &'static str,
}

impl AuthorizationError {
    pub fn code(&self) -> &'static str {
        self.code
    }
    pub fn reason(&self) -> &str {
        &self.reason
    }
    pub fn next_action(&self) -> &'static str {
        self.next_action
    }
    /// The stable vocabulary code the caller should match on.
    pub fn vocab_code(&self) -> &'static str {
        self.code
    }

    /// Caller presented no authenticated principal at all.
    pub fn unauthenticated(reason: impl Into<String>) -> Self {
        Self {
            code: vocab::UNAUTHENTICATED,
            reason: reason.into(),
            next_action: "REAUTHENTICATE",
        }
    }
    /// Authenticated principal lacks the required authority — membership
    /// missing/ended/suspended, entity suspended, claim consumed/revoked/
    /// replayed, or a tenant↔entity binding mismatch.
    pub fn forbidden(reason: impl Into<String>) -> Self {
        Self {
            code: vocab::FORBIDDEN,
            reason: reason.into(),
            next_action: "FAIL_CLOSED",
        }
    }
    /// Referenced catalog object does not exist in the caller's scope.
    /// Used instead of leaking that the row exists elsewhere (BOLA).
    pub fn not_found(kind: &str, id: impl fmt::Display) -> Self {
        Self {
            code: vocab::RESOURCE_NOT_FOUND,
            reason: format!("{kind}:{id}"),
            next_action: "FAIL_CLOSED",
        }
    }
    /// Authority changed between resolution/mint and acceptance — the
    /// caller must re-resolve and re-mint.
    pub fn retryable(reason: impl Into<String>) -> Self {
        Self {
            code: vocab::RETRYABLE_CONFLICT,
            reason: reason.into(),
            next_action: "RETRY",
        }
    }
    /// Catalog storage unreadable/unwritable or catalog data corrupt.
    /// Authority checks fail closed through this code.
    pub fn dependency(reason: impl Into<String>) -> Self {
        Self {
            code: vocab::DEPENDENCY_UNAVAILABLE,
            reason: reason.into(),
            next_action: "RETRY_LATER",
        }
    }
    /// Underlying storage error.
    pub fn storage(e: DbErr) -> Self {
        Self::dependency(format!("storage:{e}"))
    }
}

impl fmt::Display for AuthorizationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.code, self.reason)
    }
}

impl std::error::Error for AuthorizationError {}

impl From<DbErr> for AuthorizationError {
    fn from(e: DbErr) -> Self {
        AuthorizationError::storage(e)
    }
}
