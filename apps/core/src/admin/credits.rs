//! AI credits in the admin console: one user's balance and ledger, signed
//! grants and adjustments, and the platform-wide usage rollup.
//!
//! * `GET  /users/{id}/credits?limit=&cursor=` — the same body as the user's
//!   `GET /api/v1/copilot/credits`, for that user.
//! * `POST /users/{id}/credits` `{"amount":"50.0","memo":"..."}` — a signed
//!   grant (positive) or adjustment (negative), audit-logged in the same
//!   transaction; answers with the new balance.
//! * `GET  /ai-usage?from=&to=&user_id=&model_id=&limit=` — per day and model:
//!   runs, tokens and credits, from the ledger.
//!
//! Amounts are exact decimal strings (see [`crate::copilot::metering`]).

use axum::{
    extract::{Path, State},
    Json,
};
use chrono::{DateTime, Duration, NaiveDate, Utc};
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, TransactionTrait, Value};
use serde::Deserialize;
use serde_json::{json, Value as JsonValue};
use std::str::FromStr;
use uuid::Uuid;

use super::{
    audit, auth::AdminPrincipal, error::AdminError, registry, sql, sql::SqlBuilder, validate,
    AdminJson, AdminQuery,
};
use crate::{
    copilot::metering::{self, MeteringError},
    AppState,
};

const DEFAULT_USAGE_LIMIT: i64 = 100;
const MAX_USAGE_LIMIT: i64 = 500;
const DEFAULT_USAGE_DAYS: i64 = 30;

fn map_error(error: MeteringError) -> AdminError {
    match error {
        MeteringError::Invalid(message) => AdminError::Invalid(message),
        MeteringError::Db(error) => AdminError::from(error),
        MeteringError::Internal(message) => AdminError::Internal(message),
    }
}

/// `?limit=` for the ledger page: absent reads as the metering default.
fn parse_limit(raw: Option<&str>) -> Result<Option<i64>, AdminError> {
    match raw {
        None => Ok(None),
        Some(text) => match text.parse::<i64>() {
            Ok(n) if n >= 1 => Ok(Some(n)),
            _ => Err(AdminError::invalid("limit must be a positive integer")),
        },
    }
}

async fn require_user<C: ConnectionTrait>(conn: &C, user_id: Uuid) -> Result<(), AdminError> {
    let row = conn
        .query_one(sql::stmt(
            "SELECT 1 AS one FROM global_catalog.users WHERE id = $1::uuid",
            vec![Value::from(user_id.to_string())],
        ))
        .await?;
    match row {
        Some(_) => Ok(()),
        None => Err(AdminError::not_found("user not found")),
    }
}

/// `GET /users/{id}/credits`
pub async fn user_credits(
    State(state): State<AppState>,
    _admin: AdminPrincipal,
    Path(id): Path<String>,
    AdminQuery(query): AdminQuery,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let user_id = sql::parse_uuid(&id, "user id")?;
    require_user(&registry.catalog, user_id).await?;
    let limit = parse_limit(query.get("limit"))?;
    let view = metering::credits_view(registry, user_id, limit, query.get("cursor"))
        .await
        .map_err(map_error)?;
    Ok(Json(view))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdjustBody {
    /// Signed decimal string: positive grants credits, negative removes them.
    pub amount: String,
    #[serde(default)]
    pub memo: Option<String>,
}

/// The validated parts of an adjustment request.
pub fn parse_adjust(body: &AdjustBody) -> Result<(Decimal, Option<String>), AdminError> {
    let amount = metering::parse_adjustment(&body.amount).map_err(AdminError::invalid)?;
    let memo = match body.memo.as_deref() {
        None => None,
        Some(raw) => {
            let cleaned = validate::clean_text("memo", raw, 500, true)?;
            if cleaned.is_empty() {
                None
            } else {
                Some(cleaned)
            }
        }
    };
    Ok((amount, memo))
}

/// `POST /users/{id}/credits`
pub async fn adjust_user_credits(
    State(state): State<AppState>,
    admin: AdminPrincipal,
    Path(id): Path<String>,
    AdminJson(body): AdminJson<AdjustBody>,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let user_id = sql::parse_uuid(&id, "user id")?;
    let (amount, memo) = parse_adjust(&body)?;
    require_user(&registry.catalog, user_id).await?;
    metering::ensure_account(registry, user_id)
        .await
        .map_err(map_error)?;
    let tx = registry.catalog.begin().await?;
    let entry = metering::grant_in(&tx, user_id, amount, memo.as_deref(), &admin.subject)
        .await
        .map_err(map_error)?;
    audit::record(
        &tx,
        &admin,
        if amount > Decimal::ZERO {
            "ai_credits.grant"
        } else {
            "ai_credits.adjust"
        },
        "user",
        &user_id.to_string(),
        json!({
            "amount": metering::format_credits(&amount),
            "memo": memo,
            "balance_after": metering::format_credits(&entry.balance_after),
        }),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({
        "balance": metering::format_credits(&entry.balance_after),
        "unit": metering::UNIT,
        "entry": entry.json(),
    })))
}

