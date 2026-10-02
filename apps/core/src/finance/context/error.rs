//! Typed domain errors for the book/calendar/dimension context module.
//!
//! Two layers are deliberate:
//! - [`ValueError`] — construction/operation failures of the exact value
//!   types (malformed input, scale excess, magnitude overflow). These are
//!   caller-bug class errors raised *before* any domain command exists.
//! - [`ContextError`] — domain rejections on tenant-local context writes.
//!   Every variant carries a `code` drawn ONLY from the locked vocabulary in
//!   `docs/finance-os/contracts/v1/error-vocabulary.md`, plus a stable
//!   machine `reason` token and the next permitted action (envelope fields,
//!   §17.2). The HTTP status mapping lives in the API adapter (P05+).

use std::fmt;

/// Failures constructing or operating on exact value types.
///
/// No variant ever produces a silent zero, a rounded-insecret fallback, or a
/// float-derived value — malformed or out-of-bounds input is rejected
/// explicitly (handoff §5.3, contract `precision-and-rounding.md`).
#[derive(Debug, Clone, PartialEq)]
pub enum ValueError {
    /// Input text could not be parsed into the target type at all.
    Malformed { reason: &'static str },
    /// More fractional digits than the type's fixed scale allows, when the
    /// excess digits carry information (a value with trailing zeros in the
    /// excess positions is still exactly representable and accepted).
    ScaleExceeded {
        max_scale: u32,
        detail: &'static str,
    },
    /// Absolute value exceeds the type's checked magnitude bound.
    MagnitudeOverflow { bound: &'static str },
    /// Operation requires equal currencies and got two different codes.
    CurrencyMismatch,
    /// A currency code is ISO-4217 shaped but not in the supported metadata
    /// table — surfaces as `FEATURE_UNAVAILABLE` at the domain boundary.
    UnsupportedCurrency { code: String },
    /// A currency code is not even ISO-4217 shaped — `INVALID_CURRENCY`.
    InvalidCurrency { raw: String },
    /// A checked arithmetic operation overflowed `Decimal`'s representation.
    /// Result of an operation whose outcome cannot be represented exactly;
    /// the operation is rejected rather than silently wrapped.
    ArithmeticOverflow,
    /// A conversion/residual could not be represented exactly and must not
    /// be silently absorbed.
    InexactConversion { reason: &'static str },
}

impl ValueError {
    /// Stable machine reason token for the envelope's `reason`/`field` slot.
    pub fn reason(&self) -> &'static str {
        match self {
            ValueError::Malformed { reason } => reason,
            ValueError::ScaleExceeded { .. } => "SCALE_EXCEEDED",
            ValueError::MagnitudeOverflow { .. } => "MAGNITUDE_OVERFLOW",
            ValueError::CurrencyMismatch => "CURRENCY_MISMATCH",
            ValueError::UnsupportedCurrency { .. } => "UNSUPPORTED_CURRENCY",
            ValueError::InvalidCurrency { .. } => "MALFORMED_CURRENCY_CODE",
            ValueError::ArithmeticOverflow => "DECIMAL_OVERFLOW",
            ValueError::InexactConversion { reason } => reason,
        }
    }

    /// The locked-vocabulary `code` where one genuinely applies.
    ///
    /// `None` means the failure class is below the vocabulary's granularity
    /// (construction-time validation); the API adapter decides the generic
    /// client status and carries `reason()` — never a message match.
    pub fn vocab_code(&self) -> Option<&'static str> {
        match self {
            ValueError::UnsupportedCurrency { .. } => Some(FEATURE_UNAVAILABLE),
            ValueError::InvalidCurrency { .. } => Some(INVALID_CURRENCY),
            ValueError::CurrencyMismatch => Some(INVALID_CURRENCY),
            _ => None,
        }
    }
}

impl fmt::Display for ValueError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ValueError::Malformed { reason } => write!(f, "malformed value: {reason}"),
            ValueError::ScaleExceeded { max_scale, detail } => {
                write!(f, "value exceeds scale {max_scale}: {detail}")
            }
            ValueError::MagnitudeOverflow { bound } => {
                write!(f, "value exceeds checked bound {bound}")
            }
            ValueError::CurrencyMismatch => {
                write!(f, "operation requires a single currency")
            }
            ValueError::UnsupportedCurrency { code } => {
                write!(f, "currency {code} has no supported metadata profile")
            }
            ValueError::InvalidCurrency { raw } => {
                write!(f, "invalid currency code {raw:?}")
            }
            ValueError::ArithmeticOverflow => {
                write!(f, "checked decimal arithmetic overflowed")
            }
            ValueError::InexactConversion { reason } => {
                write!(f, "inexact conversion: {reason}")
            }
        }
    }
}

