//! AI usage metering and the managed AI credits balance.
//!
//! Every model call the platform makes on a person's behalf is priced in
//! **credits** (an exact decimal, `NUMERIC(20,6)`; never a float) and recorded
//! in the append-only `global_catalog.ai_credit_ledger`. One balance per user
//! account lives in `global_catalog.ai_credit_accounts`, and one per accounting
//! firm that has a pool in `global_catalog.firm_credit_pools`: a firm's person
//! working in one of its client workspaces draws on the pool, everybody else on
//! their own account ([`payer_for`]). Credits are not money:
//! they are rendered with [`format_credits`] (six fractional digits), not
//! `render::format_money`.
//!
//! ```text
//! credits = ( prompt_tokens / 1000 * input_credits_per_1k
//!           + completion_tokens / 1000 * output_credits_per_1k )
//!           * credit_multiplier        (rounded once to 6 places, half-even)
//! ```
//!
//! The rates come from the model's own price when it has one in force
//! (`global_catalog.ai_model_prices`, effective-dated and append-only; see
//! [`tariff_for`]), and otherwise from the AI provider row
//! (`global_catalog.ai_providers`) the run recorded as its effective provider.
//! A model price is the whole price (no multiplier) and may carry a rate for
//! cached input tokens ([`charge`]). A provider with no rates and no model
//! price costs 0 and its ledger rows carry `priced = false`.
//!
//! * A chat or triggered **run** is settled once when it reaches a terminal
//!   state ([`settle_run`]): the tokens the run actually used are billed even
//!   when it failed or was cancelled, summary folds included. A retry finds the
//!   existing `DEBIT`; usage that arrives after the debit (a cancel that raced
//!   an in-flight call) is billed as a small `ADJUST` row carrying the same
//!   rates, so the total is always `price(all tokens of the run)`.
//! * A **call without a run** (suggestions, evals, document extraction) is
//!   billed once under a deterministic key ([`call_key`]) via [`settle_call`].
//! * Billing never fails the work it meters: [`settle_run_priced_logged`] and
//!   [`meter_call`] log a `metering_error` event and carry on.
//!
//! Operations notes live in `docs/finance-os/operations/ai-credits.md`.

use std::collections::HashSet;
use std::str::FromStr;

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use chrono::{DateTime, SecondsFormat, Utc};
use rust_decimal::{Decimal, RoundingStrategy};
use sea_orm::{
    ConnectionTrait, DatabaseTransaction, DbBackend, DbErr, QueryResult, Statement,
    TransactionTrait, Value,
};
use serde_json::{json, Value as JsonValue};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::auth::TenantContext;
use crate::copilot::lm;
use crate::db::cursor::{decode_keyset, encode_keyset};
use crate::db::DbRegistry;

// ---------------------------------------------------------------------------
// Vocabulary
// ---------------------------------------------------------------------------

/// The unit every amount is expressed in.
pub const UNIT: &str = "credits";
/// Fractional digits of a credit amount (`NUMERIC(20,6)`).
pub const CREDIT_SCALE: u32 = 6;

pub const KIND_GRANT: &str = "GRANT";
pub const KIND_DEBIT: &str = "DEBIT";
pub const KIND_REFUND: &str = "REFUND";
pub const KIND_ADJUST: &str = "ADJUST";
pub const KIND_SIGNUP: &str = "SIGNUP";

pub const PURPOSE_CHAT: &str = "chat";
pub const PURPOSE_TRIGGER: &str = "trigger";
pub const PURPOSE_SUGGEST: &str = "suggest";
pub const PURPOSE_RECONCILE: &str = "reconcile";
pub const PURPOSE_COPILOT_CHAT: &str = "copilot_chat";
pub const PURPOSE_EVAL: &str = "eval";
pub const PURPOSE_DOCUMENT: &str = "document";
/// A call made through the hosted AI relay (`copilot::relay`).
pub const PURPOSE_RELAY: &str = "relay";

/// `AI_CREDITS_ENFORCE`: `off|0|false|no` disables the out-of-credits refusal.
pub const ENFORCE_ENV: &str = "AI_CREDITS_ENFORCE";
/// `AI_CREDITS_SIGNUP_GRANT`: credits an account starts with (default 100).
pub const SIGNUP_GRANT_ENV: &str = "AI_CREDITS_SIGNUP_GRANT";
/// `AI_CREDITS_MIN_RESERVE`: a priced run is refused below this balance.
pub const MIN_RESERVE_ENV: &str = "AI_CREDITS_MIN_RESERVE";

pub const DEFAULT_SIGNUP_GRANT: i64 = 100;

/// Rows a ledger page returns by default and at most.
pub const DEFAULT_LEDGER_LIMIT: i64 = 20;
pub const MAX_LEDGER_LIMIT: i64 = 100;

/// The largest rate (credits per 1,000 tokens) a provider may carry.
pub const MAX_RATE_PER_1K: i64 = 1_000_000;
/// The largest provider multiplier.
pub const MAX_MULTIPLIER: i64 = 1_000;

/// The user id of a call nobody can be billed for. Such a row never touches an
/// account and is always `priced = false`.
pub const UNATTRIBUTED_USER: Uuid = Uuid::nil();

/// The largest magnitude `NUMERIC(20,6)` holds: 10^14 - 10^-6.
pub fn max_credits() -> Decimal {
    Decimal::from_i128_with_scale(99_999_999_999_999_999_999_i128, CREDIT_SCALE)
}

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

#[derive(Debug, thiserror::Error)]
pub enum MeteringError {
    #[error("database error: {0}")]
    Db(#[from] DbErr),
    /// A caller-facing validation failure (bad cursor, bad amount).
    #[error("{0}")]
    Invalid(String),
    /// An internal invariant did not hold (a row that must exist is missing).
    #[error("{0}")]
    Internal(String),
}

/// The account is out of credits and the provider is priced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Insufficient {
    pub balance: Decimal,
}

impl std::fmt::Display for Insufficient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "You are out of AI credits.")
    }
}

impl std::error::Error for Insufficient {}

/// The wording a client sees (HTTP 402 `INSUFFICIENT_CREDITS`).
pub const INSUFFICIENT_MESSAGE: &str = "You are out of AI credits.";

// ---------------------------------------------------------------------------
// Pricing (pure)
// ---------------------------------------------------------------------------

/// A provider's price list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rates {
    pub input_per_1k: Option<Decimal>,
    pub output_per_1k: Option<Decimal>,
    pub multiplier: Decimal,
}

impl Rates {
    /// No rates configured: every call costs 0.
    pub const UNPRICED: Rates = Rates {
        input_per_1k: None,
        output_per_1k: None,
        multiplier: Decimal::ONE,
    };

    /// Priced when either rate is set; the missing side then counts as 0.
    pub fn priced(&self) -> bool {
        self.input_per_1k.is_some() || self.output_per_1k.is_some()
    }
}

/// Round to the ledger's six places, half-even.
pub fn round_credits(value: Decimal) -> Decimal {
    value.round_dp_with_strategy(CREDIT_SCALE, RoundingStrategy::MidpointNearestEven)
}

/// The cost of `prompt_tokens` and `completion_tokens` under `rates`, rounded
/// once to six places. Never negative; an unpriced provider costs 0; a result
/// too large for the ledger saturates at [`max_credits`] instead of
/// overflowing.
pub fn price(prompt_tokens: i64, completion_tokens: i64, rates: &Rates) -> Decimal {
    if !rates.priced() {
        return Decimal::ZERO;
    }
    let prompt = Decimal::from(prompt_tokens.max(0));
    let completion = Decimal::from(completion_tokens.max(0));
    let thousand = Decimal::from(1000_i64);
    let cost: Option<Decimal> = (|| {
        let input = prompt.checked_mul(
            rates
                .input_per_1k
                .unwrap_or(Decimal::ZERO)
                .max(Decimal::ZERO),
        )?;
        let output = completion.checked_mul(
            rates
                .output_per_1k
                .unwrap_or(Decimal::ZERO)
                .max(Decimal::ZERO),
        )?;
        let per_thousand = input.checked_add(output)?.checked_div(thousand)?;
        per_thousand.checked_mul(rates.multiplier.max(Decimal::ZERO))
    })();
    match cost {
        Some(value) => round_credits(value).max(Decimal::ZERO).min(max_credits()),
        None => max_credits(),
    }
}

/// What one charge is priced with: the provider row's rates, or a model's own
/// price in force.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tariff {
    /// Input and output rates and the multiplier. A model price has
    /// multiplier 1.
    pub rates: Rates,
    /// Credits per 1,000 cached input tokens; `None` charges them as input.
    pub cached_input_per_1k: Option<Decimal>,
    /// The `ai_model_prices` row used; `None` means the provider row's rates.
    pub price_id: Option<Uuid>,
}

impl Tariff {
    /// Nothing is priced: every call costs 0.
    pub const UNPRICED: Tariff = Tariff::provider(Rates::UNPRICED);

    /// The provider row's rates: no cached rate, no price row.
    pub const fn provider(rates: Rates) -> Tariff {
        Tariff {
            rates,
            cached_input_per_1k: None,
            price_id: None,
        }
    }

    pub fn priced(&self) -> bool {
        self.rates.priced()
    }
}

/// The cost of a call under `tariff`. `cached_tokens` is the part of
/// `prompt_tokens` the provider served from its cache (clamped to
/// `0..=prompt_tokens`); it is charged at the cached rate when the tariff has
/// one. With no cached tokens or no cached rate this is exactly [`price`].
///
/// ```text
/// ( (prompt - cached) * input + cached * cached_rate + completion * output )
///   / 1000 * multiplier        (rounded once to 6 places, half-even)
/// ```
pub fn charge(
    prompt_tokens: i64,
    cached_tokens: i64,
    completion_tokens: i64,
    tariff: &Tariff,
) -> Decimal {
    let prompt = prompt_tokens.max(0);
    let cached = cached_tokens.clamp(0, prompt);
    let cached_rate = match tariff.cached_input_per_1k {
        Some(rate) if cached > 0 && tariff.priced() => rate.max(Decimal::ZERO),
        _ => return price(prompt_tokens, completion_tokens, &tariff.rates),
    };
    let rates = &tariff.rates;
    let rate = |side: Option<Decimal>| side.unwrap_or(Decimal::ZERO).max(Decimal::ZERO);
    let cost: Option<Decimal> = (|| {
        let input = Decimal::from(prompt - cached).checked_mul(rate(rates.input_per_1k))?;
        let from_cache = Decimal::from(cached).checked_mul(cached_rate)?;
        let output =
            Decimal::from(completion_tokens.max(0)).checked_mul(rate(rates.output_per_1k))?;
        let per_thousand = input
            .checked_add(from_cache)?
            .checked_add(output)?
            .checked_div(Decimal::from(1000_i64))?;
        per_thousand.checked_mul(rates.multiplier.max(Decimal::ZERO))
    })();
    match cost {
        Some(value) => round_credits(value).max(Decimal::ZERO).min(max_credits()),
        None => max_credits(),
    }
}

/// A credit amount as the wire renders it: exactly six fractional digits
/// (`"123.450000"`, `"-0.002000"`).
pub fn format_credits(value: &Decimal) -> String {
    let mut rounded = round_credits(*value);
    rounded.rescale(CREDIT_SCALE);
    rounded.to_string()
}

