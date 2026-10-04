//! FX lane types — command specs, row mirrors, and the typed vocabulary
//! the rate store / conversion spine / revaluation schedules share.
//!
//! Three currency roles stay distinct everywhere (§14.1): `source_*` is the
//! transaction currency leg, `functional_*` is the entity's functional
//! currency leg, and reporting currencies are out of scope here (a later
//! reporting lane reads `fx_rates` for its own pair, never mutating these
//! facts).

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use uuid::Uuid;

use crate::finance::context::AccountingDate;
use crate::finance::settlements::types::{PaymentChannel, PaymentTarget};

/// Command-contract version this lane emits.
pub const CONTRACT_V1: u32 = 1;

/// Command names (`command_type` on the envelope).
pub mod command {
    /// Feed publication of a rate set (provenance: source + label).
    pub const RATES_PUBLISH: &str = "fx.rates.publish";
    /// Approved manual rate entry (approver provenance recorded).
    pub const RATES_MANUAL: &str = "fx.rates.manual";
    /// Non-functional customer receipt with bound-rate conversion.
    pub const RECEIPT_RECORD: &str = "fx.receipt.record";
    /// Non-functional vendor payment with bound-rate conversion.
    pub const PAYMENT_RECORD: &str = "fx.payment.record";
    /// Allocate parked FX unapplied cash/advance through the bound rate.
    pub const UNAPPLIED_APPLY: &str = "fx.unapplied.apply";
    /// Reverse one FX allocation, restoring carry + residual.
    pub const ALLOCATION_REVERSE: &str = "fx.allocation.reverse";
    /// Period-end revaluation schedule (versioned, bound rate).
    pub const REVALUATION_RUN: &str = "fx.revaluation.run";
    /// Reverse a posted revaluation run (mirrored journal).
    pub const REVALUATION_REVERSE: &str = "fx.revaluation.reverse";
}

/// Effect kinds staged by the lane (uow `NewEffect.effect_kind`).
pub mod effect {
    /// `fx_rate_versions` + its `fx_rates` rows.
    pub const RATE_VERSION: &str = "FX_RATE_VERSION";
    /// One `fx_conversions` spine row.
    pub const CONVERSION: &str = "FX_CONVERSION";
    /// `payment_records` row.
    pub const PAYMENT: &str = "PAYMENT_RECORD";
    /// The lane's settlement source row.
    pub const SETTLEMENT_SOURCE: &str = "SETTLEMENT_SOURCE";
    /// An allocation event row.
    pub const ALLOCATION: &str = "ALLOCATION_EVENT";
    /// A committed journal.
    pub const JOURNAL: &str = "BOOK_JOURNAL";
    /// `fx_revaluation_runs` row.
    pub const REVALUATION_RUN: &str = "FX_REVALUATION_RUN";
    /// A filed work item.
    pub const WORK_ITEM: &str = "WORK_ITEM";
}

/// The account-role strings the lane resolves through
/// `account_role_mappings` (the migration widens that CHECK; the role map
/// stays VARCHAR so the lane resolves by name — the typed
/// `AccountRole` enum widens under controller wiring).
pub mod role {
    /// Realized FX gain account.
    pub const GAIN_REALIZED: &str = "FX_GAIN_REALIZED";
    /// Realized FX loss account.
    pub const LOSS_REALIZED: &str = "FX_LOSS_REALIZED";
    /// Unrealized FX gain account (revaluation).
    pub const GAIN_UNREALIZED: &str = "FX_UNREALIZED_GAIN";
    /// Unrealized FX loss account (revaluation).
    pub const LOSS_UNREALIZED: &str = "FX_UNREALIZED_LOSS";
    /// Control + advance roles (mirroring `AccountRole::as_str` — resolved
    /// by string so the lane needs no C01 enum edit).
    pub const AR_CONTROL: &str = "AR_CONTROL";
    /// AP control role string.
    pub const AP_CONTROL: &str = "AP_CONTROL";
    /// Customer advance (receipt residual park) role string.
    pub const CUSTOMER_ADVANCE: &str = "CUSTOMER_ADVANCE";
    /// Vendor advance (payment residual park) role string.
    pub const VENDOR_ADVANCE: &str = "VENDOR_ADVANCE";
}

/// Where a published rate version came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RateSource {
    /// A market feed drop.
    Feed,
    /// An approved manual entry.
    Manual,
}

impl RateSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Feed => "FEED",
            Self::Manual => "MANUAL",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "FEED" => Some(Self::Feed),
            "MANUAL" => Some(Self::Manual),
            _ => None,
        }
    }
}

/// Why a conversion leg was recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConversionPurpose {
    /// Issue-time conversion that established the item's functional carry.
    Issue,
    /// A settlement leg that cleared item carry (record-time or
    /// unapplied-apply — the same clearing semantic).
    Settle,
    /// The settlement residual parked at the bound rate (advance leg).
    Park,
    /// A reversal leg restoring item carry (the apply unwound).
    Revert,
}

impl ConversionPurpose {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Issue => "ISSUE",
            Self::Settle => "SETTLE",
            Self::Park => "PARK",
            Self::Revert => "REVERT",
        }
    }
}