impl std::error::Error for ValueError {}

// Locked error vocabulary (`contracts/v1/error-vocabulary.md`) — re-exported
// as associated consts so call sites can never drift from the contract text.
pub const UNAUTHENTICATED: &str = "UNAUTHENTICATED";
pub const FORBIDDEN: &str = "FORBIDDEN";
pub const RESOURCE_NOT_FOUND: &str = "RESOURCE_NOT_FOUND";
pub const VERSION_CONFLICT: &str = "VERSION_CONFLICT";
pub const IDEMPOTENCY_CONFLICT: &str = "IDEMPOTENCY_CONFLICT";
pub const PERIOD_CLOSED: &str = "PERIOD_CLOSED";
pub const UNBALANCED_POSTING: &str = "UNBALANCED_POSTING";
pub const INVALID_CURRENCY: &str = "INVALID_CURRENCY";
pub const RATE_REQUIRED: &str = "RATE_REQUIRED";
pub const INSUFFICIENT_RESIDUAL: &str = "INSUFFICIENT_RESIDUAL";
pub const APPROVAL_REQUIRED: &str = "APPROVAL_REQUIRED";
pub const APPROVAL_STALE: &str = "APPROVAL_STALE";
pub const WRITE_IN_PROGRESS: &str = "WRITE_IN_PROGRESS";
pub const OUTCOME_UNKNOWN: &str = "OUTCOME_UNKNOWN";
pub const FEATURE_UNAVAILABLE: &str = "FEATURE_UNAVAILABLE";
pub const DEPENDENCY_UNAVAILABLE: &str = "DEPENDENCY_UNAVAILABLE";
pub const RETRYABLE_CONFLICT: &str = "RETRYABLE_CONFLICT";

/// Every member of the locked vocabulary — the only `code` values a
/// `ContextError` may carry (asserted by the unit suite).
pub const VOCAB: &[&str] = &[
    UNAUTHENTICATED,
    FORBIDDEN,
    RESOURCE_NOT_FOUND,
    VERSION_CONFLICT,
    IDEMPOTENCY_CONFLICT,
    PERIOD_CLOSED,
    UNBALANCED_POSTING,
    INVALID_CURRENCY,
    RATE_REQUIRED,
    INSUFFICIENT_RESIDUAL,
    APPROVAL_REQUIRED,
    APPROVAL_STALE,
    WRITE_IN_PROGRESS,
    OUTCOME_UNKNOWN,
    FEATURE_UNAVAILABLE,
    DEPENDENCY_UNAVAILABLE,
    RETRYABLE_CONFLICT,
];

/// A domain rejection on the tenant-local context surface.
///
/// `code` is ALWAYS a member of the locked vocabulary; `reason` is a stable
/// machine token refining it; `next_action` is the permitted client recovery
/// step per §17.2 ("the next permitted action").
#[derive(Debug, Clone, PartialEq)]
pub struct ContextError {
    code: &'static str,
    reason: String,
    next_action: &'static str,
}

impl ContextError {
    fn new(code: &'static str, reason: impl Into<String>, next_action: &'static str) -> Self {
        Self {
            code,
            reason: reason.into(),
            next_action,
        }
    }