fn parse_plain_decimal(
    raw: &str,
    max_fraction: usize,
    allow_sign: bool,
) -> Result<Decimal, String> {
    let text = raw.trim();
    if text.is_empty() {
        return Err("a value is required".to_string());
    }
    if text.len() > 40 {
        return Err("the value is too long".to_string());
    }
    let (negative, unsigned) = match text.as_bytes()[0] {
        b'-' if allow_sign => (true, &text[1..]),
        b'+' if allow_sign => (false, &text[1..]),
        _ => (false, text),
    };
    let (int_part, frac_part) = match unsigned.split_once('.') {
        Some((int_part, frac_part)) => (int_part, frac_part),
        None => (unsigned, ""),
    };
    let digits_only = |part: &str| part.bytes().all(|b| b.is_ascii_digit());
    if int_part.is_empty()
        || !digits_only(int_part)
        || !digits_only(frac_part)
        || (unsigned.contains('.') && frac_part.is_empty())
    {
        return Err("must be a plain decimal such as 12.5".to_string());
    }
    if frac_part.len() > max_fraction {
        return Err(format!("allows at most {max_fraction} decimal places"));
    }
    if int_part.trim_start_matches('0').len() > 14 {
        return Err("is too large".to_string());
    }
    let value = Decimal::from_str(unsigned).map_err(|_| "is not a valid number".to_string())?;
    Ok(if negative { -value } else { value })
}

/// A signed credit amount for an admin grant or adjustment: a plain decimal
/// with at most six places, non-zero, and inside the ledger's range.
pub fn parse_adjustment(raw: &str) -> Result<Decimal, String> {
    let value = parse_plain_decimal(raw, CREDIT_SCALE as usize, true)
        .map_err(|why| format!("amount {why}"))?;
    if value.is_zero() {
        return Err("amount must not be zero".to_string());
    }
    if value.abs() > max_credits() {
        return Err("amount is too large".to_string());
    }
    Ok(value)
}

/// A provider's credits per 1,000 tokens: non-negative, at most six places,
/// at most [`MAX_RATE_PER_1K`].
pub fn parse_rate(field: &str, raw: &str) -> Result<Decimal, String> {
    let value = parse_plain_decimal(raw, CREDIT_SCALE as usize, false)
        .map_err(|why| format!("{field} {why}"))?;
    if value > Decimal::from(MAX_RATE_PER_1K) {
        return Err(format!("{field} must be at most {MAX_RATE_PER_1K}"));
    }
    Ok(value)
}

/// A provider's own cost per 1,000 tokens in some currency: a plain decimal,
/// not negative, at most ten places.
pub fn parse_cost(field: &str, raw: &str) -> Result<Decimal, String> {
    parse_plain_decimal(raw, 10, false).map_err(|why| format!("{field} {why}"))
}

/// A non-negative credit amount an operator typed (the signup grant, the
/// minimum reserve): a plain decimal, at most six places, inside the ledger's
/// range.
pub fn parse_credit_amount(field: &str, raw: &str) -> Result<Decimal, String> {
    let value = parse_plain_decimal(raw, CREDIT_SCALE as usize, false)
        .map_err(|why| format!("{field} {why}"))?;
    if value > max_credits() {
        return Err(format!("{field} is too large"));
    }
    Ok(value)
}

/// A provider multiplier: greater than zero, at most [`MAX_MULTIPLIER`], at
/// most four places (the column is `NUMERIC(10,4)`).
pub fn parse_multiplier(raw: &str) -> Result<Decimal, String> {
    let value =
        parse_plain_decimal(raw, 4, false).map_err(|why| format!("credit_multiplier {why}"))?;
    if value <= Decimal::ZERO || value > Decimal::from(MAX_MULTIPLIER) {
        return Err(format!(
            "credit_multiplier must be greater than 0 and at most {MAX_MULTIPLIER}"
        ));
    }
    Ok(value)
}

// ---------------------------------------------------------------------------
// Environment (pure parsers + thin readers)
// ---------------------------------------------------------------------------

/// Enforcement is on unless the value is `off`, `0`, `false` or `no`.
pub fn parse_enforce(raw: Option<&str>) -> bool {
    !matches!(
        raw.map(|v| v.trim().to_ascii_lowercase()).as_deref(),
        Some("off" | "0" | "false" | "no")
    )
}

/// A non-negative credit amount from the environment; anything unset, blank,
/// malformed, negative or out of range reads as `default`.
pub fn parse_credit_env(raw: Option<&str>, default: Decimal) -> Decimal {
    match raw.map(str::trim).filter(|v| !v.is_empty()) {
        None => default,
        Some(text) => match parse_plain_decimal(text, CREDIT_SCALE as usize, false) {
            Ok(value) if value <= max_credits() => value,
            _ => default,
        },
    }
}

/// The three credit settings as they apply right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CreditSettings {
    /// Whether an account out of credits is refused.
    pub enforce: bool,
    /// Credits a new account starts with.
    pub signup_grant: Decimal,
    /// A priced run is refused below this balance.
    pub min_reserve: Decimal,
}

/// The process environment's values of the three settings.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CreditEnv {
    pub enforce: Option<String>,
    pub signup_grant: Option<String>,
    pub min_reserve: Option<String>,
}

impl CreditEnv {
    pub fn read() -> Self {
        CreditEnv {
            enforce: std::env::var(ENFORCE_ENV).ok(),
            signup_grant: std::env::var(SIGNUP_GRANT_ENV).ok(),
            min_reserve: std::env::var(MIN_RESERVE_ENV).ok(),
        }
    }
}

/// Resolve the credit settings, field by field: the stored `credits` platform
/// setting wins over the environment, the environment over the default. A
/// stored field that is absent or not usable (the admin API never stores one)
/// reads as absent. Amounts are decimal strings; never a JSON number.
pub fn resolve_credit_settings(stored: Option<&JsonValue>, env: &CreditEnv) -> CreditSettings {
    let stored_amount = |field: &str| -> Option<Decimal> {
        let raw = stored?.get(field)?.as_str()?;
        parse_credit_amount(field, raw).ok()
    };
    let stored_enforce = stored
        .and_then(|value| value.get("enforce"))
        .and_then(JsonValue::as_bool);
    CreditSettings {
        enforce: stored_enforce.unwrap_or_else(|| parse_enforce(env.enforce.as_deref())),
        signup_grant: stored_amount("signup_grant").unwrap_or_else(|| {
            parse_credit_env(
                env.signup_grant.as_deref(),
                Decimal::from(DEFAULT_SIGNUP_GRANT),
            )
        }),
        min_reserve: stored_amount("min_reserve")
            .unwrap_or_else(|| parse_credit_env(env.min_reserve.as_deref(), Decimal::ZERO)),
    }
}

/// The credit settings in force, read from the database on every call so a
/// change an operator makes applies to every process at once. A database that
/// cannot answer falls back to the value this process last read, then to the
/// environment.
pub async fn credit_settings(registry: &DbRegistry) -> CreditSettings {
    use crate::admin::settings;
    let env = CreditEnv::read();
    match settings::load(registry, settings::CREDITS).await {
        Ok(stored) => resolve_credit_settings(stored.as_ref().map(|s| &s.value), &env),
        Err(_) => {
            let held = settings::cached(settings::CREDITS);
            resolve_credit_settings(held.as_ref().map(|s| &s.value), &env)
        }
    }
}

/// Whether a run must be refused: enforcement is on, the provider is priced,
/// and the balance is at or below zero or below the reserve.
pub fn is_blocked(enforce: bool, priced: bool, balance: Decimal, reserve: Decimal) -> bool {
    enforce && priced && (balance <= Decimal::ZERO || balance < reserve)
}

// ---------------------------------------------------------------------------
// Deterministic keys, cursors, token helpers (pure)
// ---------------------------------------------------------------------------

/// A deterministic UUID (version-5 layout, SHA-256 based) for a metered call
/// that has no run id: the same `purpose` and `parts` always give the same key,
/// so a retried call is charged once.
pub fn call_key(purpose: &str, parts: &[&str]) -> Uuid {
    let mut hasher = Sha256::new();
    hasher.update(b"ledgermind:ai-call:v1");
    hasher.update([0u8]);
    hasher.update(purpose.as_bytes());
    for part in parts {
        hasher.update([0u8]);
        hasher.update(part.as_bytes());
    }
    let digest = hasher.finalize();
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x50;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Uuid::from_bytes(bytes)
}

/// A ledger cursor: the URL-safe base64 of the shared keyset token.
pub fn encode_cursor(at: DateTime<Utc>, id: &Uuid) -> String {
    URL_SAFE_NO_PAD.encode(encode_keyset(at, id))
}

/// Decode a ledger cursor; any malformed token is an error, never page one.
pub fn decode_cursor(raw: &str) -> Result<(DateTime<Utc>, Uuid), String> {
    let bytes = URL_SAFE_NO_PAD
        .decode(raw.trim())
        .map_err(|_| "malformed cursor".to_string())?;
    let text = String::from_utf8(bytes).map_err(|_| "malformed cursor".to_string())?;
    decode_keyset(&text)
}

/// `?limit=` for a ledger page: absent reads as the default; always bounded.
pub fn clamp_ledger_limit(requested: Option<i64>) -> i64 {
    requested
        .unwrap_or(DEFAULT_LEDGER_LIMIT)
        .clamp(1, MAX_LEDGER_LIMIT)
}

fn clamp_tokens(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

/// The prompt and completion tokens of one provider usage report. A provider
/// that reports only a total is billed that total as prompt tokens.
pub fn tokens_of(usage: &dsir::LmUsage) -> (i64, i64) {
    let prompt = clamp_tokens(usage.prompt_tokens);
    let completion = clamp_tokens(usage.completion_tokens);
    if prompt == 0 && completion == 0 && usage.total_tokens > 0 {
        return (clamp_tokens(usage.total_tokens), 0);
    }
    (prompt, completion)
}

fn ts_param(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Micros, true)
}

// ---------------------------------------------------------------------------
// SQL plumbing
// ---------------------------------------------------------------------------

fn stmt(sql: impl Into<String>, values: Vec<Value>) -> Statement {
    Statement::from_sql_and_values(DbBackend::Postgres, sql.into(), values)
}

fn text_value(value: impl Into<String>) -> Value {
    Value::from(value.into())
}

fn opt_text_value(value: Option<String>) -> Value {
    Value::from(value)
}

fn decimal_text(value: &Decimal) -> String {
    value.to_string()
}

fn col<T: sea_orm::TryGetable>(row: &QueryResult, name: &str) -> Result<T, MeteringError> {
    row.try_get::<T>("", name).map_err(MeteringError::from)
}

fn col_decimal(row: &QueryResult, name: &str) -> Result<Decimal, MeteringError> {
    let raw: String = col(row, name)?;
    Decimal::from_str(raw.trim())
        .map_err(|e| MeteringError::Internal(format!("bad numeric in {name}: {e}")))
}

fn col_opt_decimal(row: &QueryResult, name: &str) -> Result<Option<Decimal>, MeteringError> {
    let raw: Option<String> = col(row, name)?;
    match raw {
        None => Ok(None),
        Some(text) => Decimal::from_str(text.trim())
            .map(Some)
            .map_err(|e| MeteringError::Internal(format!("bad numeric in {name}: {e}"))),
    }
}