/// The object a conversion leg binds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubjectKind {
    /// An `ar_open_items`/`ap_open_items` row (ISSUE carry).
    OpenItem,
    /// An allocation event id (SETTLE/REVERT legs).
    Allocation,
    /// A settlement source row (PARK residual legs).
    Settlement,
    /// A `commercial_headers_v2` document (audit linkage on issue).
    Document,
}

impl SubjectKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::OpenItem => "OPEN_ITEM",
            Self::Allocation => "ALLOCATION",
            Self::Settlement => "SETTLEMENT",
            Self::Document => "DOCUMENT",
        }
    }
}

/// Revaluation run lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevaluationStatus {
    /// Posted and live — its lines feed the carry computation.
    Posted,
    /// Reversed by a mirrored journal — its lines drop out of carry.
    Reversed,
}

impl RevaluationStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Posted => "POSTED",
            Self::Reversed => "REVERSED",
        }
    }
}

// ---------------------------------------------------------------------------
// Specs
// ---------------------------------------------------------------------------

/// One rate inside a publication.
#[derive(Debug, Clone)]
pub struct RateLine {
    pub base_currency: String,
    pub quote_currency: String,
    /// `NUMERIC(38,12)`-bounded positive exact decimal.
    pub rate: Decimal,
    /// The value date this rate prices.
    pub value_date: AccountingDate,
}

/// `fx.rates.publish` — a feed drop. Natural key
/// (entity, FEED, source_name, version_label): a replay converges to the
/// existing version when every line matches; a changed rate under the same
/// label is a conflict, never a silent rewrite.
#[derive(Debug, Clone)]
pub struct RatePublishSpec {
    pub source_name: String,
    pub version_label: String,
    /// The version's effective date — resolution picks the newest version
    /// effective on or before a posting's value date.
    pub effective_date: AccountingDate,
    pub lines: Vec<RateLine>,
    /// Optional operator note (bounded).
    pub note: Option<String>,
}

/// `fx.rates.manual` — one approved manual rate. The approving principal
/// (the resolved execution context) is recorded as provenance.
#[derive(Debug, Clone)]
pub struct ManualRateSpec {
    /// Stable operator label — becomes `version_label` on a MANUAL source
    /// version (`"manual"` source_name).
    pub version_label: String,
    pub base_currency: String,
    pub quote_currency: String,
    pub rate: Decimal,
    /// Effective/value date the rate prices from.
    pub effective_date: AccountingDate,
    /// Mandatory operator note — the approval rationale.
    pub note: String,
}

/// `fx.receipt.record` / `fx.payment.record` — a non-functional money
/// event. Currency must differ from functional (same-currency money stays
/// on `payments.*`). `rate_version_id` pins the exact stored version
/// (replay/explicit binding); absent, the handler resolves the newest
/// version effective on or before `accounting_date`.
#[derive(Debug, Clone)]
pub struct FxRecordSpec {
    pub source_ref: String,
    /// Transaction-currency amount.
    pub amount: Decimal,
    /// Transaction currency (ISO 4217, uppercase).
    pub currency: String,
    pub party_id: Uuid,
    pub book_id: Uuid,
    /// Funding account (bank/clearing) — functional-side, like C05.
    pub funding_account_id: Uuid,
    pub accounting_date: AccountingDate,
    pub channel: PaymentChannel,
    pub evidence_id: Option<Uuid>,
    /// Optional provider-source identity — claimed through
    /// `payment_source_events` so an external event dedupes domain-wide.
    pub provider_source: Option<crate::finance::settlements::types::ProviderSource>,
    /// Vendor-side beneficiary pin (`fx.payment.record` only).
    pub beneficiary_id: Option<Uuid>,
    /// Explicit stored-version pin; `None` resolves at posting time.
    pub rate_version_id: Option<Uuid>,
    pub targets: Vec<PaymentTarget>,
}

/// `fx.unapplied.apply` — allocate a settlement's transaction-currency
/// residual through its bound rate.
#[derive(Debug, Clone)]
pub struct FxUnappliedSpec {
    pub payment_id: Uuid,
    pub book_id: Uuid,
    pub expected_version: Option<i64>,
    pub targets: Vec<PaymentTarget>,
    /// The reclassification journal's posting date.
    pub accounting_date: AccountingDate,
}

/// `fx.allocation.reverse` — reverse one FX allocation: the lane restores
/// the item residual, this lane restores carry and parks the residual at
/// the settlement's bound rate.
#[derive(Debug, Clone)]
pub struct FxReverseSpec {
    pub allocation_id: Uuid,
    pub book_id: Uuid,
    /// The reversal journal's posting date.
    pub accounting_date: AccountingDate,
}

/// `fx.revaluation.run` — one versioned schedule per (book, policy, date).
#[derive(Debug, Clone)]
pub struct RevaluationSpec {
    pub book_id: Uuid,
    /// The period-end date the schedule prices at (also the journal's
    /// posting date).
    pub as_of_date: AccountingDate,
    /// The policy label versioned on the run (e.g. `IAS21-CURRENT-RATE`).
    pub policy_version: String,
    /// Explicit stored-version pin; `None` resolves at run time.
    pub rate_version_id: Option<Uuid>,
}

