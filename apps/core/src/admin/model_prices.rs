//! Per-model AI prices (`global_catalog.ai_model_prices`): effective-dated,
//! append-only rows. A change adds a row; nothing is ever updated or removed.
//!
//! The price in force for a model at an instant is the row with the latest
//! `effective_at` not after it ([`in_force`]; `copilot::metering::tariff_for`
//! runs the same ordering in SQL). A model with no row in force costs what its
//! provider row says, exactly as before.
//!
//! Guards on a new price ([`decide`]): every rate is greater than zero; it does
//! not take effect in the past; and a move of more than 50% in any rate against
//! the price in force is refused until the request confirms it, the refusal
//! naming each rate's old and new value so a console can show a confirm step.
//!
//! Credits are exact decimals taken as strings; no float enters or leaves.

use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use chrono::{DateTime, Duration, Utc};
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, TransactionTrait, Value};
use serde::Deserialize;
use serde_json::{json, Value as JsonValue};
use std::str::FromStr;
use uuid::Uuid;

use super::{
    audit,
    auth::AdminPrincipal,
    error::AdminError,
    page::{self, Keyed},
    registry,
    sql::{self, SqlBuilder},
    validate, AdminJson, AdminQuery,
};
use crate::{
    copilot::metering::{self, Rates},
    AppState,
};

/// A requested effective time this far in the past is taken as "now" (clock
/// skew between a console and the server); anything older is refused.
pub const PAST_GRACE_SECS: i64 = 60;

pub const CODE_NOT_POSITIVE: &str = "PRICE_NOT_POSITIVE";
pub const CODE_IN_PAST: &str = "PRICE_IN_PAST";
pub const CODE_NEEDS_CONFIRMATION: &str = "PRICE_CHANGE_NEEDS_CONFIRMATION";

pub const RATE_INPUT: &str = "input_credits_per_1k";
pub const RATE_OUTPUT: &str = "output_credits_per_1k";
pub const RATE_CACHED: &str = "cached_input_credits_per_1k";

// ---------------------------------------------------------------------------
// Pure model
// ---------------------------------------------------------------------------

/// The three rates of a price, in credits per 1,000 tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PriceRates {
    pub input: Decimal,
    pub output: Decimal,
    /// `None` charges cached input tokens as input tokens.
    pub cached_input: Option<Decimal>,
}

impl PriceRates {
    /// The rate cached input tokens are charged at.
    pub fn effective_cached(&self) -> Decimal {
        self.cached_input.unwrap_or(self.input)
    }
}

/// What the model costs the platform, per 1,000 tokens, in `currency`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cost {
    pub currency: String,
    pub input: Option<Decimal>,
    pub output: Option<Decimal>,
    pub cached_input: Option<Decimal>,
}

/// One `ai_model_prices` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PriceRow {
    pub id: Uuid,
    pub model_ref: Uuid,
    pub provider_code: String,
    pub model_id: String,
    pub rates: PriceRates,
    pub cost: Option<Cost>,
    pub effective_at: DateTime<Utc>,
    pub reason: String,
    pub set_by: String,
    pub confirmed_large_change: bool,
    pub created_at: DateTime<Utc>,
}

/// The price in force at `at`: the latest `effective_at` not after it, then
/// the latest `created_at`, then the greatest `id`. `None` when every row is
/// later (or there is none).
pub fn in_force(rows: &[PriceRow], at: DateTime<Utc>) -> Option<&PriceRow> {
    rows.iter()
        .filter(|row| row.effective_at <= at)
        .max_by_key(|row| (row.effective_at, row.created_at, row.id))
}

/// Where the rates a new price is compared with came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BaselineSource {
    /// The model's own price in force.
    Model,
    /// The provider row's rates times its multiplier.
    Provider,
}

impl BaselineSource {
    pub fn as_str(self) -> &'static str {
        match self {
            BaselineSource::Model => "model",
            BaselineSource::Provider => "provider",
        }
    }
}

