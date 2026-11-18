//! `GET /metrics/overview` — platform KPIs computed on demand.
//!
//! There are no platform usage tables: everything derives from
//! `global_catalog` (tenants, users, subscriptions, prices). AI usage is
//! best-effort: it reads `ai_runs` inside up to [`AI_TENANT_CAP`] ACTIVE tenant
//! schemas through the normal tenant routing and skips any tenant that errors
//! or times out.

use std::collections::{BTreeMap, HashMap};
use std::time::Duration;

use axum::{extract::State, Json};
use chrono::{DateTime, Duration as ChronoDuration, NaiveDate, NaiveTime, Utc};
use futures::StreamExt;
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DbBackend, Statement, Value};
use serde_json::{json, Value as JsonValue};

use super::{
    auth::AdminPrincipal, error::AdminError, registry, sql, tenants::DERIVED_STATUS, AdminQuery,
};
use crate::{
    auth::TenantContext,
    db::{self, DbRegistry},
    errors::PersistenceError,
    render, AppState,
};

pub const AI_TENANT_CAP: i64 = 200;
const AI_CONCURRENCY: usize = 4;
const AI_TENANT_TIMEOUT: Duration = Duration::from_secs(5);
const DEFAULT_DAYS: i64 = 30;

/// `days` query parameter: 1..=365, default 30.
pub fn parse_days(raw: Option<&str>) -> Result<i64, AdminError> {
    let Some(raw) = raw else {
        return Ok(DEFAULT_DAYS);
    };
    let days: i64 = raw
        .parse()
        .map_err(|_| AdminError::invalid("days must be an integer between 1 and 365"))?;
    if !(1..=365).contains(&days) {
        return Err(AdminError::invalid(
            "days must be an integer between 1 and 365",
        ));
    }
    Ok(days)
}

/// First instant (UTC midnight) of a `days`-day window that ends today.
pub fn window_start(today: NaiveDate, days: i64) -> DateTime<Utc> {
    (today - ChronoDuration::days(days - 1))
        .and_time(NaiveTime::MIN)
        .and_utc()
}

/// One entry per calendar day in the window, oldest first, zero-filled.
pub fn zero_fill(days: i64, today: NaiveDate, counts: &HashMap<String, i64>) -> Vec<JsonValue> {
    (0..days)
        .map(|offset| {
            let date = (today - ChronoDuration::days(days - 1 - offset))
                .format("%Y-%m-%d")
                .to_string();
            let count = counts.get(&date).copied().unwrap_or(0);
            json!({ "date": date, "count": count })
        })
        .collect()
}

/// Monthly recurring revenue per currency from `(currency, interval, total)`
/// rows of ACTIVE + PAST_DUE subscriptions. Yearly totals are summed first and
/// divided by 12 once, so the only rounding is the final 4-dp rendering.
pub fn mrr_by_currency(rows: &[(String, String, Decimal)]) -> BTreeMap<String, Decimal> {
    let mut monthly: BTreeMap<String, Decimal> = BTreeMap::new();
    let mut yearly: BTreeMap<String, Decimal> = BTreeMap::new();
    for (currency, interval, total) in rows {
        let bucket = if interval == "YEAR" {
            &mut yearly
        } else {
            &mut monthly
        };
        *bucket.entry(currency.clone()).or_insert(Decimal::ZERO) += *total;
    }
    let mut out: BTreeMap<String, Decimal> = BTreeMap::new();
    for (currency, total) in monthly {
        *out.entry(currency).or_insert(Decimal::ZERO) += total;
    }
    for (currency, total) in yearly {
        *out.entry(currency).or_insert(Decimal::ZERO) += total / Decimal::from(12);
    }
    out
}

/// Fold per-tenant `(model_id, runs, tokens)` rows into totals per model,
/// ordered by runs (then model id) descending.
pub fn merge_usage(parts: &[Vec<(String, i64, i64)>]) -> Vec<(String, i64, i64)> {
    let mut by_model: BTreeMap<String, (i64, i64)> = BTreeMap::new();
    for part in parts {
        for (model, runs, tokens) in part {
            let entry = by_model.entry(model.clone()).or_insert((0, 0));
            entry.0 += runs;
            entry.1 += tokens;
        }
    }
    let mut merged: Vec<(String, i64, i64)> = by_model
        .into_iter()
        .map(|(model, (runs, tokens))| (model, runs, tokens))
        .collect();
    merged.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    merged
}