/// `fx.revaluation.reverse` — mirror a POSTED run at a new posting date.
#[derive(Debug, Clone)]
pub struct ReversalSpec {
    pub revaluation_id: Uuid,
    pub book_id: Uuid,
    /// The reversal journal's posting date (typically next-period day 1).
    pub accounting_date: AccountingDate,
    pub reason: String,
}

// ---------------------------------------------------------------------------
// Row mirrors
// ---------------------------------------------------------------------------

/// One `fx_rate_versions` row.
#[derive(Debug, Clone, PartialEq)]
pub struct RateVersion {
    pub rate_version_id: Uuid,
    pub entity_id: Uuid,
    pub source: RateSource,
    pub source_name: String,
    pub version_label: String,
    pub effective_date: AccountingDate,
    pub approved_by_kind: Option<String>,
    pub approved_by_id: Option<Uuid>,
    pub detail: serde_json::Value,
    pub created_command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
    /// Insert-order monotonic — "newest version" resolves on this.
    pub seq: i64,
}

/// One `fx_rates` row.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredRate {
    pub rate_id: Uuid,
    pub rate_version_id: Uuid,
    pub entity_id: Uuid,
    pub base_currency: String,
    pub quote_currency: String,
    pub rate: Decimal,
    pub value_date: AccountingDate,
    pub created_command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
}

/// A rate resolved for a posting — the bound version + the typed
/// `FxRate` `Money::convert` consumes (`rate` is always oriented
/// `transaction → functional`; an inverse-stored row was already
/// inverted exactly by `rates::resolve`).
#[derive(Debug, Clone)]
pub struct BoundRate {
    pub rate_version_id: Uuid,
    pub rate_id: Uuid,
    pub rate: crate::finance::context::values::FxRate,
    pub direction: crate::finance::context::values::ConversionDirection,
    /// The stored row's value date (the rate's own pricing date, distinct
    /// from the posting's accounting date it serves).
    pub value_date: AccountingDate,
}

impl BoundRate {
    /// The functional side of the conversion — `rate.quote`.
    pub fn functional_currency(&self) -> crate::finance::context::values::CurrencyCode {
        self.rate.quote
    }
}

/// One `fx_conversions` row.
#[derive(Debug, Clone, PartialEq)]
pub struct Conversion {
    pub conversion_id: Uuid,
    pub entity_id: Uuid,
    pub book_id: Uuid,
    pub purpose: ConversionPurpose,
    pub rate_version_id: Uuid,
    pub rate_id: Uuid,
    pub direction: crate::finance::context::values::ConversionDirection,
    pub source_currency: String,
    pub source_amount: Decimal,
    pub functional_currency: String,
    pub functional_amount: Decimal,
    /// Signed functional-carrying movement on the bound open item
    /// (ISSUE +, SETTLE −, REVERT +; PARK carries 0).
    pub item_carry_delta: Decimal,
    /// Signed functional movement on the bound settlement residual
    /// (PARK +, consume −; others 0).
    pub advance_delta: Decimal,
    /// Signed realized FX result on this leg (+ = gain).
    pub recognized: Decimal,
    pub rounding_mode: String,
    pub rounding_residual: Decimal,
    pub value_date: AccountingDate,
    pub subject_kind: SubjectKind,
    pub subject_id: Uuid,
    pub journal_id: Option<Uuid>,
    pub command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
    pub detail: serde_json::Value,
}

/// One `fx_revaluation_runs` row.
#[derive(Debug, Clone, PartialEq)]
pub struct RevaluationRun {
    pub revaluation_id: Uuid,
    pub entity_id: Uuid,
    pub book_id: Uuid,
    pub policy_version: String,
    pub as_of_date: AccountingDate,
    pub rate_version_id: Uuid,
    pub status: RevaluationStatus,
    pub journal_id: Option<Uuid>,
    pub reversal_journal_id: Option<Uuid>,
    pub created_command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
    pub reversed_at: Option<DateTime<Utc>>,
    pub reversed_command_id: Option<Uuid>,
    pub row_version: i64,
    pub detail: serde_json::Value,
}

/// One `fx_revaluation_lines` row — full per-item lineage.
#[derive(Debug, Clone, PartialEq)]
pub struct RevaluationLine {
    pub line_id: Uuid,
    pub revaluation_id: Uuid,
    pub entity_id: Uuid,
    /// `AR`/`AP` — which open-item lane the item lives in.
    pub side: String,
    pub open_item_id: Uuid,
    pub currency: String,
    /// Transaction-currency open at run time.
    pub transaction_open: Decimal,
    /// Functional carrying before this run.
    pub prior_carry: Decimal,
    /// `transaction_open × bound rate` at the stored scale.
    pub revalued_carry: Decimal,
    /// `revalued_carry − prior_carry` (signed).
    pub adjustment: Decimal,
    pub rate_version_id: Uuid,
    pub rate_id: Uuid,
    pub created_command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
}