/// The rates in force that a new price is compared with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Baseline {
    pub source: BaselineSource,
    pub input: Decimal,
    pub output: Decimal,
    pub cached_input: Decimal,
}

/// What the model costs at `at` before the new price: its own price in force,
/// else the provider's rates times the multiplier (a side with no rate counts
/// as 0), else nothing to compare with.
pub fn baseline(rows: &[PriceRow], provider: &Rates, at: DateTime<Utc>) -> Option<Baseline> {
    if let Some(row) = in_force(rows, at) {
        return Some(Baseline {
            source: BaselineSource::Model,
            input: row.rates.input,
            output: row.rates.output,
            cached_input: row.rates.effective_cached(),
        });
    }
    if !provider.priced() {
        return None;
    }
    let scaled = |rate: Option<Decimal>| {
        rate.unwrap_or(Decimal::ZERO)
            .max(Decimal::ZERO)
            .checked_mul(provider.multiplier.max(Decimal::ZERO))
            .unwrap_or(Decimal::MAX)
    };
    let input = scaled(provider.input_per_1k);
    Some(Baseline {
        source: BaselineSource::Provider,
        input,
        output: scaled(provider.output_per_1k),
        cached_input: input,
    })
}

/// One rate that moves by more than 50%.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub rate: &'static str,
    pub old: Decimal,
    pub new: Decimal,
}

/// Whether `new` differs from `old` by more than 50% of `old`. Exactly 50% is
/// not "more than".
pub fn moves_more_than_half(old: Decimal, new: Decimal) -> bool {
    let delta = (new - old).abs();
    match delta.checked_mul(Decimal::TWO) {
        Some(doubled) => doubled > old,
        None => true,
    }
}

/// The rates of `new` that move by more than 50% against `baseline`.
pub fn large_changes(baseline: &Baseline, new: &PriceRates) -> Vec<Change> {
    [
        (RATE_INPUT, baseline.input, new.input),
        (RATE_OUTPUT, baseline.output, new.output),
        (RATE_CACHED, baseline.cached_input, new.effective_cached()),
    ]
    .into_iter()
    .filter(|(_, old, new)| moves_more_than_half(*old, *new))
    .map(|(rate, old, new)| Change { rate, old, new })
    .collect()
}

/// A price an operator asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PriceRequest {
    pub rates: PriceRates,
    pub cost: Option<Cost>,
    /// `None` takes effect now.
    pub effective_at: Option<DateTime<Utc>>,
    pub reason: String,
    pub confirm_large_change: bool,
}

/// Why a price is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// A rate is zero or negative.
    NotPositive(&'static str),
    /// It would take effect in the past.
    InPast {
        effective_at: DateTime<Utc>,
        now: DateTime<Utc>,
    },
    /// A rate moves by more than 50% and the request does not confirm it.
    NeedsConfirmation {
        source: BaselineSource,
        changes: Vec<Change>,
    },
}

/// An accepted price: when it takes effect and whether a large change was
/// confirmed to get it accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Accepted {
    pub effective_at: DateTime<Utc>,
    pub confirmed_large_change: bool,
}

/// Judge a requested price against the model's history and its provider's
/// rates, at `now`.
pub fn decide(
    history: &[PriceRow],
    provider: &Rates,
    request: &PriceRequest,
    now: DateTime<Utc>,
) -> Result<Accepted, Refusal> {
    let rates = &request.rates;
    if rates.input <= Decimal::ZERO {
        return Err(Refusal::NotPositive(RATE_INPUT));
    }
    if rates.output <= Decimal::ZERO {
        return Err(Refusal::NotPositive(RATE_OUTPUT));
    }
    if rates.cached_input.is_some_and(|rate| rate <= Decimal::ZERO) {
        return Err(Refusal::NotPositive(RATE_CACHED));
    }
    let requested = request.effective_at.unwrap_or(now);
    if requested < now - Duration::seconds(PAST_GRACE_SECS) {
        return Err(Refusal::InPast {
            effective_at: requested,
            now,
        });
    }
    // Never before the row is written.
    let effective_at = requested.max(now);
    let changes = match baseline(history, provider, effective_at) {
        Some(found) => {
            let changes = large_changes(&found, rates);
            if !changes.is_empty() && !request.confirm_large_change {
                return Err(Refusal::NeedsConfirmation {
                    source: found.source,
                    changes,
                });
            }
            changes
        }
        None => Vec::new(),
    };
    Ok(Accepted {
        effective_at,
        confirmed_large_change: !changes.is_empty(),
    })
}