async fn tenant_usage(
    registry: &DbRegistry,
    tenant_id: String,
    since: String,
) -> Option<Vec<(String, i64, i64)>> {
    let ctx = TenantContext {
        user_id: "platform-admin".to_string(),
        tenant_id,
        schema_name: String::new(),
        scopes: Vec::new(),
    };
    let target = db::routing::resolve_target(registry, &ctx).await.ok()?;
    let work = db::with_tenant_connection::<Vec<(String, i64, i64)>, PersistenceError, _>(
        registry,
        target,
        move |tx| {
            Box::pin(async move {
                let rows = tx
                    .query_all(Statement::from_sql_and_values(
                        DbBackend::Postgres,
                        "SELECT COALESCE(model_id, 'unknown') AS model_id, \
                         COUNT(*)::bigint AS runs, \
                         COALESCE(SUM(tokens_used), 0)::bigint AS tokens \
                         FROM ai_runs WHERE started_at >= $1::timestamptz GROUP BY 1",
                        [Value::from(since)],
                    ))
                    .await
                    .map_err(db::routing::db_err)?;
                let mut out = Vec::with_capacity(rows.len());
                for row in rows {
                    out.push((
                        row.try_get::<String>("", "model_id")
                            .map_err(db::routing::db_err)?,
                        row.try_get::<i64>("", "runs")
                            .map_err(db::routing::db_err)?,
                        row.try_get::<i64>("", "tokens")
                            .map_err(db::routing::db_err)?,
                    ));
                }
                Ok(out)
            })
        },
    );
    tokio::time::timeout(AI_TENANT_TIMEOUT, work)
        .await
        .ok()?
        .ok()
}

struct AiUsage {
    runs: i64,
    tokens: i64,
    by_model: Vec<(String, i64, i64)>,
    sampled: i64,
    skipped: i64,
    capped: bool,
}

async fn ai_usage(registry: &DbRegistry, since: DateTime<Utc>) -> AiUsage {
    let empty = AiUsage {
        runs: 0,
        tokens: 0,
        by_model: Vec::new(),
        sampled: 0,
        skipped: 0,
        capped: false,
    };
    let Ok(rows) = registry
        .catalog
        .query_all(sql::stmt(
            format!(
                "SELECT id::text AS id FROM global_catalog.tenants \
                 WHERE status = 'ACTIVE' ORDER BY created_at DESC, id DESC LIMIT {}",
                AI_TENANT_CAP + 1
            ),
            vec![],
        ))
        .await
    else {
        return empty;
    };
    let mut ids: Vec<String> = rows
        .iter()
        .filter_map(|row| row.try_get::<String>("", "id").ok())
        .collect();
    let capped = i64::try_from(ids.len()).unwrap_or(i64::MAX) > AI_TENANT_CAP;
    ids.truncate(usize::try_from(AI_TENANT_CAP).unwrap_or(200));
    let since_param = sql::ts_param(since);
    let results: Vec<Option<Vec<(String, i64, i64)>>> = futures::stream::iter(ids)
        .map(|id| tenant_usage(registry, id, since_param.clone()))
        .buffer_unordered(AI_CONCURRENCY)
        .collect()
        .await;
    let parts: Vec<Vec<(String, i64, i64)>> = results.iter().flatten().cloned().collect();
    let sampled = i64::try_from(parts.len()).unwrap_or(i64::MAX);
    let skipped = i64::try_from(results.len()).unwrap_or(i64::MAX) - sampled;
    let by_model = merge_usage(&parts);
    AiUsage {
        runs: by_model.iter().map(|m| m.1).sum(),
        tokens: by_model.iter().map(|m| m.2).sum(),
        by_model,
        sampled,
        skipped,
        capped,
    }
}

