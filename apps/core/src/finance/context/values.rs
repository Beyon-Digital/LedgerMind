//! Exact financial value types (P04, contract `precision-and-rounding.md` v1).
//!
//! Every financial quantity is a checked newtype over `rust_decimal::Decimal`.
//! The rules are non-negotiable (FIN-003):
//! - no `f32`/`f64` anywhere in construction, arithmetic, or serialization;
//! - no parse-errors-to-zero, no silent magnitude/scale fallback;
//! - checked arithmetic — overflow is a typed error, never a wrapped value;
//! - a `Money` value always carries its [`CurrencyCode`];
//! - rates/quantities keep their own scales — never money's scale.
//!
//! ## Checked bounds (see also contract table)
//!
//! | Type | Storage | Scale | Checked bound (reason) |
//! |---|---|---|---|
//! | `Money` | `NUMERIC(28,4)` | 4 | `\|v\| < 1e24` (24 integer digits) |
//! | `Quantity` | `NUMERIC(28,8)` | 8 | `\|v\| < 1e20` |
//! | `UnitPrice` | `NUMERIC(28,8)` | 8 | `\|v\| < 1e20` |
//! | `FxRate` | `NUMERIC(38,12)` | 12 | `\|v\| < 1e4` (see below) |
//! | `Percentage` | `NUMERIC(9,6)` | 6 | `\|v\| < 1e3` |
//! | `AccountingDate` | `DATE` | — | `chrono::NaiveDate` range |
//!
//! `Decimal`'s mantissa is 96-bit (`Decimal::MAX ≈ 7.9e28`). Bounds are chosen
//! so that EVERY offered operation is provably non-overflowing at the bound:
//!
//! - `Money + Money`: `< 2e24 < Decimal::MAX`
//! - `Money × FxRate`: `< 1e24 × 1e4 = 1e28 < 7.9e28` (≈7.9× headroom)
//! - `Money × Percentage`: `< 1e24 × 1e3 = 1e27 < Decimal::MAX`
//! - `Quantity × UnitPrice` reaches at most `1e40` in the worst case — there is
//!   no static bound that makes it safe in general, so the operation uses
//!   `checked_mul` and rejects overflow explicitly (an extension whose exact
//!   product exceeds the money bound is rejected, not silently absorbed).
//!
//! `FxRate`'s 1e4 bound is the *conversion* bound (the proof above), far above
//! any real-world rate including hyperinflationary quotes; the storage column
//! `NUMERIC(38,12)` is wider — values inside storage bounds but outside the
//! conversion bound are rejected by the constructor.

use rust_decimal::prelude::ToPrimitive;
use rust_decimal::{Decimal, RoundingStrategy};
use std::cmp::Ordering;
use std::fmt;
use std::str::FromStr;

use super::error::ValueError;

// ---------------------------------------------------------------------------
// shared helpers
// ---------------------------------------------------------------------------

/// Exactness gate: `value` must round-trip unchanged at `scale` fractional
/// digits. Values with excess-but-zero fractional digits (e.g. `1.23000` at
/// scale 4) are exactly representable and accepted; any carried information
/// beyond the scale is rejected — never silently rounded.
fn require_representable(
    value: &Decimal,
    scale: u32,
    detail: &'static str,
) -> Result<(), ValueError> {
    if value.round_dp(scale) == *value {
        Ok(())
    } else {
        Err(ValueError::ScaleExceeded {
            max_scale: scale,
            detail,
        })
    }
}

fn require_magnitude(
    value: &Decimal,
    bound: Decimal,
    bound_text: &'static str,
) -> Result<(), ValueError> {
    if value.abs() < bound {
        Ok(())
    } else {
        Err(ValueError::MagnitudeOverflow { bound: bound_text })
    }
}

fn parse_decimal(raw: &str, reason: &'static str) -> Result<Decimal, ValueError> {
    Decimal::from_str(raw.trim()).map_err(|_| ValueError::Malformed { reason })
}