/// A decimal as the wire shows it: no trailing zeros (`"2"`, `"0.5"`).
pub fn decimal_text(value: Decimal) -> String {
    value.normalize().to_string()
}

fn refusal_error(refusal: Refusal) -> AdminError {
    match refusal {
        Refusal::NotPositive(field) => AdminError::refused_invalid(
            CODE_NOT_POSITIVE,
            format!("{field} must be greater than 0"),
            json!({ "field": field }),
        ),
        Refusal::InPast { effective_at, now } => AdminError::refused_invalid(
            CODE_IN_PAST,
            "a price cannot take effect in the past",
            json!({
                "effective_at": crate::render::format_utc_isoformat(effective_at),
                "now": crate::render::format_utc_isoformat(now),
            }),
        ),
        Refusal::NeedsConfirmation { source, changes } => AdminError::refused_conflict(
            CODE_NEEDS_CONFIRMATION,
            "this price changes a rate by more than 50%; send confirm_large_change to apply it",
            json!({
                "compared_with": source.as_str(),
                "changes": changes
                    .iter()
                    .map(|change| json!({
                        "rate": change.rate,
                        "old": decimal_text(change.old),
                        "new": decimal_text(change.new),
                    }))
                    .collect::<Vec<_>>(),
                "confirm_with": { "confirm_large_change": true },
            }),
        ),
    }
}

// ---------------------------------------------------------------------------
// Rows
// ---------------------------------------------------------------------------

/// The price columns of `ai_model_prices` aliased `pr`, each named with the
/// given prefix (so a model list can carry its price in force beside its own
/// columns).
pub(super) fn price_columns(prefix: &str) -> String {
    [
        ("id::text", "id"),
        ("model_ref::text", "model_ref"),
        ("provider_code", "provider_code"),
        ("model_id", "model_id"),
        ("input_credits_per_1k::text", "input"),
        ("output_credits_per_1k::text", "output"),
        ("cached_input_credits_per_1k::text", "cached"),
        ("cost_currency", "cost_currency"),
        ("cost_input_per_1k::text", "cost_input"),
        ("cost_output_per_1k::text", "cost_output"),
        ("cost_cached_input_per_1k::text", "cost_cached"),
        ("effective_at", "effective_at"),
        ("reason", "reason"),
        ("set_by", "set_by"),
        ("confirmed_large_change", "confirmed"),
        ("created_at", "created_at"),
    ]
    .iter()
    .map(|(column, name)| format!("pr.{column} AS {prefix}{name}"))
    .collect::<Vec<_>>()
    .join(", ")
}

fn decimal_col(row: &sea_orm::QueryResult, column: &str) -> Result<Option<Decimal>, AdminError> {
    let raw: Option<String> = sql::get(row, column)?;
    raw.map(|text| {
        Decimal::from_str(text.trim())
            .map_err(|e| AdminError::Internal(format!("bad numeric in {column}: {e}")))
    })
    .transpose()
}