/// `GET /metrics/overview?days=30`
pub async fn overview(
    State(state): State<AppState>,
    _admin: AdminPrincipal,
    AdminQuery(query): AdminQuery,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let days = parse_days(query.get("days"))?;
    let today = Utc::now().date_naive();
    let since = window_start(today, days);
    let since_param = sql::ts_param(since);
    let catalog = &registry.catalog;

    let tenants = catalog
        .query_one(sql::stmt(
            format!(
                "SELECT COUNT(*)::bigint AS total, \
                 COUNT(*) FILTER (WHERE {DERIVED_STATUS} = 'ACTIVE')::bigint AS active, \
                 COUNT(*) FILTER (WHERE e.status::text = 'SUSPENDED')::bigint AS suspended, \
                 COUNT(*) FILTER (WHERE t.created_at >= $1::timestamptz)::bigint AS new_in_range \
                 FROM global_catalog.tenants t \
                 LEFT JOIN global_catalog.legal_entity_directory e ON e.tenant_id = t.id"
            ),
            vec![Value::from(since_param.clone())],
        ))
        .await?
        .ok_or_else(|| AdminError::Internal("tenant counts returned no row".to_string()))?;
    let users = catalog
        .query_one(sql::stmt(
            "SELECT COUNT(*)::bigint AS total, \
             COUNT(*) FILTER (WHERE is_active)::bigint AS active, \
             COUNT(*) FILTER (WHERE created_at >= $1::timestamptz)::bigint AS new_in_range \
             FROM global_catalog.users",
            vec![Value::from(since_param.clone())],
        ))
        .await?
        .ok_or_else(|| AdminError::Internal("user counts returned no row".to_string()))?;

    let sub_rows = catalog
        .query_all(sql::stmt(
            "SELECT status, COUNT(*)::bigint AS n FROM global_catalog.tenant_subscriptions \
             GROUP BY status",
            vec![],
        ))
        .await?;
    let mut sub_counts: HashMap<String, i64> = HashMap::new();
    for row in &sub_rows {
        sub_counts.insert(sql::get(row, "status")?, sql::get(row, "n")?);
    }
    let sub_count = |status: &str| sub_counts.get(status).copied().unwrap_or(0);

    let mrr_rows = catalog
        .query_all(sql::stmt(
            "SELECT pp.currency::text AS currency, pp.billing_interval AS billing_interval, \
             SUM(pp.amount)::text AS total \
             FROM global_catalog.tenant_subscriptions s \
             JOIN global_catalog.plan_prices pp ON pp.id = s.price_id \
             WHERE s.status IN ('ACTIVE', 'PAST_DUE') \
             GROUP BY pp.currency, pp.billing_interval",
            vec![],
        ))
        .await?;
    let mut mrr_inputs = Vec::with_capacity(mrr_rows.len());
    for row in &mrr_rows {
        let total_text: String = sql::get(row, "total")?;
        let total = total_text
            .parse::<Decimal>()
            .map_err(|e| AdminError::Internal(format!("bad MRR total: {e}")))?;
        mrr_inputs.push((
            sql::get::<String>(row, "currency")?,
            sql::get::<String>(row, "billing_interval")?,
            total,
        ));
    }
    let mrr: Vec<JsonValue> = mrr_by_currency(&mrr_inputs)
        .into_iter()
        .map(|(currency, amount)| json!({ "currency": currency, "amount": render::format_money(&amount) }))
        .collect();

    let tenant_signups =
        signup_series(catalog, "global_catalog.tenants", since, days, today).await?;
    let user_signups = signup_series(catalog, "global_catalog.users", since, days, today).await?;
    let ai = ai_usage(registry, since).await;

    Ok(Json(json!({
        "range_days": days,
        "tenants": {
            "total": sql::get::<i64>(&tenants, "total")?,
            "active": sql::get::<i64>(&tenants, "active")?,
            "suspended": sql::get::<i64>(&tenants, "suspended")?,
            "new_in_range": sql::get::<i64>(&tenants, "new_in_range")?,
        },
        "users": {
            "total": sql::get::<i64>(&users, "total")?,
            "active": sql::get::<i64>(&users, "active")?,
            "new_in_range": sql::get::<i64>(&users, "new_in_range")?,
        },
        "subscriptions": {
            "trialing": sub_count("TRIALING"),
            "active": sub_count("ACTIVE"),
            "past_due": sub_count("PAST_DUE"),
            "canceled": sub_count("CANCELED"),
        },
        "mrr": mrr,
        "ai": {
            "runs": ai.runs,
            "tokens": ai.tokens,
            "by_model": ai.by_model.iter()
                .map(|(model, runs, tokens)| json!({ "model_id": model, "runs": runs, "tokens": tokens }))
                .collect::<Vec<_>>(),
            "sampled_tenants": ai.sampled,
            "skipped_tenants": ai.skipped,
            "capped": ai.capped,
        },
        "series": {
            "tenant_signups": tenant_signups,
            "user_signups": user_signups,
        },
    })))
}