/// `10^n` as a `Decimal` bound constant.
fn pow10(n: u32) -> Decimal {
    Decimal::from(10u128.pow(n))
}

// ---------------------------------------------------------------------------
// CurrencyCode + supported-currency metadata
// ---------------------------------------------------------------------------

/// ISO 4217 alphabetic currency code — validated shape, checked metadata.
///
/// Parsing validates *form* only; [`CurrencyCode::metadata`] resolves the
/// supported profile (minor-unit exponent). A well-formed but unconfigured
/// code is an explicit `FEATURE_UNAVAILABLE`, never a guessed default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CurrencyCode([u8; 3]);

impl CurrencyCode {
    /// Parse an ISO 4217 alphabetic code — exactly three ASCII `A–Z` letters.
    pub fn parse(raw: &str) -> Result<CurrencyCode, ValueError> {
        let t = raw.trim();
        let b = t.as_bytes();
        if b.len() == 3 && b.iter().all(|c| c.is_ascii_uppercase()) {
            Ok(CurrencyCode([b[0], b[1], b[2]]))
        } else {
            Err(ValueError::InvalidCurrency {
                raw: raw.to_string(),
            })
        }
    }

    pub fn as_str(&self) -> &str {
        // Constructed only from ASCII bytes — always valid UTF-8.
        std::str::from_utf8(&self.0).expect("CurrencyCode is ASCII")
    }

    /// The supported-currency metadata row, if configured.
    ///
    /// Returns `FEATURE_UNAVAILABLE`-mappable `UnsupportedCurrency` for a
    /// well-formed code outside the reviewed table (ADR-0009: an explicit
    /// unsupported state beats a fake profile).
    pub fn metadata(&self) -> Result<CurrencyMeta, ValueError> {
        SUPPORTED_CURRENCIES
            .iter()
            .find(|m| m.code == *self)
            .copied()
            .ok_or_else(|| ValueError::UnsupportedCurrency {
                code: self.as_str().to_string(),
            })
    }

    /// Minor-unit exponent (`10^exp` minor units per major unit).
    pub fn minor_units(&self) -> Result<u32, ValueError> {
        Ok(self.metadata()?.minor_units)
    }
}

impl fmt::Display for CurrencyCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Reviewed currency metadata — the provider-boundary conversion contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CurrencyMeta {
    pub code: CurrencyCode,
    /// ISO 4217 exponent: minor units per one major unit (`10^exp`).
    pub minor_units: u32,
}

const fn cc(s: &'static str) -> CurrencyCode {
    let b = s.as_bytes();
    assert!(b.len() == 3, "currency code must be 3 letters");
    CurrencyCode([b[0], b[1], b[2]])
}

