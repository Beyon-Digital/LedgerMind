//! Typed row mirrors + command/read spec types for the treasury lane.
//!
//! State vocabulary (the hard separation the lane exists to enforce):
//! - CONFIRMED — recorded balances on declared cash accounts. Available
//!   funds = confirmed balance − declared restricted. Nothing else.
//! - SCHEDULED — approved C05 payment intents not yet released (approved
//!   commitments), read through `payment_intents`/`payment_intent_events`.
//! - EXPECTED — receivable/payable open items, ACTIVE registered
//!   assumptions, pending intercompany plans. Expected cash is NEVER
//!   available funds and NEVER funds a cover check.
//! - HYPOTHETICAL — scenario evaluations, stored separately and labeled;
//!   never blended into CONFIRMED/SCHEDULED/EXPECTED.

use rust_decimal::Decimal;
use serde_json::Value;
use uuid::Uuid;

use crate::finance::context::values::{AccountingDate, CurrencyCode};
use crate::finance::settlements::types::{IntentConnector, PaymentTarget};

/// Command vocabulary (§6; controller-owned registration table).
pub mod command {
    /// `treasury.cash_accounts.declare` — declare/revise a cash mapping.
    pub const CASH_ACCOUNTS_DECLARE: &str = "treasury.cash_accounts.declare";
    /// `treasury.assumptions.register` — register a forecast assumption.
    pub const ASSUMPTIONS_REGISTER: &str = "treasury.assumptions.register";
    /// `treasury.assumptions.withdraw` — withdraw an assumption revision.
    pub const ASSUMPTIONS_WITHDRAW: &str = "treasury.assumptions.withdraw";
    /// `treasury.forecast.run` — collect sources + persist the
    /// deterministic projection artifact.
    pub const FORECAST_RUN: &str = "treasury.forecast.run";
    /// `treasury.scenario.evaluate` — evaluate the separate uncertainty
    /// model over a base run.
    pub const SCENARIO_EVALUATE: &str = "treasury.scenario.evaluate";
    /// `treasury.suggestions.propose` — record a cash-movement suggestion.
    pub const SUGGESTIONS_PROPOSE: &str = "treasury.suggestions.propose";
    /// `treasury.suggestions.apply` — cover-check + create the C05 intent.
    pub const SUGGESTIONS_APPLY: &str = "treasury.suggestions.apply";
}

// ---------------------------------------------------------------------------
// row mirrors
// ---------------------------------------------------------------------------