fn col_opt_uuid(row: &QueryResult, name: &str) -> Result<Option<Uuid>, MeteringError> {
    let raw: Option<String> = col(row, name)?;
    match raw {
        None => Ok(None),
        Some(text) => Uuid::parse_str(&text)
            .map(Some)
            .map_err(|e| MeteringError::Internal(format!("bad uuid in {name}: {e}"))),
    }
}

// ---------------------------------------------------------------------------
// Ledger rows
// ---------------------------------------------------------------------------

const ENTRY_COLUMNS: &str = "entry_id::text AS entry_id, created_at, entry_kind, \
     amount::text AS amount, balance_after::text AS balance_after, \
     run_id::text AS run_id, conversation_id::text AS conversation_id, purpose, \
     provider_id, model_id, prompt_tokens, completion_tokens, priced, memo, created_by, \
     rate_input::text AS rate_input, rate_output::text AS rate_output, \
     multiplier::text AS multiplier, rate_cached_input::text AS rate_cached_input, \
     cached_prompt_tokens, price_id::text AS price_id, user_id::text AS user_id, \
     tenant_id::text AS tenant_id, pool_firm_id::text AS pool_firm_id";

/// One ledger row as the API shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct LedgerEntry {
    pub id: Uuid,
    pub at: DateTime<Utc>,
    pub kind: String,
    /// Signed: a debit is negative.
    pub amount: Decimal,
    pub balance_after: Decimal,
    pub run_id: Option<Uuid>,
    pub conversation_id: Option<Uuid>,
    pub purpose: Option<String>,
    pub provider_id: Option<String>,
    pub model_id: Option<String>,
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    pub priced: bool,
    pub memo: Option<String>,
    pub created_by: Option<String>,
    pub rate_input: Option<Decimal>,
    pub rate_output: Option<Decimal>,
    pub multiplier: Option<Decimal>,
    /// The rate cached input tokens were charged at, when the price had one.
    pub rate_cached_input: Option<Decimal>,
    /// The part of `prompt_tokens` charged at the cached rate.
    pub cached_prompt_tokens: i64,
    /// The `ai_model_prices` row used; `None` means the provider's rates.
    pub price_id: Option<Uuid>,
    /// The person who made the call; `None` on an operator's pool adjustment
    /// and an unattributed call.
    pub user_id: Option<Uuid>,
    pub tenant_id: Option<Uuid>,
    /// The firm whose pool paid; `None` is the person's own account.
    pub pool_firm_id: Option<Uuid>,
}

impl LedgerEntry {
    fn from_row(row: &QueryResult) -> Result<Self, MeteringError> {
        let id_text: String = col(row, "entry_id")?;
        Ok(LedgerEntry {
            id: Uuid::parse_str(&id_text)
                .map_err(|e| MeteringError::Internal(format!("bad uuid in entry_id: {e}")))?,
            at: col(row, "created_at")?,
            kind: col(row, "entry_kind")?,
            amount: col_decimal(row, "amount")?,
            balance_after: col_decimal(row, "balance_after")?,
            run_id: col_opt_uuid(row, "run_id")?,
            conversation_id: col_opt_uuid(row, "conversation_id")?,
            purpose: col(row, "purpose")?,
            provider_id: col(row, "provider_id")?,
            model_id: col(row, "model_id")?,
            prompt_tokens: col(row, "prompt_tokens")?,
            completion_tokens: col(row, "completion_tokens")?,
            priced: col(row, "priced")?,
            memo: col(row, "memo")?,
            created_by: col(row, "created_by")?,
            rate_input: col_opt_decimal(row, "rate_input")?,
            rate_output: col_opt_decimal(row, "rate_output")?,
            multiplier: col_opt_decimal(row, "multiplier")?,
            rate_cached_input: col_opt_decimal(row, "rate_cached_input")?,
            cached_prompt_tokens: col(row, "cached_prompt_tokens")?,
            price_id: col_opt_uuid(row, "price_id")?,
            user_id: col_opt_uuid(row, "user_id")?.filter(|id| !id.is_nil()),
            tenant_id: col_opt_uuid(row, "tenant_id")?,
            pool_firm_id: col_opt_uuid(row, "pool_firm_id")?,
        })
    }

    /// The wire shape (`recent[]` of the credits endpoints).
    pub fn json(&self) -> JsonValue {
        json!({
            "id": self.id.to_string(),
            "at": crate::render::format_utc_isoformat(self.at),
            "kind": self.kind,
            "amount": format_credits(&self.amount),
            "balance_after": format_credits(&self.balance_after),
            "run_id": self.run_id.map(|id| id.to_string()),
            "conversation_id": self.conversation_id.map(|id| id.to_string()),
            "purpose": self.purpose,
            "model_id": self.model_id,
            "prompt_tokens": self.prompt_tokens,
            "completion_tokens": self.completion_tokens,
            "cached_prompt_tokens": self.cached_prompt_tokens,
            "priced": self.priced,
            "memo": self.memo,
        })
    }
}

struct NewEntry<'a> {
    user_id: Uuid,
    pool_firm_id: Option<Uuid>,
    tenant_id: Option<Uuid>,
    kind: &'a str,
    amount: Decimal,
    balance_after: Decimal,
    run_id: Option<Uuid>,
    conversation_id: Option<Uuid>,
    purpose: Option<&'a str>,
    provider: Option<&'a str>,
    model: Option<&'a str>,
    prompt_tokens: i64,
    completion_tokens: i64,
    cached_prompt_tokens: i64,
    tariff: Option<&'a Tariff>,
    priced: bool,
    memo: Option<&'a str>,
    created_by: Option<&'a str>,
}

fn bounded(value: Option<&str>, max: usize) -> Option<String> {
    value
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(|v| v.chars().take(max).collect::<String>())
}

/// Insert one ledger row. `None` means the unique settle key already existed.
async fn insert_entry<C: ConnectionTrait>(
    conn: &C,
    entry: &NewEntry<'_>,
) -> Result<Option<LedgerEntry>, MeteringError> {
    let rate_input = entry
        .tariff
        .and_then(|t| t.rates.input_per_1k)
        .map(|r| decimal_text(&r));
    let rate_output = entry
        .tariff
        .and_then(|t| t.rates.output_per_1k)
        .map(|r| decimal_text(&r));
    let multiplier = entry.tariff.map(|t| decimal_text(&t.rates.multiplier));
    let rate_cached = entry
        .tariff
        .and_then(|t| t.cached_input_per_1k)
        .map(|r| decimal_text(&r));
    let price_id = entry
        .tariff
        .and_then(|t| t.price_id)
        .map(|id| id.to_string());
    let row = conn
        .query_one(stmt(
            format!(
                "INSERT INTO global_catalog.ai_credit_ledger \
                 (entry_id, user_id, tenant_id, entry_kind, amount, balance_after, run_id, \
                  conversation_id, purpose, provider_id, model_id, prompt_tokens, \
                  completion_tokens, rate_input, rate_output, multiplier, priced, memo, \
                  created_by, rate_cached_input, cached_prompt_tokens, price_id, pool_firm_id) \
                 VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5::numeric, $6::numeric, $7::uuid, \
                         $8::uuid, $9, $10, $11, $12::bigint, $13::bigint, $14::numeric, \
                         $15::numeric, $16::numeric, $17, $18, $19, $20::numeric, \
                         $21::bigint, $22::uuid, $23::uuid) \
                 ON CONFLICT DO NOTHING \
                 RETURNING {ENTRY_COLUMNS}"
            ),
            vec![
                text_value(Uuid::new_v4().to_string()),
                text_value(entry.user_id.to_string()),
                opt_text_value(entry.tenant_id.map(|id| id.to_string())),
                text_value(entry.kind),
                text_value(decimal_text(&entry.amount)),
                text_value(decimal_text(&entry.balance_after)),
                opt_text_value(entry.run_id.map(|id| id.to_string())),
                opt_text_value(entry.conversation_id.map(|id| id.to_string())),
                opt_text_value(bounded(entry.purpose, 32)),
                opt_text_value(bounded(entry.provider, 63)),
                opt_text_value(bounded(entry.model, 127)),
                Value::from(entry.prompt_tokens),
                Value::from(entry.completion_tokens),
                opt_text_value(rate_input),
                opt_text_value(rate_output),
                opt_text_value(multiplier),
                Value::from(entry.priced),
                opt_text_value(bounded(entry.memo, 500)),
                opt_text_value(bounded(entry.created_by, 200)),
                opt_text_value(rate_cached),
                Value::from(entry.cached_prompt_tokens),
                opt_text_value(price_id),
                opt_text_value(entry.pool_firm_id.map(|id| id.to_string())),
            ],
        ))
        .await?;
    row.map(|r| LedgerEntry::from_row(&r)).transpose()
}

/// Which balance a charge moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Payer {
    /// The person's own account.
    Person(Uuid),
    /// A firm's shared pool.
    Firm(Uuid),
}

impl Payer {
    /// (table, key column, id) of the balance row. Constants, never input.
    fn row(self) -> (&'static str, &'static str, Uuid) {
        match self {
            Payer::Person(id) => ("global_catalog.ai_credit_accounts", "user_id", id),
            Payer::Firm(id) => ("global_catalog.firm_credit_pools", "firm_id", id),
        }
    }

    fn firm(self) -> Option<Uuid> {
        match self {
            Payer::Person(_) => None,
            Payer::Firm(id) => Some(id),
        }
    }
}

async fn lock_balance(tx: &DatabaseTransaction, payer: Payer) -> Result<Decimal, MeteringError> {
    let (table, key, id) = payer.row();
    let row = tx
        .query_one(stmt(
            format!(
                "SELECT balance::text AS balance FROM {table} WHERE {key} = $1::uuid FOR UPDATE"
            ),
            vec![text_value(id.to_string())],
        ))
        .await?
        .ok_or_else(|| MeteringError::Internal("the credit account does not exist".to_string()))?;
    col_decimal(&row, "balance")
}

async fn write_balance(
    tx: &DatabaseTransaction,
    payer: Payer,
    balance: &Decimal,
) -> Result<(), MeteringError> {
    let (table, key, id) = payer.row();
    tx.execute(stmt(
        format!(
            "UPDATE {table} SET balance = $2::numeric, updated_at = NOW() WHERE {key} = $1::uuid"
        ),
        vec![
            text_value(id.to_string()),
            text_value(decimal_text(balance)),
        ],
    ))
    .await?;
    Ok(())
}

/// Who pays for a call `user_id` makes in `tenant_id`: the firm's pool when
/// their membership there comes from a firm that is active, still attached to
/// the workspace and has a pool; otherwise the person.
pub async fn payer_for(
    registry: &DbRegistry,
    user_id: Uuid,
    tenant_id: Option<Uuid>,
) -> Result<Payer, MeteringError> {
    let Some(tenant_id) = tenant_id else {
        return Ok(Payer::Person(user_id));
    };
    let row = registry
        .catalog
        .query_one(stmt(
            "SELECT p.firm_id::text AS firm_id \
             FROM global_catalog.tenant_assignments ta \
             JOIN global_catalog.firms f ON f.id = ta.firm_id AND f.status = 'ACTIVE' \
             JOIN global_catalog.firm_clients c ON c.firm_id = f.id \
              AND c.tenant_id = ta.tenant_id AND c.status = 'ACTIVE' \
             JOIN global_catalog.firm_credit_pools p ON p.firm_id = f.id \
             WHERE ta.user_id = $1::uuid AND ta.tenant_id = $2::uuid LIMIT 1",
            vec![
                text_value(user_id.to_string()),
                text_value(tenant_id.to_string()),
            ],
        ))
        .await?;
    let firm = match row {
        Some(row) => col_opt_uuid(&row, "firm_id")?,
        None => None,
    };
    Ok(firm.map_or(Payer::Person(user_id), Payer::Firm))
}