/// The approved supported-currency table: ISO 4217 exponent metadata for the
/// currencies the product may be provisioned with. Well-formed codes outside
/// this table resolve to `FEATURE_UNAVAILABLE` until a reviewed pack adds them.
pub const SUPPORTED_CURRENCIES: &[CurrencyMeta] = &[
    CurrencyMeta {
        code: cc("AED"),
        minor_units: 2,
    },
    CurrencyMeta {
        code: cc("AUD"),
        minor_units: 2,
    },
    CurrencyMeta {
        code: cc("BDT"),
        minor_units: 2,
    },
    CurrencyMeta {
        code: cc("BHD"),
        minor_units: 3,
    },
    CurrencyMeta {
        code: cc("CAD"),
        minor_units: 2,
    },
    CurrencyMeta {
        code: cc("CHF"),
        minor_units: 2,
    },
    CurrencyMeta {
        code: cc("CNY"),
        minor_units: 2,
    },
    CurrencyMeta {
        code: cc("EUR"),
        minor_units: 2,
    },
    CurrencyMeta {
        code: cc("GBP"),
        minor_units: 2,
    },
    CurrencyMeta {
        code: cc("HKD"),
        minor_units: 2,
    },
    CurrencyMeta {
        code: cc("IDR"),
        minor_units: 2,
    },
    CurrencyMeta {
        code: cc("ILS"),
        minor_units: 2,
    },
    CurrencyMeta {
        code: cc("INR"),
        minor_units: 2,
    },
    CurrencyMeta {
        code: cc("JPY"),
        minor_units: 0,
    },
    CurrencyMeta {
        code: cc("KES"),
        minor_units: 2,
    },
    CurrencyMeta {
        code: cc("KWD"),
        minor_units: 3,
    },
    CurrencyMeta {
        code: cc("MXN"),
        minor_units: 2,
    },
    CurrencyMeta {
        code: cc("MYR"),
        minor_units: 2,
    },
    CurrencyMeta {
        code: cc("NGN"),
        minor_units: 2,
    },
    CurrencyMeta {
        code: cc("NZD"),
        minor_units: 2,
    },
    CurrencyMeta {
        code: cc("OMR"),
        minor_units: 3,
    },
    CurrencyMeta {
        code: cc("PHP"),
        minor_units: 2,
    },
    CurrencyMeta {
        code: cc("PKR"),
        minor_units: 2,
    },
    CurrencyMeta {
        code: cc("QAR"),
        minor_units: 2,
    },
    CurrencyMeta {
        code: cc("SAR"),
        minor_units: 2,
    },
    CurrencyMeta {
        code: cc("SGD"),
        minor_units: 2,
    },
    CurrencyMeta {
        code: cc("THB"),
        minor_units: 2,
    },
    CurrencyMeta {
        code: cc("USD"),
        minor_units: 2,
    },
    CurrencyMeta {
        code: cc("VND"),
        minor_units: 0,
    },
    CurrencyMeta {
        code: cc("ZAR"),
        minor_units: 2,
    },
];

/// Approved provisioning defaults (handoff §5.5): a legacy/seed entity with
/// no supplied jurisdiction receives this reviewed profile — never a guessed
/// locale, never a hidden fallback.
pub const DEFAULT_FUNCTIONAL_CURRENCY: CurrencyCode = cc("USD");
pub const DEFAULT_ACCOUNTING_TIMEZONE: &str = "UTC";
pub const DEFAULT_PROFILE_KIND: &str = "GENERIC_SME";
pub const DEFAULT_PROFILE_VERSION: &str = "1";

// ---------------------------------------------------------------------------
// Money — NUMERIC(28,4), scale 4, |v| < 1e24
// ---------------------------------------------------------------------------

pub const MONEY_SCALE: u32 = 4;
/// `|amount| < MONEY_MAX_MAGNITUDE` — NUMERIC(28,4) permits 24 integer digits.
pub const MONEY_MAX_TEXT: &str = "1e24 (NUMERIC(28,4))";

/// An exact monetary amount, always paired with its currency.
///
/// The amount renders at most 4 fractional digits (`NUMERIC(28,4)`); a value
/// that cannot be represented exactly at scale 4 is rejected, not rounded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Money {
    amount: Decimal,
    currency: CurrencyCode,
}

impl Money {
    /// Construct from an exact `Decimal` (scale ≤4 after exact-rescale,
    /// magnitude `< 1e24`).
    pub fn new(amount: Decimal, currency: CurrencyCode) -> Result<Money, ValueError> {
        require_representable(&amount, MONEY_SCALE, "money requires ≤4 fractional digits")?;
        require_magnitude(&amount, pow10(24), MONEY_MAX_TEXT)?;
        Ok(Money { amount, currency })
    }

    /// Parse `"-?digits[.digits]"` — exact decimal parse, never float.
    pub fn parse(raw: &str, currency: CurrencyCode) -> Result<Money, ValueError> {
        Self::new(parse_decimal(raw, "MONEY_PARSE")?, currency)
    }

    /// Exact zero for a currency.
    pub fn zero(currency: CurrencyCode) -> Money {
        Money {
            amount: Decimal::ZERO,
            currency,
        }
    }

    pub fn amount(&self) -> Decimal {
        self.amount
    }
    pub fn currency(&self) -> CurrencyCode {
        self.currency
    }
    pub fn is_zero(&self) -> bool {
        self.amount.is_zero()
    }
    pub fn is_negative(&self) -> bool {
        self.amount.is_sign_negative()
    }