/// `table` is one of this module's two constant table names (never user input).
async fn signup_series<C: ConnectionTrait>(
    conn: &C,
    table: &'static str,
    since: DateTime<Utc>,
    days: i64,
    today: NaiveDate,
) -> Result<Vec<JsonValue>, AdminError> {
    let rows = conn
        .query_all(sql::stmt(
            format!(
                "SELECT to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD') AS day, \
                 COUNT(*)::bigint AS n FROM {table} \
                 WHERE created_at >= $1::timestamptz GROUP BY 1"
            ),
            vec![Value::from(sql::ts_param(since))],
        ))
        .await?;
    let mut counts = HashMap::new();
    for row in &rows {
        counts.insert(sql::get::<String>(row, "day")?, sql::get::<i64>(row, "n")?);
    }
    Ok(zero_fill(days, today, &counts))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    fn dec(s: &str) -> Decimal {
        Decimal::from_str(s).unwrap()
    }

    fn row(currency: &str, interval: &str, total: &str) -> (String, String, Decimal) {
        (currency.to_string(), interval.to_string(), dec(total))
    }

    #[test]
    fn days_parameter_bounds() {
        assert_eq!(parse_days(None).unwrap(), 30);
        assert_eq!(parse_days(Some("1")).unwrap(), 1);
        assert_eq!(parse_days(Some("365")).unwrap(), 365);
        for bad in ["0", "366", "-1", "abc", "1.5"] {
            assert!(parse_days(Some(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn mrr_normalises_yearly_to_monthly_per_currency() {
        let rows = vec![
            row("INR", "MONTH", "499.0000"),
            row("INR", "YEAR", "6000.0000"),
            row("USD", "YEAR", "120.0000"),
            row("USD", "MONTH", "10.5000"),
        ];
        let out = mrr_by_currency(&rows);
        assert_eq!(render::format_money(&out["INR"]), "999.0000");
        assert_eq!(render::format_money(&out["USD"]), "20.5000");
        assert_eq!(out.len(), 2);
    }

    #[test]
    fn mrr_divides_once_so_thirds_round_only_at_the_end() {
        // 3 x 100.00/yr = 300.00/yr = 25.00/mo; dividing each first would
        // accumulate 8.3333 x 3 = 24.9999.
        let rows = vec![row("INR", "YEAR", "300.0000")];
        let out = mrr_by_currency(&rows);
        assert_eq!(render::format_money(&out["INR"]), "25.0000");
        let odd = mrr_by_currency(&[row("EUR", "YEAR", "100.0000")]);
        assert_eq!(render::format_money(&odd["EUR"]), "8.3333");
    }

    #[test]
    fn mrr_is_empty_without_billable_subscriptions() {
        assert!(mrr_by_currency(&[]).is_empty());
    }

    #[test]
    fn series_is_zero_filled_ordered_and_inclusive_of_today() {
        let today = NaiveDate::from_ymd_opt(2026, 11, 14).unwrap();
        let counts = HashMap::from([
            ("2026-11-14".to_string(), 3),
            ("2026-11-12".to_string(), 1),
            ("2026-01-01".to_string(), 99),
        ]);
        let series = zero_fill(4, today, &counts);
        let dates: Vec<&str> = series.iter().map(|p| p["date"].as_str().unwrap()).collect();
        assert_eq!(
            dates,
            ["2026-11-11", "2026-11-12", "2026-11-13", "2026-11-14"]
        );
        let values: Vec<i64> = series
            .iter()
            .map(|p| p["count"].as_i64().unwrap())
            .collect();
        assert_eq!(values, [0, 1, 0, 3]);
        assert_eq!(zero_fill(1, today, &HashMap::new()).len(), 1);
    }

    #[test]
    fn window_starts_at_utc_midnight_of_the_first_day() {
        let today = NaiveDate::from_ymd_opt(2026, 11, 14).unwrap();
        assert_eq!(
            window_start(today, 30).to_rfc3339(),
            "2026-10-16T00:00:00+00:00"
        );
        assert_eq!(
            window_start(today, 1).to_rfc3339(),
            "2026-11-14T00:00:00+00:00"
        );
    }

    #[test]
    fn usage_merge_sums_per_model_and_sorts_by_runs() {
        let parts = vec![
            vec![("gpt-a".to_string(), 2, 100), ("gpt-b".to_string(), 5, 10)],
            vec![("gpt-a".to_string(), 4, 50)],
        ];
        let merged = merge_usage(&parts);
        assert_eq!(
            merged,
            vec![("gpt-a".to_string(), 6, 150), ("gpt-b".to_string(), 5, 10)]
        );
        assert!(merge_usage(&[]).is_empty());
    }
}
