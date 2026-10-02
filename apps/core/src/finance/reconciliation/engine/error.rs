//! Typed matching-engine errors (handoff §12.2, contract
//! `error-vocabulary.md` v1).
//!
//! Two layers, mirroring `context::error`:
//! - construction-class failures (malformed subject/policy input) carry a
//!   `reason` token below the vocabulary's granularity — `code()` is `None`;
//! - domain rejections carry one of the locked 17 codes, a stable `reason`
//!   token, and the next permitted action. The HTTP status mapping lives in
//!   the API adapter (K03's service layer), never here.

use std::fmt;

use crate::finance::context::error as vocab;

/// A reconciliation-engine failure.
///
/// `code` is either a member of the locked vocabulary or `None` for
/// construction-class input failures. `reason` is a stable machine token —
/// callers match on `code()`/`reason()`, never on `Display`.
#[derive(Debug, Clone, PartialEq)]
pub struct MatchError {
    code: Option<&'static str>,
    reason: String,
    next_action: &'static str,
}

impl MatchError {
    fn new(
        code: Option<&'static str>,
        reason: impl Into<String>,
        next_action: &'static str,
    ) -> Self {
        Self {
            code,
            reason: reason.into(),
            next_action,
        }
    }

    /// The locked-vocabulary machine code where one applies (`None` =
    /// construction-class input error).
    pub fn code(&self) -> Option<&'static str> {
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

    /// Malformed construction input — below the locked vocabulary's
    /// granularity, same posture as `context::ValueError`.
    pub fn malformed(reason: impl Into<String>) -> Self {
        Self::new(None, reason, "fix the input and re-submit")
    }

    /// The selected id is not a member of the candidate set — the engine
    /// NEVER falls back to candidate zero or any other candidate (§12.2).
    pub fn unknown_candidate_id() -> Self {
        Self::new(
            Some(vocab::RESOURCE_NOT_FOUND),
            "unknown_candidate_id",
            "regenerate candidates and select an id the model emitted",
        )
    }

    /// An allocated subject is absent from the current subject set.
    pub fn subject_missing(canonical: &str) -> Self {
        Self::new(
            Some(vocab::RESOURCE_NOT_FOUND),
            format!("subject_missing:{canonical}"),
            "regenerate candidates against the current subject set",
        )
    }

    /// A subject's source version moved between generation and acceptance.
    pub fn version_conflict(canonical: &str, expected: i64, actual: i64) -> Self {
        Self::new(
            Some(vocab::VERSION_CONFLICT),
            format!("subject_version_moved:{canonical}:{expected}->{actual}"),
            "regenerate candidates at the current versions and re-select",
        )
    }

    /// The candidate pins a different policy identity than the caller's.
    pub fn policy_version_mismatch() -> Self {
        Self::new(
            Some(vocab::VERSION_CONFLICT),
            "policy_version_mismatch",
            "regenerate candidates under the current policy revision",
        )
    }

    /// An allocation exceeds the subject's current available residual —
    /// reconciling would over-consume it (§12.2: never beyond residual).
    pub fn insufficient_residual(canonical: &str) -> Self {
        Self::new(
            Some(vocab::INSUFFICIENT_RESIDUAL),
            format!("residual_exceeded:{canonical}"),
            "regenerate candidates against current residuals",
        )
    }

    /// The allocation set does not conserve: recomputed Σ right − Σ left
    /// differs from the recorded difference, or the candidate mixes
    /// currencies. Indicates tampering or a constructed (not generated)
    /// candidate — never retried as-is.
    pub fn conservation_violation(detail: impl Into<String>) -> Self {
        Self::new(
            Some(vocab::UNBALANCED_POSTING),
            detail,
            "re-select from candidates the engine generated",
        )
    }

    /// N:N (many-to-many) matching is explicitly unsupported in this engine —
    /// the typed truth the caller surfaces instead of an exponential search
    /// (§12.2, K02 acceptance).
    pub fn unsupported_many_to_many() -> Self {
        Self::new(
            Some(vocab::FEATURE_UNAVAILABLE),
            "nn_match_unsupported",
            "decompose into 1:1, 1:N, or N:1 candidates, or wait for a bounded N:N algorithm",
        )
    }

    /// Allocations within one candidate span multiple currencies.
    pub fn currency_mismatch() -> Self {
        Self::new(
            Some(vocab::INVALID_CURRENCY),
            "currency_mismatch",
            "reconciliation candidates are single-currency; split by currency first",
        )
    }

    /// A checked decimal operation overflowed — rejected, never wrapped.
    pub fn arithmetic_overflow() -> Self {
        Self::new(
            None,
            "decimal_overflow",
            "reduce magnitudes; the value cannot be represented exactly",
        )
    }
}

impl fmt::Display for MatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.code {
            Some(code) => write!(f, "{code}: {} (next: {})", self.reason, self.next_action),
            None => write!(
                f,
                "match error: {} (next: {})",
                self.reason, self.next_action
            ),
        }
    }
}

impl std::error::Error for MatchError {}