    /// Exact add — same currency only; overflow-rejecting.
    pub fn checked_add(&self, other: &Money) -> Result<Money, ValueError> {
        self.require_same_currency(other)?;
        Money::new(
            self.amount
                .checked_add(other.amount)
                .ok_or(ValueError::ArithmeticOverflow)?,
            self.currency,
        )
    }

    /// Exact subtract — same currency only; overflow-rejecting.
    pub fn checked_sub(&self, other: &Money) -> Result<Money, ValueError> {
        self.require_same_currency(other)?;
        Money::new(
            self.amount
                .checked_sub(other.amount)
                .ok_or(ValueError::ArithmeticOverflow)?,
            self.currency,
        )
    }

    pub fn checked_neg(&self) -> Result<Money, ValueError> {
        Money::new(
            Decimal::ZERO
                .checked_sub(self.amount)
                .ok_or(ValueError::ArithmeticOverflow)?,
            self.currency,
        )
    }

    pub fn abs(&self) -> Money {
        Money {
            amount: self.amount.abs(),
            currency: self.currency,
        }
    }

    pub fn cmp_same(&self, other: &Money) -> Result<Ordering, ValueError> {
        self.require_same_currency(other)?;
        Ok(self.amount.cmp(&other.amount))
    }

    fn require_same_currency(&self, other: &Money) -> Result<(), ValueError> {
        if self.currency == other.currency {
            Ok(())
        } else {
            Err(ValueError::CurrencyMismatch)
        }
    }

    /// Convert to the rate's quote currency with explicit rounding —
    /// produces a [`CurrencyConversion`] recording the exact residual.
    ///
    /// `rate.base` must equal this money's currency. The bound proof in the
    /// module docs makes the multiply non-overflowing; rounding is the
    /// locked HALF_EVEN policy and the residual is preserved exactly.
    pub fn convert(&self, rate: &FxRate) -> Result<CurrencyConversion, ValueError> {
        if rate.base != self.currency {
            return Err(ValueError::CurrencyMismatch);
        }
        if rate.value.is_zero() {
            return Err(ValueError::InexactConversion {
                reason: "ZERO_RATE",
            });
        }
        let exact = self
            .amount
            .checked_mul(rate.value)
            .ok_or(ValueError::ArithmeticOverflow)?;
        let rounded =
            exact.round_dp_with_strategy(MONEY_SCALE, RoundingStrategy::MidpointNearestEven);
        let residual = exact - rounded;
        Money::new(rounded, rate.quote)?; // re-checks bounds post-round
        Ok(CurrencyConversion {
            source_amount: self.amount,
            source_currency: self.currency,
            functional_amount: rounded,
            functional_currency: rate.quote,
            direction: ConversionDirection::BaseToQuote,
            rate: *rate,
            rounding_mode: RoundingMode::HalfEven,
            rounding_residual: residual,
        })
    }

    /// Integer minor units at the provider boundary (`contract`: "External
    /// payment amounts convert to integer minor units only at the provider
    /// boundary using the configured currency metadata").
    ///
    /// `123.4500 USD → 12345`. Inexact conversion (fractional remainder
    /// beyond the currency's exponent) is REJECTED — never truncated.
    pub fn to_minor_units(self) -> Result<i64, ValueError> {
        let exp = self.currency.minor_units()?;
        let scaled = self
            .amount
            .checked_mul(pow10(exp))
            .ok_or(ValueError::ArithmeticOverflow)?;
        if scaled.fract() != Decimal::ZERO {
            return Err(ValueError::InexactConversion {
                reason: "MINOR_UNITS_FRACTION",
            });
        }
        // Exactness was proven above (fract == 0); to_i64 is then exact and
        // only fails when the minor-unit count itself exceeds i64 — a typed
        // rejection, never a truncation.
        scaled.to_i64().ok_or(ValueError::ArithmeticOverflow)
    }
}

