//! Finance OS book/calendar/dimension context — P04.
//!
//! Exact value types ([`values`]), the tenant-local entity profile
//! ([`entity`]), books with the one-active-primary invariant ([`books`]),
//! the fiscal calendar with guard-serialized non-overlap ([`calendar`]),
//! and content-addressed dimension sets ([`dimensions`]).
//!
//! Wiring note (see `docs/finance-os/proposals/P04/registration.md`): this
//! module is self-contained — it references only external crates so it can
//! be `#[path]`-included by test crates before the controller adds
//! `pub mod finance;` to `lib.rs`.

pub mod books;
pub mod calendar;
pub mod digest;
pub mod dimensions;
pub mod entity;
pub mod error;
pub mod values;
pub mod wire;

pub use books::{
    activate_book, active_primary_book, create_book, get_book, get_book_by_code,
    provision_primary_book, Book, BookKind, BookLifecycle, NewBook,
};
pub use calendar::{
    create_fiscal_period, create_fiscal_year, get_fiscal_period, lock_calendar_guard,
    period_guard_for, reopen_period, transition_period, FiscalPeriod, FiscalYear, NewFiscalPeriod,
    NewFiscalYear, PeriodState,
};
pub use digest::{canonical_set_digest, MemberSpec};
pub use dimensions::{
    create_dimension, create_dimension_value, ensure_dimension_set, set_members, verify_member,
    DimensionDefinition, DimensionSet, DimensionSetMember, DimensionValue,
};
pub use entity::{
    create_entity_profile, get_entity_profile, lock_profile_key_share, record_first_posting,
    set_functional_currency, LegalEntityProfile, NewEntityProfile,
};
pub use error::{ContextError, ValueError};
pub use values::{
    AccountingDate, ConversionDirection, CurrencyCode, CurrencyConversion, CurrencyMeta, FxRate,
    Money, Percentage, Quantity, RoundedAmount, RoundingMode, UnitPrice,
    DEFAULT_ACCOUNTING_TIMEZONE, DEFAULT_FUNCTIONAL_CURRENCY, DEFAULT_PROFILE_KIND,
    DEFAULT_PROFILE_VERSION, FX_RATE_MAX_TEXT, FX_RATE_SCALE, MONEY_MAX_TEXT, MONEY_SCALE,
    PERCENTAGE_MAX_TEXT, PERCENTAGE_SCALE, QUANTITY_MAX_TEXT, QUANTITY_SCALE, SUPPORTED_CURRENCIES,
    UNIT_PRICE_MAX_TEXT, UNIT_PRICE_SCALE,
};