impl PriceRow {
    /// Read a row selected with [`price_columns`]. `None` when the (outer
    /// joined) price is absent.
    pub(super) fn from_row(
        row: &sea_orm::QueryResult,
        prefix: &str,
    ) -> Result<Option<Self>, AdminError> {
        let name = |column: &str| format!("{prefix}{column}");
        let Some(id) = sql::get::<Option<String>>(row, &name("id"))? else {
            return Ok(None);
        };
        let uuid = |raw: String, what: &str| {
            Uuid::parse_str(&raw)
                .map_err(|e| AdminError::Internal(format!("bad uuid in {what}: {e}")))
        };
        let required = |column: &str| -> Result<Decimal, AdminError> {
            decimal_col(row, &name(column))?
                .ok_or_else(|| AdminError::Internal(format!("{column} is missing on a price row")))
        };
        let currency: Option<String> = sql::get(row, &name("cost_currency"))?;
        let cost = match currency {
            Some(currency) => Some(Cost {
                currency,
                input: decimal_col(row, &name("cost_input"))?,
                output: decimal_col(row, &name("cost_output"))?,
                cached_input: decimal_col(row, &name("cost_cached"))?,
            }),
            None => None,
        };
        Ok(Some(PriceRow {
            id: uuid(id, "price id")?,
            model_ref: uuid(sql::get(row, &name("model_ref"))?, "model_ref")?,
            provider_code: sql::get(row, &name("provider_code"))?,
            model_id: sql::get(row, &name("model_id"))?,
            rates: PriceRates {
                input: required("input")?,
                output: required("output")?,
                cached_input: decimal_col(row, &name("cached"))?,
            },
            cost,
            effective_at: sql::get(row, &name("effective_at"))?,
            reason: sql::get(row, &name("reason"))?,
            set_by: sql::get(row, &name("set_by"))?,
            confirmed_large_change: sql::get(row, &name("confirmed"))?,
            created_at: sql::get(row, &name("created_at"))?,
        }))
    }

    /// Wire shape of one price.
    pub fn json(&self) -> JsonValue {
        json!({
            "id": self.id.to_string(),
            "model_ref": self.model_ref.to_string(),
            "provider_code": self.provider_code,
            "model_id": self.model_id,
            "input_credits_per_1k": decimal_text(self.rates.input),
            "output_credits_per_1k": decimal_text(self.rates.output),
            "cached_input_credits_per_1k": self.rates.cached_input.map(decimal_text),
            "cost": self.cost.as_ref().map(|cost| json!({
                "currency": cost.currency,
                "input_per_1k": cost.input.map(decimal_text),
                "output_per_1k": cost.output.map(decimal_text),
                "cached_input_per_1k": cost.cached_input.map(decimal_text),
            })),
            "effective_at": crate::render::format_utc_isoformat(self.effective_at),
            "reason": self.reason,
            "set_by": self.set_by,
            "confirmed_large_change": self.confirmed_large_change,
            "created_at": crate::render::format_utc_isoformat(self.created_at),
        })
    }
}

/// The model a price belongs to, with its provider's rates.
struct Priced {
    id: Uuid,
    provider_id: Uuid,
    provider_code: String,
    model_id: String,
    provider_rates: Rates,
}

impl Priced {
    fn json(&self) -> JsonValue {
        json!({
            "id": self.id.to_string(),
            "provider_id": self.provider_id.to_string(),
            "provider_code": self.provider_code,
            "model_id": self.model_id,
        })
    }
}

async fn priced_model<C: ConnectionTrait>(
    conn: &C,
    id: Uuid,
    lock: bool,
) -> Result<Priced, AdminError> {
    // Locking the model row makes two price changes for one model take turns,
    // so each is judged against the other's result.
    let suffix = if lock { " FOR UPDATE OF m" } else { "" };
    let row = conn
        .query_one(sql::stmt(
            format!(
                "SELECT m.provider_id::text AS provider_id, m.model_id, p.code AS provider_code, \
                 p.input_credits_per_1k::text AS input_rate, \
                 p.output_credits_per_1k::text AS output_rate, \
                 p.credit_multiplier::text AS multiplier \
                 FROM global_catalog.ai_models m \
                 JOIN global_catalog.ai_providers p ON p.id = m.provider_id \
                 WHERE m.id = $1::uuid{suffix}"
            ),
            vec![Value::from(id.to_string())],
        ))
        .await?
        .ok_or_else(|| AdminError::not_found("AI model not found"))?;
    Ok(Priced {
        id,
        provider_id: sql::uuid_col(&row, "provider_id")?,
        provider_code: sql::get(&row, "provider_code")?,
        model_id: sql::get(&row, "model_id")?,
        provider_rates: Rates {
            input_per_1k: decimal_col(&row, "input_rate")?,
            output_per_1k: decimal_col(&row, "output_rate")?,
            multiplier: decimal_col(&row, "multiplier")?.unwrap_or(Decimal::ONE),
        },
    })
}