/// One `treasury_cash_accounts` revision row (append-only; latest revision
/// of `cash_key` is the current declaration).
#[derive(Debug, Clone)]
pub struct CashAccountRow {
    pub cash_account_id: Uuid,
    pub entity_id: Uuid,
    pub book_id: Uuid,
    pub cash_key: String,
    pub revision: i32,
    pub supersedes: Option<Uuid>,
    pub account_id: Uuid,
    pub bank_account_id: Option<Uuid>,
    pub role: String,
    pub currency: String,
    pub restricted_amount: Decimal,
    pub restricted_reason: Option<String>,
    pub status: String,
    pub created_by: String,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

/// One `treasury_assumptions` revision row.
#[derive(Debug, Clone)]
pub struct AssumptionRow {
    pub assumption_id: Uuid,
    pub revision: i32,
    pub entity_id: Uuid,
    pub book_id: Uuid,
    pub kind: String,
    pub amount: Decimal,
    pub currency: String,
    pub expected_date: String,
    pub source_label: String,
    pub source_as_of: String,
    pub party_id: Option<Uuid>,
    pub note: Option<String>,
    pub status: String,
    pub created_by: String,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

/// One `treasury_suggestions` header row.
#[derive(Debug, Clone)]
pub struct SuggestionRow {
    pub suggestion_id: Uuid,
    pub entity_id: Uuid,
    pub book_id: Uuid,
    pub kind: String,
    pub status: String,
    pub forecast_run_id: Option<Uuid>,
    pub party_id: Uuid,
    pub beneficiary_id: Uuid,
    pub funding_account_id: Uuid,
    pub value_date: String,
    pub currency: String,
    pub targets: Value,
    pub amount: Decimal,
    pub rationale: Value,
    pub cover_check: Option<Value>,
    pub intent_id: Option<Uuid>,
    pub approval_id: Option<Uuid>,
    pub denial: Option<Value>,
    pub note: Option<String>,
    pub row_version: i64,
}

// ---------------------------------------------------------------------------
// command specs
// ---------------------------------------------------------------------------

/// `treasury.cash_accounts.declare` input — insert the next revision of a
/// cash mapping (revision 1 on first declare).
#[derive(Debug, Clone)]
pub struct CashAccountSpec {
    /// Stable caller key for the mapping (the revision group).
    pub cash_key: String,
    pub account_id: Uuid,
    pub bank_account_id: Option<Uuid>,
    /// `OPERATING_CASH` | `RESTRICTED_CASH` | `CLEARING`.
    pub role: String,
    pub currency: CurrencyCode,
    /// Declared held-back portion — reduces available funds.
    pub restricted_amount: Decimal,
    pub restricted_reason: Option<String>,
    /// `ACTIVE` | `SUSPENDED`.
    pub status: String,
}

/// `treasury.assumptions.register` input.
#[derive(Debug, Clone)]
pub struct AssumptionSpec {
    /// `EXPECTED_INFLOW` | `EXPECTED_OUTFLOW` | `DEBT_SERVICE` |
    /// `TAX_OBLIGATION` | `INTERCOMPANY_IN` | `INTERCOMPANY_OUT`.
    pub kind: String,
    pub amount: Decimal,
    pub currency: CurrencyCode,
    pub expected_date: AccountingDate,
    /// The external source the assumption represents (required — an
    /// assumption always names its origin).
    pub source_label: String,
    /// As-of date of that source — the freshness watermark.
    pub source_as_of: AccountingDate,
    pub party_id: Option<Uuid>,
    pub note: Option<String>,
}

/// `treasury.assumptions.withdraw` input — withdraws the current revision.
#[derive(Debug, Clone)]
pub struct WithdrawSpec {
    pub assumption_id: Uuid,
    pub note: Option<String>,
}

/// `treasury.forecast.run` input — collect under the captured snapshot and
/// persist the deterministic projection + manifest.
#[derive(Debug, Clone)]
pub struct ForecastSpec {
    /// The accounting cutoff; the horizon is the 13 weeks starting here.
    pub as_of: AccountingDate,
    /// Freshness bound per source — a watermark older than
    /// `read_at - source_max_age_secs` marks that source stale.
    pub source_max_age_secs: i64,
    pub notes: Option<String>,
}

/// One extra outflow in a scenario overlay.
#[derive(Debug, Clone)]
pub struct ScenarioOutflow {
    /// Week index the outflow lands in (0-based within the horizon).
    pub week_index: i32,
    pub amount: Decimal,
    pub note: String,
}

/// The scenario overlay parameters — a declared perturbation set, never a
/// silent blend. `receipt_haircut_percent` scales expected inflows down;
/// `payment_delay_weeks` shifts expected inflow dates later.
#[derive(Debug, Clone)]
pub struct ScenarioModel {
    pub receipt_haircut_percent: Decimal,
    pub payment_delay_weeks: i32,
    pub extra_outflows: Vec<ScenarioOutflow>,
}

/// `treasury.scenario.evaluate` input.
#[derive(Debug, Clone)]
pub struct ScenarioSpec {
    pub base_run_id: Uuid,
    pub label: String,
    pub model: ScenarioModel,
}

/// `treasury.suggestions.propose` input — the intent material the bridge
/// will bind at apply time.
#[derive(Debug, Clone)]
pub struct SuggestionSpec {
    /// `SCHEDULE_PAYMENT` | `FUND_DEFICIT_PREP` | `ACCELERATE_RECEIPT`.
    pub kind: String,
    /// The forecast run that motivated the suggestion (optional).
    pub forecast_run_id: Option<Uuid>,
    pub party_id: Uuid,
    pub beneficiary_id: Uuid,
    /// The declared cash account the payment would fund from.
    pub funding_account_id: Uuid,
    pub value_date: AccountingDate,
    /// AP open-item targets — the same material C05 `payments.prepare`
    /// validates (item ownership/book/currency/open_amount).
    pub targets: Vec<PaymentTarget>,
    pub note: Option<String>,
}

/// `treasury.suggestions.apply` input.
#[derive(Debug, Clone)]
pub struct ApplySpec {
    pub suggestion_id: Uuid,
    pub connector: IntentConnector,
    /// Approval TTL override forwarded to the bound C05 approval.
    pub ttl_secs: Option<i64>,
}

// ---------------------------------------------------------------------------
// projection-internal types (deterministic fold)
// ---------------------------------------------------------------------------

/// The cash-state a collected flow belongs to. CONFIRMED is never a flow —
/// it is the opening position, not a movement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlowState {
    ScheduledIn,
    ScheduledOut,
    ExpectedIn,
    ExpectedOut,
}

impl FlowState {
    /// The measure name this state folds into (outflows store NEGATIVE
    /// amounts so `opening + Σ` is the close).
    pub fn measure(&self) -> &'static str {
        match self {
            FlowState::ScheduledIn => "SCHEDULED_IN",
            FlowState::ScheduledOut => "SCHEDULED_OUT",
            FlowState::ExpectedIn => "EXPECTED_IN",
            FlowState::ExpectedOut => "EXPECTED_OUT",
        }
    }
}

/// One collected source flow (functional-folded when a stored rate exists).
#[derive(Debug, Clone)]
pub struct Flow {
    /// Which source kind produced it (`AR_OPEN_ITEM`, `AP_OPEN_ITEM`,
    /// `PAYMENT_INTENT`, `ASSUMPTION`, `IC_OPERATION`).
    pub source_kind: String,
    pub source_id: String,
    /// The event date that buckets it (due date / value date /
    /// expected date / accounting date).
    pub date: chrono::NaiveDate,
    pub overdue: bool,
    pub state: FlowState,
    /// Native amount + currency (always positive).
    pub amount: Decimal,
    pub currency: String,
    /// Functional-folded amount — `None` when no stored rate exists.
    pub functional: Option<Decimal>,
    /// fx provenance when converted: `{rate_version_id, rate_id, rate,
    /// direction, value_date}`.
    pub fx: Option<Value>,
}

/// One projection line (a `treasury_forecast_lines` row pre-persist).
#[derive(Debug, Clone)]
pub struct ProjectionLine {
    pub week_index: i32,
    pub week_start: chrono::NaiveDate,
    pub week_end: chrono::NaiveDate,
    pub measure: &'static str,
    /// Signed functional amount (outflow measures are negative; closes
    /// carry their running balance).
    pub amount: Decimal,
    pub currency: String,
    pub source_count: i64,
    pub detail: Value,
}