impl fmt::Display for Money {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.amount, self.currency)
    }
}

// ---------------------------------------------------------------------------
// Quantity — NUMERIC(28,8), scale 8, |v| < 1e20
// ---------------------------------------------------------------------------

pub const QUANTITY_SCALE: u32 = 8;
pub const QUANTITY_MAX_TEXT: &str = "1e20 (NUMERIC(28,8))";

/// An exact unit quantity (counts, hours, stock) — never money's scale.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quantity(Decimal);

impl Quantity {
    pub fn new(value: Decimal) -> Result<Quantity, ValueError> {
        require_representable(
            &value,
            QUANTITY_SCALE,
            "quantity requires ≤8 fractional digits",
        )?;
        require_magnitude(&value, pow10(20), QUANTITY_MAX_TEXT)?;
        Ok(Quantity(value))
    }

    pub fn parse(raw: &str) -> Result<Quantity, ValueError> {
        Self::new(parse_decimal(raw, "QUANTITY_PARSE")?)
    }

    pub fn value(&self) -> Decimal {
        self.0
    }
    pub fn is_zero(&self) -> bool {
        self.0.is_zero()
    }

    pub fn checked_add(&self, other: &Quantity) -> Result<Quantity, ValueError> {
        Quantity::new(
            self.0
                .checked_add(other.0)
                .ok_or(ValueError::ArithmeticOverflow)?,
        )
    }

    pub fn checked_sub(&self, other: &Quantity) -> Result<Quantity, ValueError> {
        Quantity::new(
            self.0
                .checked_sub(other.0)
                .ok_or(ValueError::ArithmeticOverflow)?,
        )
    }
}

impl fmt::Display for Quantity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

// ---------------------------------------------------------------------------
// UnitPrice — NUMERIC(28,8), scale 8, |v| < 1e20, carries its currency
// ---------------------------------------------------------------------------

pub const UNIT_PRICE_SCALE: u32 = 8;
pub const UNIT_PRICE_MAX_TEXT: &str = "1e20 (NUMERIC(28,8))";

/// An exact per-unit price with its currency — scale 8, NOT money's scale.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnitPrice {
    amount: Decimal,
    currency: CurrencyCode,
}

impl UnitPrice {
    pub fn new(amount: Decimal, currency: CurrencyCode) -> Result<UnitPrice, ValueError> {
        require_representable(
            &amount,
            UNIT_PRICE_SCALE,
            "unit price requires ≤8 fractional digits",
        )?;
        require_magnitude(&amount, pow10(20), UNIT_PRICE_MAX_TEXT)?;
        Ok(UnitPrice { amount, currency })
    }

    pub fn parse(raw: &str, currency: CurrencyCode) -> Result<UnitPrice, ValueError> {
        Self::new(parse_decimal(raw, "UNIT_PRICE_PARSE")?, currency)
    }

    pub fn amount(&self) -> Decimal {
        self.amount
    }
    pub fn currency(&self) -> CurrencyCode {
        self.currency
    }

    /// Exact extension `quantity × unit price` under the locked rounding
    /// policy — returns the rounded [`Money`] plus the explicit residual
    /// (`contract`: residuals are explicit and deterministic, never parked).
    ///
    /// The multiply is `checked_mul`: an extension whose exact product cannot
    /// be represented overflows to a typed error, not a wrapped value.
    pub fn extended(&self, quantity: &Quantity) -> Result<RoundedAmount, ValueError> {
        let exact = quantity
            .0
            .checked_mul(self.amount)
            .ok_or(ValueError::ArithmeticOverflow)?;
        let rounded =
            exact.round_dp_with_strategy(MONEY_SCALE, RoundingStrategy::MidpointNearestEven);
        let residual = exact - rounded;
        let money = Money::new(rounded, self.currency)?;
        Ok(RoundedAmount {
            amount: money,
            residual,
        })
    }
}

impl fmt::Display for UnitPrice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.amount, self.currency)
    }
}