/// The first instant of the calendar month `at` falls in (UTC).
pub fn month_start(at: DateTime<Utc>) -> DateTime<Utc> {
    use chrono::Datelike;
    at.date_naive()
        .with_day(1)
        .and_then(|day| day.and_hms_opt(0, 0, 0))
        .map_or(at, |start| start.and_utc())
}

/// A firm's pool as a check needs it.
struct PoolState {
    balance: Decimal,
    monthly_limit: Option<Decimal>,
    used_this_month: Decimal,
}

async fn pool_state(registry: &DbRegistry, firm: Uuid) -> Result<PoolState, MeteringError> {
    let row = registry
        .catalog
        .query_one(stmt(
            format!(
                "SELECT p.balance::text AS balance, p.monthly_limit::text AS monthly_limit, \
                 {POOL_USED} AS used \
                 FROM global_catalog.firm_credit_pools p WHERE p.firm_id = $1::uuid"
            ),
            vec![
                text_value(firm.to_string()),
                text_value(ts_param(month_start(Utc::now()))),
            ],
        ))
        .await?
        .ok_or_else(|| MeteringError::Internal("the firm has no pool".to_string()))?;
    Ok(PoolState {
        balance: col_decimal(&row, "balance")?,
        monthly_limit: col_opt_decimal(&row, "monthly_limit")?,
        used_this_month: col_decimal(&row, "used")?,
    })
}

/// Credits charged to pool `p` since `$2` (a month's start), as text. Charges
/// only: an operator's adjustment names no run.
pub(crate) const POOL_USED: &str = "(SELECT COALESCE(SUM(-l.amount), 0)::text \
     FROM global_catalog.ai_credit_ledger l \
     WHERE l.pool_firm_id = p.firm_id AND l.run_id IS NOT NULL \
       AND l.entry_kind IN ('DEBIT', 'ADJUST') AND l.created_at >= $2::timestamptz)";

/// Whether a call that a pool pays for must be refused: as a personal account
/// with the same balance would be, or when the month's limit is used up.
pub fn pool_blocked(
    enforce: bool,
    priced: bool,
    balance: Decimal,
    reserve: Decimal,
    monthly_limit: Option<Decimal>,
    used_this_month: Decimal,
) -> bool {
    is_blocked(enforce, priced, balance, reserve)
        || (enforce && priced && monthly_limit.is_some_and(|limit| used_this_month >= limit))
}

/// A pool's newest ledger rows, as [`ledger`] gives a person's.
pub async fn pool_ledger(
    registry: &DbRegistry,
    firm: Uuid,
    limit: i64,
    before: Option<(DateTime<Utc>, Uuid)>,
) -> Result<(Vec<LedgerEntry>, Option<String>), MeteringError> {
    ledger_page(registry, "pool_firm_id = $1::uuid", firm, limit, before).await
}

// ---------------------------------------------------------------------------
// Accounts, balance, ledger reads
// ---------------------------------------------------------------------------