/// A range bound: RFC 3339, or a plain `YYYY-MM-DD` date. A date-only `to` is
/// inclusive of that whole day (the bound becomes the start of the next day);
/// `to` is otherwise exclusive.
pub fn parse_bound(raw: &str, is_end: bool) -> Result<DateTime<Utc>, String> {
    let text = raw.trim();
    if let Ok(at) = DateTime::parse_from_rfc3339(text) {
        return Ok(at.with_timezone(&Utc));
    }
    let date = NaiveDate::parse_from_str(text, "%Y-%m-%d")
        .map_err(|_| "must be an RFC 3339 time or a YYYY-MM-DD date".to_string())?;
    let start = date
        .and_hms_opt(0, 0, 0)
        .ok_or_else(|| "must be a valid date".to_string())?
        .and_utc();
    Ok(if is_end {
        start + Duration::days(1)
    } else {
        start
    })
}

/// Rows of the rollup: at most [`MAX_USAGE_LIMIT`], default
/// [`DEFAULT_USAGE_LIMIT`].
pub fn parse_usage_limit(raw: Option<&str>) -> Result<i64, AdminError> {
    match raw {
        None => Ok(DEFAULT_USAGE_LIMIT),
        Some(text) => match text.parse::<i64>() {
            Ok(n) if n >= 1 => Ok(n.min(MAX_USAGE_LIMIT)),
            _ => Err(AdminError::invalid("limit must be a positive integer")),
        },
    }
}

struct UsageFilter {
    from: DateTime<Utc>,
    to: Option<DateTime<Utc>>,
    user_id: Option<Uuid>,
    model_id: Option<String>,
}

const USAGE_BASE: &str = "FROM global_catalog.ai_credit_ledger l";

fn apply_filter(builder: &mut SqlBuilder, filter: &UsageFilter) {
    // Debits and the late-usage adjustments of a run; grants and admin
    // adjustments are not usage.
    builder.cond("(l.entry_kind = 'DEBIT' OR (l.entry_kind = 'ADJUST' AND l.run_id IS NOT NULL))");
    let p = builder.bind(sql::ts_param(filter.from));
    builder.cond(format!("l.created_at >= {p}::timestamptz"));
    if let Some(to) = filter.to {
        let p = builder.bind(sql::ts_param(to));
        builder.cond(format!("l.created_at < {p}::timestamptz"));
    }
    if let Some(user_id) = filter.user_id {
        let p = builder.bind(user_id.to_string());
        builder.cond(format!("l.user_id = {p}::uuid"));
    }
    if let Some(model_id) = &filter.model_id {
        let p = builder.bind(model_id.clone());
        builder.cond(format!("l.model_id = {p}"));
    }
}

fn credits_text(row: &sea_orm::QueryResult, column: &str) -> Result<String, AdminError> {
    let raw: String = sql::get(row, column)?;
    let value = Decimal::from_str(raw.trim())
        .map_err(|e| AdminError::Internal(format!("bad numeric in {column}: {e}")))?;
    Ok(metering::format_credits(&value))
}