/// A rounded amount plus its exact rounding residual (kept, never dropped).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RoundedAmount {
    pub amount: Money,
    /// `exact − rounded` — the deterministic rounding residual (§10.3).
    pub residual: Decimal,
}

// ---------------------------------------------------------------------------
// FxRate — NUMERIC(38,12), scale 12, |v| < 1e4 conversion bound
// ---------------------------------------------------------------------------

pub const FX_RATE_SCALE: u32 = 12;
pub const FX_RATE_MAX_TEXT: &str = "1e4 (conversion bound; storage NUMERIC(38,12))";

/// An exact exchange rate with explicit direction (`base → quote`).
///
/// One unit of `base` is worth `value` units of `quote`. Rates are stored
/// provenance (`value_date`/`source`/`version` on the conversion record):
/// replays never re-fetch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FxRate {
    value: Decimal,
    pub base: CurrencyCode,
    pub quote: CurrencyCode,
}

impl FxRate {
    pub fn new(
        value: Decimal,
        base: CurrencyCode,
        quote: CurrencyCode,
    ) -> Result<FxRate, ValueError> {
        require_representable(
            &value,
            FX_RATE_SCALE,
            "fx rate requires ≤12 fractional digits",
        )?;
        require_magnitude(&value, pow10(4), FX_RATE_MAX_TEXT)?;
        if value.is_sign_negative() {
            return Err(ValueError::Malformed {
                reason: "NEGATIVE_FX_RATE",
            });
        }
        if base == quote && value != Decimal::ONE {
            return Err(ValueError::InexactConversion {
                reason: "IDENTITY_RATE_NOT_ONE",
            });
        }
        Ok(FxRate { value, base, quote })
    }

    pub fn parse(raw: &str, base: CurrencyCode, quote: CurrencyCode) -> Result<FxRate, ValueError> {
        Self::new(parse_decimal(raw, "FX_RATE_PARSE")?, base, quote)
    }

    /// Identity rate `base==quote` (the only legal same-currency rate).
    pub fn identity(currency: CurrencyCode) -> FxRate {
        FxRate {
            value: Decimal::ONE,
            base: currency,
            quote: currency,
        }
    }

    pub fn value(&self) -> Decimal {
        self.value
    }

    /// The reciprocal rate `quote → base` (exact `1/v`; rejected when not
    /// representable at scale 12 — no approximate rates stored).
    pub fn inverse(&self) -> Result<FxRate, ValueError> {
        if self.value.is_zero() {
            return Err(ValueError::InexactConversion {
                reason: "ZERO_RATE_INVERSE",
            });
        }
        let inv = Decimal::ONE
            .checked_div(self.value)
            .ok_or(ValueError::ArithmeticOverflow)?;
        FxRate::new(inv, self.quote, self.base)
    }
}

impl fmt::Display for FxRate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}/{}", self.value, self.base, self.quote)
    }
}

// ---------------------------------------------------------------------------
// Percentage — NUMERIC(9,6), scale 6, |v| < 1e3
// ---------------------------------------------------------------------------

pub const PERCENTAGE_SCALE: u32 = 6;
pub const PERCENTAGE_MAX_TEXT: &str = "1e3 (NUMERIC(9,6))";

/// A percentage (`7.5` means 7.5%), scale 6 — policy/tax inputs only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Percentage(Decimal);

impl Percentage {
    pub fn new(value: Decimal) -> Result<Percentage, ValueError> {
        require_representable(
            &value,
            PERCENTAGE_SCALE,
            "percentage requires ≤6 fractional digits",
        )?;
        require_magnitude(&value, pow10(3), PERCENTAGE_MAX_TEXT)?;
        Ok(Percentage(value))
    }

    pub fn parse(raw: &str) -> Result<Percentage, ValueError> {
        Self::new(parse_decimal(raw, "PERCENTAGE_PARSE")?)
    }

    pub fn value(&self) -> Decimal {
        self.0
    }