async fn history<C: ConnectionTrait>(conn: &C, model: Uuid) -> Result<Vec<PriceRow>, AdminError> {
    let rows = conn
        .query_all(sql::stmt(
            format!(
                "SELECT {} FROM global_catalog.ai_model_prices pr \
                 WHERE pr.model_ref = $1::uuid \
                 ORDER BY pr.effective_at DESC, pr.created_at DESC, pr.id DESC",
                price_columns("")
            ),
            vec![Value::from(model.to_string())],
        ))
        .await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in &rows {
        if let Some(price) = PriceRow::from_row(row, "")? {
            out.push(price);
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Input
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostBody {
    currency: String,
    #[serde(default)]
    input_per_1k: Option<String>,
    #[serde(default)]
    output_per_1k: Option<String>,
    #[serde(default)]
    cached_input_per_1k: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetPrice {
    /// Credits per 1,000 input tokens, a decimal string greater than 0.
    input_credits_per_1k: String,
    /// Credits per 1,000 output tokens, a decimal string greater than 0.
    output_credits_per_1k: String,
    /// Credits per 1,000 cached input tokens; omitted, they cost the input rate.
    #[serde(default)]
    cached_input_credits_per_1k: Option<String>,
    /// What the model costs the platform, for margin reports.
    #[serde(default)]
    cost: Option<CostBody>,
    /// RFC 3339; omitted, the price takes effect now.
    #[serde(default)]
    effective_at: Option<String>,
    reason: String,
    /// Apply a change of more than 50% in a rate.
    #[serde(default)]
    confirm_large_change: bool,
}

/// A rate greater than zero. Zero and negative values get the named refusal;
/// anything else that is not a plain decimal is `INVALID`.
fn positive_rate(field: &'static str, raw: &str) -> Result<Decimal, AdminError> {
    let not_positive = || refusal_error(Refusal::NotPositive(field));
    if raw.trim().starts_with('-') {
        return Err(not_positive());
    }
    let value = metering::parse_rate(field, raw).map_err(AdminError::invalid)?;
    if value <= Decimal::ZERO {
        return Err(not_positive());
    }
    Ok(value)
}

fn blank_as_none(raw: Option<&str>) -> Option<&str> {
    raw.map(str::trim).filter(|value| !value.is_empty())
}

fn parse_cost(body: Option<&CostBody>) -> Result<Option<Cost>, AdminError> {
    let Some(body) = body else {
        return Ok(None);
    };
    let currency = body.currency.trim().to_string();
    if !validate::valid_currency(&currency) {
        return Err(AdminError::invalid(
            "cost.currency must be three upper-case letters such as USD",
        ));
    }
    let side = |field: &str, raw: Option<&str>| -> Result<Option<Decimal>, AdminError> {
        blank_as_none(raw)
            .map(|text| metering::parse_cost(field, text).map_err(AdminError::invalid))
            .transpose()
    };
    let cost = Cost {
        currency,
        input: side("cost.input_per_1k", body.input_per_1k.as_deref())?,
        output: side("cost.output_per_1k", body.output_per_1k.as_deref())?,
        cached_input: side(
            "cost.cached_input_per_1k",
            body.cached_input_per_1k.as_deref(),
        )?,
    };
    if cost.input.is_none() && cost.output.is_none() && cost.cached_input.is_none() {
        return Err(AdminError::invalid("cost needs at least one amount"));
    }
    Ok(Some(cost))
}

fn parse_instant(field: &str, raw: &str) -> Result<DateTime<Utc>, AdminError> {
    DateTime::parse_from_rfc3339(raw.trim())
        .map(|at| at.with_timezone(&Utc))
        .map_err(|_| {
            AdminError::invalid(format!(
                "{field} must be an RFC 3339 time such as 2027-01-01T00:00:00Z"
            ))
        })
}

fn parse_request(body: &SetPrice) -> Result<PriceRequest, AdminError> {
    let rates = PriceRates {
        input: positive_rate(RATE_INPUT, &body.input_credits_per_1k)?,
        output: positive_rate(RATE_OUTPUT, &body.output_credits_per_1k)?,
        cached_input: blank_as_none(body.cached_input_credits_per_1k.as_deref())
            .map(|raw| positive_rate(RATE_CACHED, raw))
            .transpose()?,
    };
    Ok(PriceRequest {
        rates,
        cost: parse_cost(body.cost.as_ref())?,
        effective_at: blank_as_none(body.effective_at.as_deref())
            .map(|raw| parse_instant("effective_at", raw))
            .transpose()?,
        reason: validate::require_reason(&body.reason)?,
        confirm_large_change: body.confirm_large_change,
    })
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

/// `POST /ai/models/{id}/prices`
pub async fn set(
    State(state): State<AppState>,
    admin: AdminPrincipal,
    Path(id): Path<String>,
    AdminJson(body): AdminJson<SetPrice>,
) -> Result<(StatusCode, Json<JsonValue>), AdminError> {
    let registry = registry(&state)?;
    let model_ref = sql::parse_uuid(&id, "model id")?;
    let request = parse_request(&body)?;

    let tx = registry.catalog.begin().await?;
    let model = priced_model(&tx, model_ref, true).await?;
    let rows = history(&tx, model_ref).await?;
    let accepted =
        decide(&rows, &model.provider_rates, &request, Utc::now()).map_err(refusal_error)?;

    let price_id = Uuid::new_v4();
    let text = |value: Option<Decimal>| value.map(|v| v.to_string());
    let cost = request.cost.as_ref();
    // `GREATEST(.., NOW())`: the row never takes effect before the database
    // wrote it, whatever this process's clock says.
    tx.execute(sql::stmt(
        "INSERT INTO global_catalog.ai_model_prices \
         (id, model_ref, provider_code, model_id, input_credits_per_1k, \
          output_credits_per_1k, cached_input_credits_per_1k, cost_currency, \
          cost_input_per_1k, cost_output_per_1k, cost_cached_input_per_1k, effective_at, \
          reason, set_by, confirmed_large_change) \
         VALUES ($1::uuid, $2::uuid, $3, $4, $5::numeric, $6::numeric, $7::numeric, $8, \
                 $9::numeric, $10::numeric, $11::numeric, \
                 GREATEST($12::timestamptz, NOW()), $13, $14, $15)",
        vec![
            Value::from(price_id.to_string()),
            Value::from(model_ref.to_string()),
            Value::from(model.provider_code.clone()),
            Value::from(model.model_id.clone()),
            Value::from(request.rates.input.to_string()),
            Value::from(request.rates.output.to_string()),
            Value::from(text(request.rates.cached_input)),
            Value::from(cost.map(|c| c.currency.clone())),
            Value::from(text(cost.and_then(|c| c.input))),
            Value::from(text(cost.and_then(|c| c.output))),
            Value::from(text(cost.and_then(|c| c.cached_input))),
            Value::from(sql::ts_param(accepted.effective_at)),
            Value::from(request.reason.clone()),
            Value::from(admin.subject.clone()),
            Value::from(accepted.confirmed_large_change),
        ],
    ))
    .await?;
    let stored = tx
        .query_one(sql::stmt(
            format!(
                "SELECT {} FROM global_catalog.ai_model_prices pr WHERE pr.id = $1::uuid",
                price_columns("")
            ),
            vec![Value::from(price_id.to_string())],
        ))
        .await?
        .map(|row| PriceRow::from_row(&row, ""))
        .transpose()?
        .flatten()
        .ok_or_else(|| AdminError::Internal("the price row was not written".to_string()))?;
    audit::record(
        &tx,
        &admin,
        "ai_model.price_set",
        "ai_model",
        &model_ref.to_string(),
        json!({
            "price_id": price_id.to_string(),
            "provider_code": model.provider_code,
            "model_id": model.model_id,
            "input_credits_per_1k": decimal_text(stored.rates.input),
            "output_credits_per_1k": decimal_text(stored.rates.output),
            "cached_input_credits_per_1k": stored.rates.cached_input.map(decimal_text),
            "cost_currency": stored.cost.as_ref().map(|c| c.currency.clone()),
            "effective_at": crate::render::format_utc_isoformat(stored.effective_at),
            "reason": stored.reason,
            "confirmed_large_change": stored.confirmed_large_change,
        }),
    )
    .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(stored.json())))
}

/// `GET /ai/models/{id}/price?at=`: the price in force and what a call is
/// charged with.
pub async fn current(
    State(state): State<AppState>,
    _admin: AdminPrincipal,
    Path(id): Path<String>,
    AdminQuery(query): AdminQuery,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let model_ref = sql::parse_uuid(&id, "model id")?;
    let at = match query.get("at") {
        Some(raw) => parse_instant("at", raw)?,
        None => Utc::now(),
    };
    let model = priced_model(&registry.catalog, model_ref, false).await?;
    let rows = history(&registry.catalog, model_ref).await?;
    let price = in_force(&rows, at);
    let provider = &model.provider_rates;
    let (source, effective) = match price {
        Some(row) => (
            "model",
            json!({
                "input_credits_per_1k": decimal_text(row.rates.input),
                "output_credits_per_1k": decimal_text(row.rates.output),
                "cached_input_credits_per_1k": row.rates.cached_input.map(decimal_text),
                "credit_multiplier": "1",
            }),
        ),
        None if provider.priced() => (
            "provider",
            json!({
                "input_credits_per_1k": provider.input_per_1k.map(decimal_text),
                "output_credits_per_1k": provider.output_per_1k.map(decimal_text),
                "cached_input_credits_per_1k": null,
                "credit_multiplier": decimal_text(provider.multiplier),
            }),
        ),
        None => ("none", JsonValue::Null),
    };
    // Rows that take effect later, soonest first.
    let mut scheduled: Vec<&PriceRow> = rows.iter().filter(|row| row.effective_at > at).collect();
    scheduled.sort_by_key(|row| (row.effective_at, row.created_at, row.id));
    Ok(Json(json!({
        "model": model.json(),
        "at": crate::render::format_utc_isoformat(at),
        "source": source,
        "price": price.map(PriceRow::json),
        "effective": effective,
        "scheduled": scheduled.iter().map(|row| row.json()).collect::<Vec<_>>(),
    })))
}

/// `GET /ai/models/{id}/prices?limit=&cursor=`: every price ever set for the
/// model, the last written first.
pub async fn list(
    State(state): State<AppState>,
    _admin: AdminPrincipal,
    Path(id): Path<String>,
    AdminQuery(query): AdminQuery,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let model_ref = sql::parse_uuid(&id, "model id")?;
    let page = page::parse_page(query.get("limit"), query.get("cursor"))?;
    priced_model(&registry.catalog, model_ref, false).await?;
    let mut builder = SqlBuilder::new(format!(
        "SELECT {} FROM global_catalog.ai_model_prices pr",
        price_columns("")
    ));
    let p = builder.bind(model_ref.to_string());
    builder.cond(format!("pr.model_ref = {p}::uuid"));
    builder.after("pr.created_at", "pr.id", page.after.as_ref());
    let rows = registry
        .catalog
        .query_all(builder.finish(&format!(
            "ORDER BY pr.created_at DESC, pr.id DESC LIMIT {}",
            page.limit + 1
        )))
        .await?;
    let mut keyed = Vec::with_capacity(rows.len());
    for row in &rows {
        if let Some(price) = PriceRow::from_row(row, "")? {
            keyed.push(Keyed {
                at: price.created_at,
                id: price.id,
                json: price.json(),
            });
        }
    }
    let (items, next) = page::finish(keyed, page.limit);
    Ok(Json(page::envelope(items, next)))
}

#[cfg(test)]
mod tests;