/// Create the account lazily with a SIGNUP grant, race-safe: the account insert
/// is `ON CONFLICT DO NOTHING` and only the transaction that inserted it writes
/// the grant row.
pub async fn ensure_account(registry: &DbRegistry, user_id: Uuid) -> Result<(), MeteringError> {
    if user_id.is_nil() {
        return Ok(());
    }
    let existing = registry
        .catalog
        .query_one(stmt(
            "SELECT 1 AS one FROM global_catalog.ai_credit_accounts WHERE user_id = $1::uuid",
            vec![text_value(user_id.to_string())],
        ))
        .await?;
    if existing.is_some() {
        return Ok(());
    }
    let grant = credit_settings(registry).await.signup_grant;
    let tx = registry.catalog.begin().await?;
    let inserted = tx
        .query_one(stmt(
            "INSERT INTO global_catalog.ai_credit_accounts (user_id, balance) \
             VALUES ($1::uuid, $2::numeric) ON CONFLICT (user_id) DO NOTHING \
             RETURNING user_id::text AS user_id",
            vec![
                text_value(user_id.to_string()),
                text_value(decimal_text(&grant)),
            ],
        ))
        .await?;
    if inserted.is_some() && grant > Decimal::ZERO {
        insert_entry(
            &tx,
            &NewEntry {
                user_id,
                pool_firm_id: None,
                tenant_id: None,
                kind: KIND_SIGNUP,
                amount: grant,
                balance_after: grant,
                run_id: None,
                conversation_id: None,
                purpose: None,
                provider: None,
                model: None,
                prompt_tokens: 0,
                completion_tokens: 0,
                cached_prompt_tokens: 0,
                tariff: None,
                priced: true,
                memo: Some("Welcome credits"),
                created_by: None,
            },
        )
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// The account balance (the account is created on first read).
pub async fn balance(registry: &DbRegistry, user_id: Uuid) -> Result<Decimal, MeteringError> {
    ensure_account(registry, user_id).await?;
    let row = registry
        .catalog
        .query_one(stmt(
            "SELECT balance::text AS balance FROM global_catalog.ai_credit_accounts \
             WHERE user_id = $1::uuid",
            vec![text_value(user_id.to_string())],
        ))
        .await?;
    match row {
        Some(row) => col_decimal(&row, "balance"),
        None => Ok(Decimal::ZERO),
    }
}

/// One page of a user's ledger, newest first, and the cursor of the next page.
pub async fn ledger(
    registry: &DbRegistry,
    user_id: Uuid,
    limit: i64,
    before: Option<(DateTime<Utc>, Uuid)>,
) -> Result<(Vec<LedgerEntry>, Option<String>), MeteringError> {
    // What a pool paid for is the firm's ledger, not the person's.
    ledger_page(
        registry,
        "user_id = $1::uuid AND pool_firm_id IS NULL",
        user_id,
        limit,
        before,
    )
    .await
}

async fn ledger_page(
    registry: &DbRegistry,
    whose: &'static str,
    id: Uuid,
    limit: i64,
    before: Option<(DateTime<Utc>, Uuid)>,
) -> Result<(Vec<LedgerEntry>, Option<String>), MeteringError> {
    let limit = limit.clamp(1, MAX_LEDGER_LIMIT);
    let mut values = vec![text_value(id.to_string())];
    let mut keyset = String::new();
    if let Some((at, id)) = before {
        values.push(text_value(ts_param(at)));
        values.push(text_value(id.to_string()));
        keyset.push_str(" AND (created_at, entry_id) < ($2::timestamptz, $3::uuid)");
    }
    let rows = registry
        .catalog
        .query_all(stmt(
            format!(
                "SELECT {ENTRY_COLUMNS} FROM global_catalog.ai_credit_ledger \
                 WHERE {whose}{keyset} \
                 ORDER BY created_at DESC, entry_id DESC LIMIT {}",
                limit + 1
            ),
            values,
        ))
        .await?;
    let mut entries = Vec::with_capacity(rows.len());
    for row in &rows {
        entries.push(LedgerEntry::from_row(row)?);
    }
    let keep = usize::try_from(limit).unwrap_or(usize::MAX);
    let next = if entries.len() > keep {
        entries.truncate(keep);
        entries.last().map(|last| encode_cursor(last.at, &last.id))
    } else {
        None
    };
    Ok((entries, next))
}

/// The `GET /copilot/credits` body, shared by the user and admin endpoints:
/// `{balance, unit, enforced, recent[], next_cursor}`.
pub async fn credits_view(
    registry: &DbRegistry,
    user_id: Uuid,
    limit: Option<i64>,
    cursor: Option<&str>,
) -> Result<JsonValue, MeteringError> {
    let before = match cursor.map(str::trim).filter(|c| !c.is_empty()) {
        Some(raw) => Some(decode_cursor(raw).map_err(MeteringError::Invalid)?),
        None => None,
    };
    let current = balance(registry, user_id).await?;
    let (entries, next) = ledger(registry, user_id, clamp_ledger_limit(limit), before).await?;
    Ok(json!({
        "balance": format_credits(&current),
        "unit": UNIT,
        "enforced": credit_settings(registry).await.enforce,
        "recent": entries.iter().map(LedgerEntry::json).collect::<Vec<_>>(),
        "next_cursor": next,
    }))
}

/// What a run was charged in total (debit plus any late-usage adjustment), or
/// `None` while it has no ledger row.
pub async fn run_charge(
    registry: &DbRegistry,
    run_id: Uuid,
) -> Result<Option<Decimal>, MeteringError> {
    let row = registry
        .catalog
        .query_one(stmt(
            "SELECT COALESCE(SUM(-amount), 0)::text AS charge, COUNT(*)::bigint AS n \
             FROM global_catalog.ai_credit_ledger \
             WHERE run_id = $1::uuid AND entry_kind IN ('DEBIT', 'ADJUST')",
            vec![text_value(run_id.to_string())],
        ))
        .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let count: i64 = col(&row, "n")?;
    if count == 0 {
        return Ok(None);
    }
    Ok(Some(col_decimal(&row, "charge")?))
}

/// The run ids among `run_ids` that already have a `DEBIT`.
pub async fn debited_runs(
    registry: &DbRegistry,
    run_ids: &[Uuid],
) -> Result<HashSet<Uuid>, MeteringError> {
    if run_ids.is_empty() {
        return Ok(HashSet::new());
    }
    let ids: Vec<String> = run_ids.iter().map(|id| id.to_string()).collect();
    let rows = registry
        .catalog
        .query_all(stmt(
            "SELECT DISTINCT run_id::text AS run_id FROM global_catalog.ai_credit_ledger \
             WHERE entry_kind = 'DEBIT' AND run_id = ANY($1::text[]::uuid[])",
            vec![Value::from(ids)],
        ))
        .await?;
    let mut out = HashSet::new();
    for row in &rows {
        if let Some(id) = col_opt_uuid(row, "run_id")? {
            out.insert(id);
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Provider rates
// ---------------------------------------------------------------------------

/// What a call on `model` of the provider `code` is priced with at `at`: the
/// model's own price in force (the `ai_model_prices` row with the latest
/// `effective_at` not after `at`), and otherwise the provider row's rates and
/// multiplier, exactly as before per-model prices existed. An unknown provider
/// code is unpriced. The price applies whether or not the model is still
/// published, so a run that was started is always charged what it was shown.
pub async fn tariff_for(
    registry: &DbRegistry,
    code: &str,
    model: Option<&str>,
    at: DateTime<Utc>,
) -> Result<Tariff, MeteringError> {
    let row = registry
        .catalog
        .query_one(stmt(
            "SELECT p.input_credits_per_1k::text AS input_rate, \
             p.output_credits_per_1k::text AS output_rate, \
             p.credit_multiplier::text AS multiplier, \
             mp.id::text AS price_id, \
             mp.input_credits_per_1k::text AS model_input, \
             mp.output_credits_per_1k::text AS model_output, \
             mp.cached_input_credits_per_1k::text AS model_cached \
             FROM global_catalog.ai_providers p \
             LEFT JOIN LATERAL ( \
                 SELECT pr.id, pr.input_credits_per_1k, pr.output_credits_per_1k, \
                        pr.cached_input_credits_per_1k \
                 FROM global_catalog.ai_models m \
                 JOIN global_catalog.ai_model_prices pr ON pr.model_ref = m.id \
                 WHERE m.provider_id = p.id AND m.model_id = $2 \
                   AND pr.effective_at <= $3::timestamptz \
                 ORDER BY pr.effective_at DESC, pr.created_at DESC, pr.id DESC \
                 LIMIT 1 \
             ) mp ON TRUE \
             WHERE p.code = $1",
            vec![
                text_value(code),
                opt_text_value(model.map(str::to_string)),
                text_value(ts_param(at)),
            ],
        ))
        .await?;
    let Some(row) = row else {
        return Ok(Tariff::UNPRICED);
    };
    if let Some(price_id) = col_opt_uuid(&row, "price_id")? {
        return Ok(Tariff {
            rates: Rates {
                input_per_1k: col_opt_decimal(&row, "model_input")?,
                output_per_1k: col_opt_decimal(&row, "model_output")?,
                multiplier: Decimal::ONE,
            },
            cached_input_per_1k: col_opt_decimal(&row, "model_cached")?,
            price_id: Some(price_id),
        });
    }
    Ok(Tariff::provider(Rates {
        input_per_1k: col_opt_decimal(&row, "input_rate")?,
        output_per_1k: col_opt_decimal(&row, "output_rate")?,
        multiplier: col_decimal(&row, "multiplier")?,
    }))
}

/// The provider code and default model the process-wide LM resolves to.
/// Used by call sites that run on the global model rather than a run's own.
pub fn effective_attribution() -> (Option<String>, Option<String>) {
    match lm::effective_lm_settings() {
        Ok(settings) => (
            Some(lm::provider_label(&settings)),
            // The model actually called (Azure: the deployment, which need not
            // be the first listed): a model may carry its own price.
            lm::default_model_id(&settings),
        ),
        Err(_) => (None, None),
    }
}

// ---------------------------------------------------------------------------
// Preflight
// ---------------------------------------------------------------------------

/// The balance that refuses the call, or `None` when it may go ahead.
async fn blocking_balance(
    registry: &DbRegistry,
    user_id: Uuid,
    tenant_id: Option<Uuid>,
    provider: Option<&str>,
    model: Option<&str>,
    reserve: Decimal,
) -> Result<Option<Decimal>, MeteringError> {
    let tariff = match provider {
        Some(code) => tariff_for(registry, code, model, Utc::now()).await?,
        None => Tariff::UNPRICED,
    };
    if !tariff.priced() {
        return Ok(None);
    }
    match payer_for(registry, user_id, tenant_id).await? {
        Payer::Person(user_id) => {
            let current = balance(registry, user_id).await?;
            Ok(is_blocked(true, true, current, reserve).then_some(current))
        }
        Payer::Firm(firm) => {
            let pool = pool_state(registry, firm).await?;
            let blocked = pool_blocked(
                true,
                true,
                pool.balance,
                reserve,
                pool.monthly_limit,
                pool.used_this_month,
            );
            Ok(blocked.then_some(pool.balance))
        }
    }
}

/// Refuse to START a priced run when the account is out of credits. Unpriced
/// providers are never blocked, and nothing is held back: a run that overshoots
/// takes the balance negative and the next one is refused. A billing database
/// that cannot answer never blocks work (the failure is logged). A `model` with
/// its own price in force counts as priced even when its provider has no rates.
/// `tenant_id` is the workspace the call is made in: client work of a firm with
/// a pool is checked against the pool ([`payer_for`]).
pub async fn preflight(
    registry: &DbRegistry,
    user_id: Uuid,
    tenant_id: Option<Uuid>,
    provider: Option<&str>,
    model: Option<&str>,
) -> Result<(), Insufficient> {
    if user_id.is_nil() {
        return Ok(());
    }
    let settings = credit_settings(registry).await;
    if !settings.enforce {
        return Ok(());
    }
    let checked = blocking_balance(
        registry,
        user_id,
        tenant_id,
        provider,
        model,
        settings.min_reserve,
    );
    match checked.await {
        Ok(Some(balance)) => Err(Insufficient { balance }),
        Ok(None) => Ok(()),
        Err(error) => {
            tracing::error!(%user_id, error = %error, "metering_error: preflight could not read the balance");
            Ok(())
        }
    }
}

// ---------------------------------------------------------------------------
// Settling
// ---------------------------------------------------------------------------

/// The usage to bill: a run's cumulative tokens, or one call under its key.
#[derive(Debug, Clone)]
pub struct RunUsage {
    /// The run id, or the deterministic key of a call without a run
    /// ([`call_key`]).
    pub run_id: Uuid,
    /// The person billed; [`UNATTRIBUTED_USER`] bills nobody.
    pub user_id: Uuid,
    pub tenant_id: Option<Uuid>,
    pub conversation_id: Option<Uuid>,
    pub purpose: &'static str,
    /// The provider code the call ran on (`None` is unpriced).
    pub provider: Option<String>,
    pub model: Option<String>,
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
}

/// How a settle is priced beyond the usage itself. The default prices at the
/// moment of the settle, by the model the usage names, with no cached tokens.
#[derive(Debug, Clone, Default)]
pub struct Pricing {
    /// The part of `prompt_tokens` the provider served from its cache.
    pub cached_prompt_tokens: i64,
    /// The instant whose price applies (a run's start); `None` is now.
    pub at: Option<DateTime<Utc>>,
    /// The catalogue model to price by when the model the ledger records is
    /// another name for it (the relay's allowed names).
    pub price_model: Option<String>,
}

struct Billed {
    /// The tariff snapshot of the run's `DEBIT`, when it has one.
    debit: Option<Tariff>,
    /// The firm whose pool paid the debit, if one did.
    pool_firm_id: Option<Uuid>,
    prompt: i64,
    completion: i64,
    cached: i64,
}

/// Serialise the settles of one run (or call key) until the transaction ends.
async fn lock_run(tx: &DatabaseTransaction, run_id: Uuid) -> Result<(), MeteringError> {
    let (high, _) = run_id.as_u64_pair();
    tx.execute(stmt(
        "SELECT pg_advisory_xact_lock($1::bigint)",
        vec![Value::from(i64::from_ne_bytes(high.to_ne_bytes()))],
    ))
    .await?;
    Ok(())
}

async fn billed_for_run(tx: &DatabaseTransaction, run_id: Uuid) -> Result<Billed, MeteringError> {
    let rows = tx
        .query_all(stmt(
            "SELECT entry_kind, prompt_tokens, completion_tokens, cached_prompt_tokens, \
             rate_input::text AS rate_input, rate_output::text AS rate_output, \
             multiplier::text AS multiplier, rate_cached_input::text AS rate_cached_input, \
             price_id::text AS price_id, pool_firm_id::text AS pool_firm_id \
             FROM global_catalog.ai_credit_ledger \
             WHERE run_id = $1::uuid AND entry_kind IN ('DEBIT', 'ADJUST') \
             ORDER BY created_at ASC, entry_id ASC",
            vec![text_value(run_id.to_string())],
        ))
        .await?;
    let mut billed = Billed {
        debit: None,
        pool_firm_id: None,
        prompt: 0,
        completion: 0,
        cached: 0,
    };
    for row in &rows {
        let kind: String = col(row, "entry_kind")?;
        let prompt: i64 = col(row, "prompt_tokens")?;
        let completion: i64 = col(row, "completion_tokens")?;
        billed.prompt = billed.prompt.saturating_add(prompt);
        billed.completion = billed.completion.saturating_add(completion);
        billed.cached = billed
            .cached
            .saturating_add(col::<i64>(row, "cached_prompt_tokens")?);
        if kind == KIND_DEBIT {
            billed.pool_firm_id = col_opt_uuid(row, "pool_firm_id")?;
            billed.debit = Some(Tariff {
                rates: Rates {
                    input_per_1k: col_opt_decimal(row, "rate_input")?,
                    output_per_1k: col_opt_decimal(row, "rate_output")?,
                    multiplier: col_opt_decimal(row, "multiplier")?.unwrap_or(Decimal::ONE),
                },
                cached_input_per_1k: col_opt_decimal(row, "rate_cached_input")?,
                price_id: col_opt_uuid(row, "price_id")?,
            });
        }
    }
    Ok(billed)
}

async fn debit_for_run<C: ConnectionTrait>(
    conn: &C,
    run_id: Uuid,
) -> Result<Option<LedgerEntry>, MeteringError> {
    let row = conn
        .query_one(stmt(
            format!(
                "SELECT {ENTRY_COLUMNS} FROM global_catalog.ai_credit_ledger \
                 WHERE run_id = $1::uuid AND entry_kind = 'DEBIT' LIMIT 1"
            ),
            vec![text_value(run_id.to_string())],
        ))
        .await?;
    row.map(|r| LedgerEntry::from_row(&r)).transpose()
}

async fn settle_unattributed(
    registry: &DbRegistry,
    usage: &RunUsage,
    prompt: i64,
    completion: i64,
) -> Result<Option<LedgerEntry>, MeteringError> {
    let inserted = insert_entry(
        &registry.catalog,
        &NewEntry {
            user_id: UNATTRIBUTED_USER,
            pool_firm_id: None,
            tenant_id: usage.tenant_id,
            kind: KIND_DEBIT,
            amount: Decimal::ZERO,
            balance_after: Decimal::ZERO,
            run_id: Some(usage.run_id),
            conversation_id: usage.conversation_id,
            purpose: Some(usage.purpose),
            provider: usage.provider.as_deref(),
            model: usage.model.as_deref(),
            prompt_tokens: prompt,
            completion_tokens: completion,
            cached_prompt_tokens: 0,
            tariff: None,
            priced: false,
            memo: Some("unattributed"),
            created_by: None,
        },
    )
    .await?;
    match inserted {
        Some(entry) => Ok(Some(entry)),
        None => debit_for_run(&registry.catalog, usage.run_id).await,
    }
}

async fn settle_impl(
    registry: &DbRegistry,
    usage: &RunUsage,
    topup: bool,
    pricing: &Pricing,
) -> Result<Option<LedgerEntry>, MeteringError> {
    let prompt = usage.prompt_tokens.max(0);
    let completion = usage.completion_tokens.max(0);
    let cached = pricing.cached_prompt_tokens.clamp(0, prompt);
    if prompt == 0 && completion == 0 {
        return Ok(None);
    }
    if usage.user_id.is_nil() {
        return settle_unattributed(registry, usage, prompt, completion).await;
    }
    ensure_account(registry, usage.user_id).await?;
    let current = match usage.provider.as_deref() {
        Some(code) => {
            let model = pricing.price_model.as_deref().or(usage.model.as_deref());
            tariff_for(registry, code, model, pricing.at.unwrap_or_else(Utc::now)).await?
        }
        None => Tariff::UNPRICED,
    };

    let mut payer = payer_for(registry, usage.user_id, usage.tenant_id).await?;

    let tx = registry.catalog.begin().await?;
    // Two settles of one run take turns on this lock, whoever pays.
    lock_run(&tx, usage.run_id).await?;
    let billed = billed_for_run(&tx, usage.run_id).await?;
    if billed.debit.is_some() {
        // Late usage goes to whoever paid the debit, even if the person has
        // since joined or left the firm.
        payer = billed
            .pool_firm_id
            .map_or(Payer::Person(usage.user_id), Payer::Firm);
    }
    let balance = lock_balance(&tx, payer).await?;

    // What to charge now: the whole run on the first settle; afterwards only
    // the tokens that arrived since, at the rates the debit recorded.
    let (tariff, charge_prompt, charge_cached, charge_completion, kind, memo) = match billed.debit {
        None => (current, prompt, cached, completion, KIND_DEBIT, None),
        Some(snapshot) => {
            let extra_prompt = (prompt - billed.prompt).max(0);
            let extra_completion = (completion - billed.completion).max(0);
            if !topup || (extra_prompt == 0 && extra_completion == 0) {
                tx.rollback().await?;
                return debit_for_run(&registry.catalog, usage.run_id).await;
            }
            (
                snapshot,
                extra_prompt,
                (cached - billed.cached).clamp(0, extra_prompt),
                extra_completion,
                KIND_ADJUST,
                Some("late usage"),
            )
        }
    };

    let amount = charge(charge_prompt, charge_cached, charge_completion, &tariff);
    if kind == KIND_ADJUST && amount.is_zero() {
        tx.rollback().await?;
        return debit_for_run(&registry.catalog, usage.run_id).await;
    }
    // Keep the ledger arithmetic exact even at the column's edge.
    let new_balance = (balance - amount).max(-max_credits());
    let signed = new_balance - balance;

    let inserted = insert_entry(
        &tx,
        &NewEntry {
            user_id: usage.user_id,
            pool_firm_id: payer.firm(),
            tenant_id: usage.tenant_id,
            kind,
            amount: signed,
            balance_after: new_balance,
            run_id: Some(usage.run_id),
            conversation_id: usage.conversation_id,
            purpose: Some(usage.purpose),
            provider: usage.provider.as_deref(),
            model: usage.model.as_deref(),
            prompt_tokens: charge_prompt,
            completion_tokens: charge_completion,
            cached_prompt_tokens: charge_cached,
            tariff: Some(&tariff),
            priced: tariff.priced(),
            memo,
            created_by: None,
        },
    )
    .await?;
    match inserted {
        Some(entry) => {
            if !signed.is_zero() {
                write_balance(&tx, payer, &new_balance).await?;
            }
            tx.commit().await?;
            Ok(Some(entry))
        }
        None => {
            // Someone else settled the same key first; theirs stands.
            tx.rollback().await?;
            debit_for_run(&registry.catalog, usage.run_id).await
        }
    }
}

/// Bill a run that reached a terminal state, once, in one transaction: lock the
/// account, price the run's cumulative tokens, insert the `DEBIT` (a retry finds
/// it instead), and move the balance. Returns the `DEBIT`, or `None` when the
/// run used no tokens.
pub async fn settle_run(
    registry: &DbRegistry,
    usage: &RunUsage,
) -> Result<Option<LedgerEntry>, MeteringError> {
    settle_impl(registry, usage, true, &Pricing::default()).await
}

/// [`settle_run`] priced as `pricing` says (the run's start, cached tokens).
pub async fn settle_run_priced(
    registry: &DbRegistry,
    usage: &RunUsage,
    pricing: &Pricing,
) -> Result<Option<LedgerEntry>, MeteringError> {
    settle_impl(registry, usage, true, pricing).await
}

/// Bill one metered call that has no run, once under `usage.run_id` (a
/// deterministic [`call_key`]); a repeat with the same key bills nothing.
pub async fn settle_call(
    registry: &DbRegistry,
    usage: &RunUsage,
) -> Result<Option<LedgerEntry>, MeteringError> {
    settle_impl(registry, usage, false, &Pricing::default()).await
}

/// [`settle_call`] priced as `pricing` says (cached tokens, the model to
/// price by).
pub async fn settle_call_priced(
    registry: &DbRegistry,
    usage: &RunUsage,
    pricing: &Pricing,
) -> Result<Option<LedgerEntry>, MeteringError> {
    settle_impl(registry, usage, false, pricing).await
}

fn log_failure(usage: &RunUsage, error: &MeteringError) {
    tracing::error!(
        run_id = %usage.run_id,
        user_id = %usage.user_id,
        purpose = usage.purpose,
        error = %error,
        "metering_error: usage was not billed"
    );
}

/// [`settle_run_priced`] that never fails the run: a billing error is logged as
/// a `metering_error` event and the work carries on.
pub async fn settle_run_priced_logged(
    registry: &DbRegistry,
    usage: &RunUsage,
    pricing: &Pricing,
) -> Option<LedgerEntry> {
    match settle_run_priced(registry, usage, pricing).await {
        Ok(entry) => entry,
        Err(error) => {
            log_failure(usage, &error);
            None
        }
    }
}

/// [`settle_call_priced`] that never fails the call.
pub async fn settle_call_priced_logged(
    registry: &DbRegistry,
    usage: &RunUsage,
    pricing: &Pricing,
) -> Option<LedgerEntry> {
    match settle_call_priced(registry, usage, pricing).await {
        Ok(entry) => entry,
        Err(error) => {
            log_failure(usage, &error);
            None
        }
    }
}

/// [`settle_call`] that never fails the call.
pub async fn settle_call_logged(registry: &DbRegistry, usage: &RunUsage) -> Option<LedgerEntry> {
    match settle_call(registry, usage).await {
        Ok(entry) => entry,
        Err(error) => {
            log_failure(usage, &error);
            None
        }
    }
}

/// Who a call without a run is billed to.
#[derive(Debug, Clone, Copy, Default)]
pub struct Who {
    /// `None` bills nobody (ledgered as `unattributed`).
    pub user_id: Option<Uuid>,
    pub tenant_id: Option<Uuid>,
    pub conversation_id: Option<Uuid>,
}

impl Who {
    /// The signed-in person and workspace of a request.
    pub fn from_ctx(ctx: &TenantContext) -> Self {
        Who {
            user_id: Uuid::parse_str(&ctx.user_id).ok(),
            tenant_id: Uuid::parse_str(&ctx.tenant_id).ok(),
            conversation_id: None,
        }
    }

    pub fn user(user_id: Option<Uuid>, tenant_id: Option<Uuid>) -> Self {
        Who {
            user_id,
            tenant_id,
            conversation_id: None,
        }
    }
}

/// Bill one provider call that has no run: attributed to the process-wide
/// model ([`effective_attribution`]), once under `key`, never failing the work.
pub async fn meter_call(
    registry: &DbRegistry,
    who: &Who,
    purpose: &'static str,
    key: Uuid,
    usage: &dsir::LmUsage,
) {
    let (prompt, completion) = tokens_of(usage);
    if prompt == 0 && completion == 0 {
        return;
    }
    let (provider, model) = effective_attribution();
    settle_call_logged(
        registry,
        &RunUsage {
            run_id: key,
            user_id: who.user_id.unwrap_or(UNATTRIBUTED_USER),
            tenant_id: who.tenant_id,
            conversation_id: who.conversation_id,
            purpose,
            provider,
            model,
            prompt_tokens: prompt,
            completion_tokens: completion,
        },
    )
    .await;
}

/// Refuse a call that has no run when its person is out of credits: priced by
/// the process-wide provider, fail-open like [`preflight`].
pub async fn preflight_global(registry: &DbRegistry, who: &Who) -> Result<(), Insufficient> {
    let Some(user_id) = who.user_id else {
        return Ok(());
    };
    let (provider, model) = effective_attribution();
    preflight(
        registry,
        user_id,
        who.tenant_id,
        provider.as_deref(),
        model.as_deref(),
    )
    .await
}

// ---------------------------------------------------------------------------
// Admin grants and adjustments
// ---------------------------------------------------------------------------

/// Apply a signed grant or adjustment inside the caller's transaction, so the
/// admin audit row can commit with it. `GRANT` for a positive amount, `ADJUST`
/// for a negative one; refuses a result outside the ledger's range. The account
/// must exist (call [`ensure_account`] before beginning the transaction).
pub async fn grant_in(
    tx: &DatabaseTransaction,
    user_id: Uuid,
    amount: Decimal,
    memo: Option<&str>,
    admin: &str,
) -> Result<LedgerEntry, MeteringError> {
    adjust_in(tx, Payer::Person(user_id), amount, memo, admin).await
}

/// [`grant_in`] for a firm's pool, which must exist.
pub async fn adjust_pool_in(
    tx: &DatabaseTransaction,
    firm: Uuid,
    amount: Decimal,
    reason: &str,
    admin: &str,
) -> Result<LedgerEntry, MeteringError> {
    adjust_in(tx, Payer::Firm(firm), amount, Some(reason), admin).await
}

async fn adjust_in(
    tx: &DatabaseTransaction,
    payer: Payer,
    amount: Decimal,
    memo: Option<&str>,
    admin: &str,
) -> Result<LedgerEntry, MeteringError> {
    if amount.is_zero() {
        return Err(MeteringError::Invalid(
            "amount must not be zero".to_string(),
        ));
    }
    if amount.abs() > max_credits() {
        return Err(MeteringError::Invalid("amount is too large".to_string()));
    }
    let balance = lock_balance(tx, payer).await?;
    let new_balance = balance
        .checked_add(amount)
        .filter(|b| b.abs() <= max_credits())
        .ok_or_else(|| {
            MeteringError::Invalid("the balance would leave the representable range".to_string())
        })?;
    let kind = if amount > Decimal::ZERO {
        KIND_GRANT
    } else {
        KIND_ADJUST
    };
    let entry = insert_entry(
        tx,
        &NewEntry {
            user_id: match payer {
                Payer::Person(id) => id,
                Payer::Firm(_) => UNATTRIBUTED_USER,
            },
            pool_firm_id: payer.firm(),
            tenant_id: None,
            kind,
            amount,
            balance_after: new_balance,
            run_id: None,
            conversation_id: None,
            purpose: None,
            provider: None,
            model: None,
            prompt_tokens: 0,
            completion_tokens: 0,
            cached_prompt_tokens: 0,
            tariff: None,
            priced: true,
            memo,
            created_by: Some(admin),
        },
    )
    .await?
    .ok_or_else(|| MeteringError::Internal("the ledger row was not written".to_string()))?;
    write_balance(tx, payer, &new_balance).await?;
    Ok(entry)
}

/// One ledger row by id.
pub async fn entry_by_id<C: ConnectionTrait>(
    conn: &C,
    entry_id: Uuid,
) -> Result<LedgerEntry, MeteringError> {
    let row = conn
        .query_one(stmt(
            format!(
                "SELECT {ENTRY_COLUMNS} FROM global_catalog.ai_credit_ledger \
                 WHERE entry_id = $1::uuid"
            ),
            vec![text_value(entry_id.to_string())],
        ))
        .await?
        .ok_or_else(|| MeteringError::Internal("the ledger row is missing".to_string()))?;
    LedgerEntry::from_row(&row)
}

/// Removes up to `requested` credits (a positive amount) from the account in
/// the caller's transaction, never taking the balance below zero. Returns what
/// was actually removed and the balance after; an empty balance removes
/// nothing and writes no ledger row. The account must exist.
pub async fn reverse_in(
    tx: &DatabaseTransaction,
    user_id: Uuid,
    requested: Decimal,
    memo: Option<&str>,
    admin: &str,
) -> Result<(Decimal, Decimal), MeteringError> {
    if requested <= Decimal::ZERO {
        return Err(MeteringError::Invalid(
            "amount must be greater than zero".to_string(),
        ));
    }
    if requested > max_credits() {
        return Err(MeteringError::Invalid("amount is too large".to_string()));
    }
    let balance = lock_balance(tx, Payer::Person(user_id)).await?;
    let removed = requested.min(balance.max(Decimal::ZERO));
    if removed.is_zero() {
        return Ok((Decimal::ZERO, balance));
    }
    let entry = grant_in(tx, user_id, -removed, memo, admin).await?;
    Ok((removed, entry.balance_after))
}

/// [`grant_in`] in its own transaction (creates the account first).
pub async fn grant(
    registry: &DbRegistry,
    user_id: Uuid,
    amount: Decimal,
    memo: Option<&str>,
    admin: &str,
) -> Result<LedgerEntry, MeteringError> {
    ensure_account(registry, user_id).await?;
    let tx = registry.catalog.begin().await?;
    let entry = grant_in(&tx, user_id, amount, memo, admin).await?;
    tx.commit().await?;
    Ok(entry)
}

// ---------------------------------------------------------------------------
// Tests (pure parts)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn d(text: &str) -> Decimal {
        Decimal::from_str(text).unwrap()
    }

    fn rates(input: Option<&str>, output: Option<&str>, multiplier: &str) -> Rates {
        Rates {
            input_per_1k: input.map(d),
            output_per_1k: output.map(d),
            multiplier: d(multiplier),
        }
    }

    #[test]
    fn price_follows_the_formula() {
        // (1500/1000*2 + 500/1000*6) * 1.5 = (3 + 3) * 1.5 = 9
        let r = rates(Some("2"), Some("6"), "1.5");
        assert_eq!(price(1500, 500, &r), d("9"));
        assert_eq!(format_credits(&price(1500, 500, &r)), "9.000000");
    }

    #[test]
    fn zero_tokens_cost_nothing() {
        let r = rates(Some("2"), Some("6"), "3");
        assert_eq!(price(0, 0, &r), Decimal::ZERO);
        assert_eq!(price(-5, -9, &r), Decimal::ZERO);
    }

    #[test]
    fn an_unpriced_provider_costs_nothing_whatever_the_tokens() {
        assert_eq!(price(1_000_000, 1_000_000, &Rates::UNPRICED), Decimal::ZERO);
        assert!(!Rates::UNPRICED.priced());
        // A multiplier alone does not make a provider priced.
        let r = rates(None, None, "5");
        assert_eq!(price(1000, 1000, &r), Decimal::ZERO);
    }

    #[test]
    fn one_missing_rate_counts_as_zero_for_that_side() {
        let r = rates(Some("2"), None, "1");
        assert!(r.priced());
        assert_eq!(price(1000, 5000, &r), d("2"));
        let r = rates(None, Some("4"), "1");
        assert_eq!(price(5000, 500, &r), d("2"));
    }

    #[test]
    fn the_multiplier_scales_the_whole_cost() {
        let base = rates(Some("1"), Some("1"), "1");
        let doubled = rates(Some("1"), Some("1"), "2");
        let tenth = rates(Some("1"), Some("1"), "0.1");
        assert_eq!(price(1000, 1000, &base), d("2"));
        assert_eq!(price(1000, 1000, &doubled), d("4"));
        assert_eq!(price(1000, 1000, &tenth), d("0.2"));
    }

    #[test]
    fn rounding_is_half_even_and_happens_once() {
        // 1 token at 0.0005 per 1k = 0.0000005 -> half-even to 0.000000
        let r = rates(Some("0.0005"), Some("0"), "1");
        assert_eq!(price(1, 0, &r), d("0"));
        // 3 tokens = 0.0000015 -> 0.000002 (the even neighbour)
        assert_eq!(price(3, 0, &r), d("0.000002"));
        // 5 tokens = 0.0000025 -> 0.000002
        assert_eq!(price(5, 0, &r), d("0.000002"));
        // 7 tokens = 0.0000035 -> 0.000004
        assert_eq!(price(7, 0, &r), d("0.000004"));
        // Rounded once, not per side: two halves that each round down still
        // add up before the single rounding.
        let both = rates(Some("0.0005"), Some("0.0005"), "1");
        assert_eq!(price(1, 1, &both), d("0.000001"));
    }

    #[test]
    fn large_numbers_do_not_overflow() {
        let r = rates(Some("1000000"), Some("1000000"), "1000");
        let cost = price(i64::MAX, i64::MAX, &r);
        assert!(cost <= max_credits());
        assert!(cost > Decimal::ZERO);
        // Even absurd rates saturate instead of panicking.
        let absurd = Rates {
            input_per_1k: Some(Decimal::MAX),
            output_per_1k: Some(Decimal::MAX),
            multiplier: Decimal::MAX,
        };
        assert_eq!(price(i64::MAX, i64::MAX, &absurd), max_credits());
    }

    #[test]
    fn a_price_is_never_negative() {
        let r = Rates {
            input_per_1k: Some(d("-3")),
            output_per_1k: Some(d("-3")),
            multiplier: d("-2"),
        };
        assert_eq!(price(1000, 1000, &r), Decimal::ZERO);
        for tokens in [0_i64, 1, 999, 123_456, i64::MAX] {
            let r = rates(Some("0.3"), Some("0.9"), "1.25");
            assert!(price(tokens, tokens / 2, &r) >= Decimal::ZERO);
        }
    }

    #[test]
    fn credits_render_with_exactly_six_places() {
        assert_eq!(format_credits(&d("123.45")), "123.450000");
        assert_eq!(format_credits(&d("0")), "0.000000");
        assert_eq!(format_credits(&d("-2")), "-2.000000");
        assert_eq!(format_credits(&d("-0.002")), "-0.002000");
        assert_eq!(format_credits(&d("1.0000005")), "1.000000");
        assert_eq!(format_credits(&d("1.0000015")), "1.000002");
        assert_eq!(format_credits(&max_credits()), "99999999999999.999999");
    }

    #[test]
    fn adjustments_parse_signed_plain_decimals() {
        assert_eq!(parse_adjustment("50.0").unwrap(), d("50.0"));
        assert_eq!(parse_adjustment("-12.5").unwrap(), d("-12.5"));
        assert_eq!(parse_adjustment("+3").unwrap(), d("3"));
        assert_eq!(parse_adjustment(" 0.000001 ").unwrap(), d("0.000001"));
        for bad in [
            "",
            "  ",
            "0",
            "0.0",
            "-0",
            "1e3",
            "1,000",
            ".5",
            "5.",
            "abc",
            "--1",
            "1.0000001",
            "NaN",
            "1 000",
            "999999999999999",
        ] {
            assert!(parse_adjustment(bad).is_err(), "{bad:?} must be rejected");
        }
        assert!(parse_adjustment("99999999999999.999999").is_ok());
        assert!(parse_adjustment("-99999999999999.999999").is_ok());
        assert!(parse_adjustment("100000000000000").is_err());
    }

    #[test]
    fn rates_parse_non_negative_bounded_decimals() {
        assert_eq!(parse_rate("input_credits_per_1k", "0").unwrap(), d("0"));
        assert_eq!(parse_rate("input_credits_per_1k", "2.5").unwrap(), d("2.5"));
        assert_eq!(
            parse_rate("input_credits_per_1k", "1000000").unwrap(),
            d("1000000")
        );
        for bad in ["-1", "+1", "1000000.000001", "1e2", "", "x", "0.0000001"] {
            let err = parse_rate("output_credits_per_1k", bad).unwrap_err();
            assert!(err.starts_with("output_credits_per_1k"), "{err}");
        }
    }

    #[test]
    fn multipliers_are_positive_and_bounded() {
        assert_eq!(parse_multiplier("1").unwrap(), d("1"));
        assert_eq!(parse_multiplier("0.0001").unwrap(), d("0.0001"));
        assert_eq!(parse_multiplier("1000").unwrap(), d("1000"));
        for bad in [
            "0",
            "0.0000",
            "-1",
            "1000.0001",
            "0.00001",
            "",
            "abc",
            "1e1",
        ] {
            assert!(parse_multiplier(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn enforcement_defaults_on_and_off_values_disable_it() {
        assert!(parse_enforce(None));
        assert!(parse_enforce(Some("")));
        assert!(parse_enforce(Some("on")));
        assert!(parse_enforce(Some("true")));
        assert!(parse_enforce(Some("garbage")));
        for off in ["off", "OFF", " Off ", "0", "false", "False", "no", "NO"] {
            assert!(!parse_enforce(Some(off)), "{off:?}");
        }
    }

    #[test]
    fn credit_env_values_fall_back_on_anything_unusable() {
        let default = d("100");
        assert_eq!(parse_credit_env(None, default), default);
        assert_eq!(parse_credit_env(Some(""), default), default);
        assert_eq!(parse_credit_env(Some("  "), default), default);
        assert_eq!(parse_credit_env(Some("250.5"), default), d("250.5"));
        assert_eq!(parse_credit_env(Some("0"), default), d("0"));
        for bad in ["-5", "abc", "1e3", "1.0000001", "999999999999999"] {
            assert_eq!(parse_credit_env(Some(bad), default), default, "{bad:?}");
        }
    }

    #[test]
    fn blocking_needs_enforcement_a_priced_provider_and_a_low_balance() {
        let zero = Decimal::ZERO;
        let reserve = d("5");
        assert!(is_blocked(true, true, zero, zero));
        assert!(is_blocked(true, true, d("-0.000001"), zero));
        assert!(!is_blocked(true, true, d("0.000001"), zero));
        // The reserve raises the bar.
        assert!(is_blocked(true, true, d("4.999999"), reserve));
        assert!(!is_blocked(true, true, d("5"), reserve));
        // Unpriced providers and a disabled switch never block.
        assert!(!is_blocked(true, false, d("-100"), reserve));
        assert!(!is_blocked(false, true, d("-100"), reserve));
    }

    #[test]
    fn call_keys_are_deterministic_and_distinct() {
        let a = call_key("eval", &["run-1", "case-7"]);
        assert_eq!(a, call_key("eval", &["run-1", "case-7"]));
        assert_ne!(a, call_key("eval", &["run-1", "case-8"]));
        assert_ne!(a, call_key("suggest", &["run-1", "case-7"]));
        // Part boundaries matter: ["ab","c"] is not ["a","bc"].
        assert_ne!(call_key("p", &["ab", "c"]), call_key("p", &["a", "bc"]));
        // Version-5 layout and RFC 4122 variant.
        assert_eq!(a.get_version_num(), 5);
        assert_eq!(a.as_bytes()[8] & 0xc0, 0x80);
    }

    #[test]
    fn cursors_round_trip_and_reject_garbage() {
        let at = DateTime::<Utc>::from_timestamp_micros(1_759_000_000_123_456).unwrap();
        let id = Uuid::new_v4();
        let token = encode_cursor(at, &id);
        assert!(token
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
        assert_eq!(decode_cursor(&token).unwrap(), (at, id));
        for bad in ["", "!!!", "bm90LWEtY3Vyc29y", "MX4y", "~"] {
            assert!(decode_cursor(bad).is_err(), "{bad:?} must not decode");
        }
    }

    #[test]
    fn ledger_limits_default_and_clamp() {
        assert_eq!(clamp_ledger_limit(None), 20);
        assert_eq!(clamp_ledger_limit(Some(5)), 5);
        assert_eq!(clamp_ledger_limit(Some(0)), 1);
        assert_eq!(clamp_ledger_limit(Some(-4)), 1);
        assert_eq!(clamp_ledger_limit(Some(100)), 100);
        assert_eq!(clamp_ledger_limit(Some(10_000)), 100);
    }

    #[test]
    fn token_counts_saturate_and_a_total_only_report_is_billed_as_prompt() {
        let usage = |prompt, completion, total| dsir::LmUsage {
            prompt_tokens: prompt,
            completion_tokens: completion,
            total_tokens: total,
        };
        assert_eq!(tokens_of(&usage(7, 5, 12)), (7, 5));
        assert_eq!(tokens_of(&usage(0, 0, 0)), (0, 0));
        assert_eq!(tokens_of(&usage(0, 0, 40)), (40, 0));
        assert_eq!(tokens_of(&usage(u64::MAX, 1, 0)), (i64::MAX, 1));
        assert_eq!(tokens_of(&usage(0, u64::MAX, u64::MAX)), (0, i64::MAX));
    }

    #[test]
    fn a_ledger_entry_serialises_the_documented_keys() {
        let at = DateTime::<Utc>::from_timestamp_micros(1_759_000_000_123_456).unwrap();
        let entry = LedgerEntry {
            id: Uuid::nil(),
            at,
            kind: KIND_DEBIT.to_string(),
            amount: d("-0.5"),
            balance_after: d("99.5"),
            run_id: Some(Uuid::nil()),
            conversation_id: None,
            purpose: Some(PURPOSE_CHAT.to_string()),
            provider_id: Some("acme".to_string()),
            model_id: Some("gpt".to_string()),
            prompt_tokens: 10,
            completion_tokens: 4,
            priced: true,
            memo: None,
            created_by: None,
            rate_input: None,
            rate_output: None,
            multiplier: None,
            rate_cached_input: None,
            cached_prompt_tokens: 0,
            price_id: None,
            user_id: None,
            tenant_id: None,
            pool_firm_id: None,
        };
        let json = entry.json();
        assert_eq!(json["amount"], "-0.500000");
        assert_eq!(json["balance_after"], "99.500000");
        assert_eq!(json["kind"], "DEBIT");
        assert_eq!(json["priced"], true);
        assert!(json["conversation_id"].is_null());
        assert!(json["memo"].is_null());
        for key in [
            "id",
            "at",
            "kind",
            "amount",
            "balance_after",
            "run_id",
            "conversation_id",
            "purpose",
            "model_id",
            "prompt_tokens",
            "completion_tokens",
            "priced",
            "memo",
        ] {
            assert!(json.get(key).is_some(), "missing {key}");
        }
    }

    #[test]
    fn cached_tokens_are_charged_at_their_own_rate() {
        let tariff = Tariff {
            rates: rates(Some("2"), Some("6"), "1"),
            cached_input_per_1k: Some(d("0.5")),
            price_id: None,
        };
        // 600 * 2 + 400 * 0.5 + 500 * 6 = 4400 / 1000
        assert_eq!(charge(1000, 400, 500, &tariff), d("4.4"));
        // Without a cached rate they cost the input rate.
        let plain = Tariff::provider(tariff.rates);
        assert_eq!(charge(1000, 400, 500, &plain), d("5"));
        assert_eq!(charge(0, 0, 0, &tariff), Decimal::ZERO);
    }

    #[test]
    fn a_month_starts_on_its_first_day_in_utc() {
        let at = |text: &str| {
            DateTime::parse_from_rfc3339(text)
                .unwrap()
                .with_timezone(&Utc)
        };
        assert_eq!(
            month_start(at("2026-12-25T15:04:05Z")),
            at("2026-12-01T00:00:00Z")
        );
        assert_eq!(
            month_start(at("2027-01-01T02:00:00+05:30")),
            at("2026-12-01T00:00:00Z")
        );
    }

    #[test]
    fn who_reads_a_request_context() {
        let user = Uuid::new_v4();
        let tenant = Uuid::new_v4();
        let ctx = TenantContext {
            user_id: user.to_string(),
            tenant_id: tenant.to_string(),
            schema_name: "s".to_string(),
            scopes: vec![],
        };
        let who = Who::from_ctx(&ctx);
        assert_eq!(who.user_id, Some(user));
        assert_eq!(who.tenant_id, Some(tenant));
        let bad = TenantContext {
            user_id: "not-a-uuid".to_string(),
            ..ctx
        };
        assert_eq!(Who::from_ctx(&bad).user_id, None);
    }

    /// A plain decimal, a string an operator could mistype, or nothing.
    fn setting_text() -> impl proptest::strategy::Strategy<Value = Option<String>> {
        use proptest::prelude::*;
        prop::option::of(prop_oneof![
            (0_i64..1_000_000_000).prop_map(|n| Decimal::new(n, 6).to_string()),
            Just("-5".to_string()),
            Just("1e3".to_string()),
            "[ -~]{0,8}",
        ])
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig {
            cases: 256,
            ..proptest::prelude::ProptestConfig::default()
        })]

        /// Property 1: with no model price, the charge for any token counts,
        /// cached count and provider rates equals `price` for those tokens and
        /// rates, so an installation that sets no per-model price is charged
        /// exactly as before.
        /// Validates: Requirements 2.8, 3.1
        #[test]
        fn property_1_without_a_model_price_nothing_changes(
            prompt in -10_i64..5_000_000_000,
            completion in -10_i64..5_000_000_000,
            cached in -10_i64..6_000_000_000,
            input in proptest::option::of(0_i64..1_000_000_000_000),
            output in proptest::option::of(0_i64..1_000_000_000_000),
            multiplier in 1_i64..10_000_000,
        ) {
            let rates = Rates {
                input_per_1k: input.map(|n| Decimal::new(n, 6)),
                output_per_1k: output.map(|n| Decimal::new(n, 6)),
                multiplier: Decimal::new(multiplier, 4),
            };
            let tariff = Tariff::provider(rates);
            proptest::prop_assert_eq!(
                charge(prompt, cached, completion, &tariff),
                price(prompt, completion, &rates)
            );
            proptest::prop_assert_eq!(tariff.priced(), rates.priced());
        }

        /// Property 6: cached tokens charged at the input rate cost what
        /// `price` says; a cached count above the prompt counts as the whole
        /// prompt; a cheaper cached rate never raises the charge.
        /// Validates: Requirements 3.3
        #[test]
        fn property_6_cached_tokens(
            prompt in 0_i64..10_000_000,
            completion in 0_i64..10_000_000,
            cached in 0_i64..20_000_000,
            input in 1_i64..1_000_000_000,
            output in 1_i64..1_000_000_000,
            cheaper in 0_i64..1_000_000_000,
        ) {
            let rates = Rates {
                input_per_1k: Some(Decimal::new(input, 6)),
                output_per_1k: Some(Decimal::new(output, 6)),
                multiplier: Decimal::ONE,
            };
            let with = |rate: i64| Tariff {
                rates,
                cached_input_per_1k: Some(Decimal::new(rate, 6)),
                price_id: Some(Uuid::nil()),
            };
            let full = price(prompt, completion, &rates);
            proptest::prop_assert_eq!(charge(prompt, cached, completion, &with(input)), full);
            let tariff = with(cheaper.min(input));
            let charged = charge(prompt, cached, completion, &tariff);
            proptest::prop_assert!(charged <= full && charged >= Decimal::ZERO);
            proptest::prop_assert_eq!(
                charge(prompt, prompt.saturating_add(cached), completion, &tariff),
                charge(prompt, prompt, completion, &tariff)
            );
        }

        /// Property 14: with no monthly limit a pool is refused exactly when a
        /// personal account with the same balance would be; with one, also when
        /// the month's use has reached it; never when enforcement is off or the
        /// call is unpriced.
        /// Validates: Requirements 12.4
        #[test]
        fn property_14_pool_refusals(
            enforce in proptest::bool::ANY,
            priced in proptest::bool::ANY,
            balance in -5_000_000_i64..5_000_000,
            reserve in 0_i64..5_000_000,
            limit in proptest::option::of(0_i64..5_000_000),
            used in 0_i64..5_000_000,
        ) {
            let credits = |units: i64| Decimal::new(units, 6);
            let (balance, reserve, used) = (credits(balance), credits(reserve), credits(used));
            let limit = limit.map(credits);
            let personal = is_blocked(enforce, priced, balance, reserve);
            proptest::prop_assert_eq!(
                pool_blocked(enforce, priced, balance, reserve, None, used),
                personal
            );
            let blocked = pool_blocked(enforce, priced, balance, reserve, limit, used);
            let spent = limit.is_some_and(|limit| used >= limit);
            proptest::prop_assert_eq!(blocked, enforce && priced && (personal || spent));
        }

        /// Property 7: for each credit setting the stored value wins over the
        /// environment and the environment over the default; no input yields a
        /// negative amount.
        /// Validates: Requirements 6.2, 6.3
        #[test]
        fn property_7_credit_settings_precedence(
            stored_grant in setting_text(),
            stored_reserve in setting_text(),
            stored_enforce in proptest::option::of(proptest::bool::ANY),
            env_grant in setting_text(),
            env_reserve in setting_text(),
            env_enforce in proptest::option::of("(on|off|0|no|true)"),
        ) {
            let mut value = serde_json::Map::new();
            if let Some(raw) = &stored_grant {
                value.insert("signup_grant".into(), json!(raw));
            }
            if let Some(raw) = &stored_reserve {
                value.insert("min_reserve".into(), json!(raw));
            }
            if let Some(on) = stored_enforce {
                value.insert("enforce".into(), json!(on));
            }
            let env = CreditEnv {
                enforce: env_enforce.clone(),
                signup_grant: env_grant.clone(),
                min_reserve: env_reserve.clone(),
            };
            let got = resolve_credit_settings(Some(&JsonValue::Object(value)), &env);
            let expect = |stored: &Option<String>, env: &Option<String>, default: Decimal| {
                stored
                    .as_deref()
                    .and_then(|raw| parse_credit_amount("x", raw).ok())
                    .unwrap_or_else(|| parse_credit_env(env.as_deref(), default))
            };
            proptest::prop_assert_eq!(
                got.signup_grant,
                expect(&stored_grant, &env_grant, Decimal::from(DEFAULT_SIGNUP_GRANT))
            );
            proptest::prop_assert_eq!(
                got.min_reserve,
                expect(&stored_reserve, &env_reserve, Decimal::ZERO)
            );
            proptest::prop_assert_eq!(
                got.enforce,
                stored_enforce.unwrap_or_else(|| parse_enforce(env_enforce.as_deref()))
            );
            proptest::prop_assert!(got.signup_grant >= Decimal::ZERO);
            proptest::prop_assert!(got.min_reserve >= Decimal::ZERO);
            // With nothing stored the environment alone decides, as before.
            let bare = resolve_credit_settings(None, &env);
            proptest::prop_assert_eq!(
                bare.signup_grant,
                parse_credit_env(env_grant.as_deref(), Decimal::from(DEFAULT_SIGNUP_GRANT))
            );
        }
    }
}