    /// `pct%` of a money amount under HALF_EVEN with explicit residual.
    /// `|amount| < 1e24 × |pct/100| < 1e1 → product < 1e24` — provably exact.
    pub fn of(&self, money: &Money) -> Result<RoundedAmount, ValueError> {
        let share = self
            .0
            .checked_div(Decimal::from(100u32))
            .ok_or(ValueError::ArithmeticOverflow)?;
        let exact = money
            .amount
            .checked_mul(share)
            .ok_or(ValueError::ArithmeticOverflow)?;
        let rounded =
            exact.round_dp_with_strategy(MONEY_SCALE, RoundingStrategy::MidpointNearestEven);
        let residual = exact - rounded;
        Ok(RoundedAmount {
            amount: Money::new(rounded, money.currency)?,
            residual,
        })
    }
}

impl fmt::Display for Percentage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}%", self.0)
    }
}

// ---------------------------------------------------------------------------
// Conversion record (contract §5.3 — stored provenance shape)
// ---------------------------------------------------------------------------

/// Whether the conversion ran base→quote (normal) or was inverted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConversionDirection {
    BaseToQuote,
    QuoteToBase,
}

/// The locked rounding policy — matches `render::format_money` (Python
/// `Decimal.quantize` semantics, banker's rounding).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoundingMode {
    HalfEven,
}

impl RoundingMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            RoundingMode::HalfEven => "HALF_EVEN",
        }
    }
}

/// A currency-conversion record (contract `precision-and-rounding.md`):
/// source amount/currency, functional amount/currency, direction, rate +
/// value date + source + version, rounding mode, and the exact residual.
/// Replays read this record — they never fetch a fresh rate.
#[derive(Debug, Clone, PartialEq)]
pub struct CurrencyConversion {
    pub source_amount: Decimal,
    pub source_currency: CurrencyCode,
    pub functional_amount: Decimal,
    pub functional_currency: CurrencyCode,
    pub direction: ConversionDirection,
    /// The applied rate — carries `base`/`quote`; the record's `value_date`,
    /// `rate_source`, and `rate_version` complete the provenance below.
    pub rate: FxRate,
    pub rounding_mode: RoundingMode,
    /// `exact − rounded` after HALF_EVEN — explicit, deterministic (§10.3).
    pub rounding_residual: Decimal,
}

// ---------------------------------------------------------------------------
// AccountingDate — DATE, local entity accounting timezone context
// ---------------------------------------------------------------------------

/// A local accounting date (`YYYY-MM-DD`), rendered in the entity's
/// accounting timezone by callers — the value itself is timezone-free.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AccountingDate(chrono::NaiveDate);

impl AccountingDate {
    pub fn from_naive(date: chrono::NaiveDate) -> AccountingDate {
        AccountingDate(date)
    }

    /// Strict ISO `YYYY-MM-DD` parse — nothing else accepted.
    pub fn parse(raw: &str) -> Result<AccountingDate, ValueError> {
        chrono::NaiveDate::parse_from_str(raw.trim(), "%Y-%m-%d")
            .map(AccountingDate)
            .map_err(|_| ValueError::Malformed {
                reason: "ACCOUNTING_DATE_PARSE",
            })
    }

    /// Checked y/m/d construction.
    pub fn from_ymd(y: i32, m: u32, d: u32) -> Result<AccountingDate, ValueError> {
        chrono::NaiveDate::from_ymd_opt(y, m, d)
            .map(AccountingDate)
            .ok_or(ValueError::Malformed {
                reason: "ACCOUNTING_DATE_YMD",
            })
    }

    pub fn naive(&self) -> chrono::NaiveDate {
        self.0
    }

    /// ISO `YYYY-MM-DD` for storage/wire (exact, locale-free).
    pub fn to_db_string(self) -> String {
        self.0.format("%Y-%m-%d").to_string()
    }

    /// Half-open interval containment: `start <= self < end`.
    pub fn is_within(&self, start: &AccountingDate, end: &AccountingDate) -> bool {
        self.0 >= start.0 && self.0 < end.0
    }
}

impl fmt::Display for AccountingDate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_db_string())
    }
}