    /// The locked-vocabulary machine code — never match on `Display`.
    pub fn code(&self) -> &'static str {
        self.code
    }

    /// Stable reason token refining `code` (envelope `reason` field).
    pub fn reason(&self) -> &str {
        &self.reason
    }

    /// The next permitted action the error envelope carries.
    pub fn next_action(&self) -> &'static str {
        self.next_action
    }

    // --- constructors per rejection class --------------------------------

    pub fn not_found(kind: &str, id: impl fmt::Display) -> Self {
        Self::new(
            RESOURCE_NOT_FOUND,
            format!("{kind}:{id}"),
            "verify the identifier belongs to the resolved entity",
        )
    }

    pub fn version_conflict(kind: &str, id: impl fmt::Display, expected: i64) -> Self {
        Self::new(
            VERSION_CONFLICT,
            format!("{kind}:{id}:expected_version={expected}"),
            "re-read the resource and retry with its current version",
        )
    }

    pub fn period_not_open(period_id: impl fmt::Display, state: &str) -> Self {
        Self::new(
            PERIOD_CLOSED,
            format!("period:{period_id}:state={state}"),
            "post into an OPEN period or obtain an authorized adjustment",
        )
    }

    pub fn period_locked(period_id: impl fmt::Display) -> Self {
        Self::new(
            PERIOD_CLOSED,
            format!("period:{period_id}:state=LOCKED"),
            "correct in an open adjustment period; LOCKED has no ordinary reopen",
        )
    }

    pub fn illegal_transition(from: &str, to: &str) -> Self {
        Self::new(
            PERIOD_CLOSED,
            format!("illegal_transition:{from}->{to}"),
            "use a permitted transition (OPEN→SOFT_CLOSED→CLOSED→LOCKED, or authorized reopen)",
        )
    }

    pub fn feature_unavailable(feature: &str) -> Self {
        Self::new(
            FEATURE_UNAVAILABLE,
            feature.to_string(),
            "this capability is gated behind a later acceptance gate",
        )
    }

    pub fn secondary_books_disabled() -> Self {
        Self::feature_unavailable("SECONDARY_BOOKS_DISABLED_UNTIL_E02")
    }

    pub fn fx_disabled() -> Self {
        Self::feature_unavailable("FX_DISABLED_UNTIL_E01")
    }

    pub fn invalid_currency(raw: &str) -> Self {
        Self::new(
            INVALID_CURRENCY,
            format!("malformed:{raw}"),
            "supply an ISO 4217 alphabetic code",
        )
    }

    pub fn unsupported_currency(code: &str) -> Self {
        Self::new(
            FEATURE_UNAVAILABLE,
            format!("unsupported_currency:{code}"),
            "choose a currency from the supported metadata table",
        )
    }

    pub fn primary_already_active(book_id: impl fmt::Display) -> Self {
        Self::new(
            RETRYABLE_CONFLICT,
            format!("active_primary_exists:{book_id}"),
            "archive the existing primary book or keep this book non-primary",
        )
    }

    pub fn overlapping_period(kind: &str, range: &str) -> Self {
        Self::new(
            RETRYABLE_CONFLICT,
            format!("overlapping_{kind}:{range}"),
            "adjust the half-open interval so it does not overlap an existing range",
        )
    }

    pub fn currency_immutable(entity_id: impl fmt::Display) -> Self {
        Self::new(
            FEATURE_UNAVAILABLE,
            format!("functional_currency_immutable:{entity_id}"),
            "a posted entity changes functional currency only via a controlled migration event",
        )
    }

    /// A storage/driver failure surfaced verbatim-ish (never secrets — the
    /// driver's message only, same posture as `PersistenceError::Storage`).
    pub fn storage(e: sea_orm::DbErr) -> Self {
        Self::new(
            DEPENDENCY_UNAVAILABLE,
            format!("storage:{e}"),
            "retry after the storage fault clears",
        )
    }

    /// A serialization/unique race loss — always retryable per the bounded
    /// whole-transaction retry contract (§6.5).
    pub fn retryable(detail: impl Into<String>) -> Self {
        Self::new(
            RETRYABLE_CONFLICT,
            detail.into(),
            "retry the whole command after re-reading current state",
        )
    }
}

impl fmt::Display for ContextError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}: {} (next: {})",
            self.code, self.reason, self.next_action
        )
    }
}

impl std::error::Error for ContextError {}

impl From<sea_orm::DbErr> for ContextError {
    fn from(e: sea_orm::DbErr) -> Self {
        // Unique-constraint violations from the serialized guard/index layer
        // are race losses, not storage faults — callers that can name the
        // constraint map them earlier; this is the safe default.
        match e.sql_err() {
            Some(sea_orm::SqlErr::UniqueConstraintViolation(_)) => {
                ContextError::retryable(format!("unique_violation:{e}"))
            }
            _ => ContextError::storage(e),
        }
    }
}