/// `GET /ai-usage?from=&to=&user_id=&model_id=&limit=` — usage per day, provider
/// and model (newest day first), with the totals of the same filter. `from`
/// defaults to 30 days ago.
pub async fn ai_usage(
    State(state): State<AppState>,
    _admin: AdminPrincipal,
    AdminQuery(query): AdminQuery,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let from = match query.get("from") {
        Some(raw) => {
            parse_bound(raw, false).map_err(|why| AdminError::invalid(format!("from {why}")))?
        }
        None => Utc::now() - Duration::days(DEFAULT_USAGE_DAYS),
    };
    let to = match query.get("to") {
        Some(raw) => {
            Some(parse_bound(raw, true).map_err(|why| AdminError::invalid(format!("to {why}")))?)
        }
        None => None,
    };
    if let Some(to) = to {
        if to <= from {
            return Err(AdminError::invalid("to must be after from"));
        }
    }
    let user_id = match query.get("user_id") {
        Some(raw) => Some(sql::parse_uuid(raw, "user_id")?),
        None => None,
    };
    let model_id = match query.get("model_id") {
        Some(raw) => Some(validate::clean_text("model_id", raw, 127, false)?),
        None => None,
    };
    let limit = parse_usage_limit(query.get("limit"))?;
    let filter = UsageFilter {
        from,
        to,
        user_id,
        model_id,
    };

    let mut builder = SqlBuilder::new(format!(
        "SELECT to_char(l.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD') AS day, \
         l.provider_id AS provider_id, l.model_id AS model_id, \
         (COUNT(*) FILTER (WHERE l.entry_kind = 'DEBIT'))::bigint AS runs, \
         COALESCE(SUM(l.prompt_tokens), 0)::bigint AS prompt_tokens, \
         COALESCE(SUM(l.completion_tokens), 0)::bigint AS completion_tokens, \
         COALESCE(SUM(-l.amount), 0)::text AS credits {USAGE_BASE}"
    ));
    apply_filter(&mut builder, &filter);
    let rows = registry
        .catalog
        .query_all(builder.finish(&format!(
            "GROUP BY 1, 2, 3 ORDER BY day DESC, SUM(-l.amount) DESC, l.model_id ASC LIMIT {limit}"
        )))
        .await?;
    let mut items = Vec::with_capacity(rows.len());
    for row in &rows {
        items.push(json!({
            "day": sql::get::<String>(row, "day")?,
            "provider_id": sql::get::<Option<String>>(row, "provider_id")?,
            "model_id": sql::get::<Option<String>>(row, "model_id")?,
            "runs": sql::get::<i64>(row, "runs")?,
            "prompt_tokens": sql::get::<i64>(row, "prompt_tokens")?,
            "completion_tokens": sql::get::<i64>(row, "completion_tokens")?,
            "credits": credits_text(row, "credits")?,
        }));
    }

    let mut totals = SqlBuilder::new(format!(
        "SELECT (COUNT(*) FILTER (WHERE l.entry_kind = 'DEBIT'))::bigint AS runs, \
         COALESCE(SUM(l.prompt_tokens), 0)::bigint AS prompt_tokens, \
         COALESCE(SUM(l.completion_tokens), 0)::bigint AS completion_tokens, \
         COALESCE(SUM(-l.amount), 0)::text AS credits {USAGE_BASE}"
    ));
    apply_filter(&mut totals, &filter);
    let total_row = registry.catalog.query_one(totals.finish("")).await?;
    let totals = match total_row {
        Some(row) => json!({
            "runs": sql::get::<i64>(&row, "runs")?,
            "prompt_tokens": sql::get::<i64>(&row, "prompt_tokens")?,
            "completion_tokens": sql::get::<i64>(&row, "completion_tokens")?,
            "credits": credits_text(&row, "credits")?,
        }),
        None => json!({
            "runs": 0, "prompt_tokens": 0, "completion_tokens": 0,
            "credits": metering::format_credits(&Decimal::ZERO),
        }),
    };

    Ok(Json(json!({
        "from": crate::render::format_utc_isoformat(from),
        "to": to.map(crate::render::format_utc_isoformat),
        "items": items,
        "totals": totals,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(amount: &str, memo: Option<&str>) -> AdjustBody {
        AdjustBody {
            amount: amount.to_string(),
            memo: memo.map(str::to_string),
        }
    }

    #[test]
    fn adjustments_validate_amount_and_memo() {
        let (amount, memo) = parse_adjust(&body("50.0", Some("  goodwill  "))).unwrap();
        assert_eq!(amount, Decimal::from_str("50.0").unwrap());
        assert_eq!(memo.as_deref(), Some("goodwill"));
        let (amount, memo) = parse_adjust(&body("-2.5", Some("   "))).unwrap();
        assert_eq!(amount, Decimal::from_str("-2.5").unwrap());
        assert_eq!(memo, None);
        for bad in ["0", "", "abc", "1e3", "1.0000001"] {
            assert!(parse_adjust(&body(bad, None)).is_err(), "{bad:?}");
        }
        assert!(parse_adjust(&body("1", Some(&"x".repeat(501)))).is_err());
        assert!(parse_adjust(&body("1", Some("bad\u{0007}memo"))).is_err());
    }

    #[test]
    fn bodies_reject_unknown_fields_and_json_numbers() {
        assert!(serde_json::from_str::<AdjustBody>(r#"{"amount":"5","extra":1}"#).is_err());
        assert!(serde_json::from_str::<AdjustBody>(r#"{"amount":5}"#).is_err());
        assert!(serde_json::from_str::<AdjustBody>(r#"{"amount":"5","memo":null}"#).is_ok());
    }

    #[test]
    fn range_bounds_accept_times_and_dates() {
        let start = parse_bound("2026-12-01", false).unwrap();
        assert_eq!(start.to_rfc3339(), "2026-12-01T00:00:00+00:00");
        // A date-only end covers that whole day.
        let end = parse_bound("2026-12-01", true).unwrap();
        assert_eq!(end.to_rfc3339(), "2026-12-02T00:00:00+00:00");
        // A full time is taken as given, in either direction.
        let at = parse_bound("2026-12-01T10:30:00+05:30", true).unwrap();
        assert_eq!(at.to_rfc3339(), "2026-12-01T05:00:00+00:00");
        for bad in ["", "yesterday", "2026-13-01", "12/01/2026"] {
            assert!(parse_bound(bad, false).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn usage_limits_default_and_clamp() {
        assert_eq!(parse_usage_limit(None).unwrap(), 100);
        assert_eq!(parse_usage_limit(Some("7")).unwrap(), 7);
        assert_eq!(parse_usage_limit(Some("9999")).unwrap(), 500);
        for bad in ["0", "-1", "abc", "1.5"] {
            assert!(parse_usage_limit(Some(bad)).is_err(), "{bad:?}");
        }
        assert_eq!(parse_limit(None).unwrap(), None);
        assert_eq!(parse_limit(Some("20")).unwrap(), Some(20));
        assert!(parse_limit(Some("0")).is_err());
    }

    #[test]
    fn the_usage_filter_binds_every_value() {
        let filter = UsageFilter {
            from: DateTime::<Utc>::from_timestamp_micros(1_700_000_000_000_000).unwrap(),
            to: Some(DateTime::<Utc>::from_timestamp_micros(1_700_086_400_000_000).unwrap()),
            user_id: Some(Uuid::nil()),
            model_id: Some("gpt-4o".to_string()),
        };
        let mut builder = SqlBuilder::new("SELECT 1 FROM global_catalog.ai_credit_ledger l");
        apply_filter(&mut builder, &filter);
        let statement = builder.finish("");
        assert!(statement.sql.contains("l.created_at >= $1::timestamptz"));
        assert!(statement.sql.contains("l.created_at < $2::timestamptz"));
        assert!(statement.sql.contains("l.user_id = $3::uuid"));
        assert!(statement.sql.contains("l.model_id = $4"));
        assert!(!statement.sql.contains("gpt-4o"));
        assert_eq!(statement.values.as_ref().map(|v| v.0.len()), Some(4));
    }
}
