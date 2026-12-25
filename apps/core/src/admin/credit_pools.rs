//! Firm credit pools: the shared balance an accounting firm's people draw on
//! for client work (who pays is `copilot::metering::payer_for`).
//!
//! A firm has a pool from the first time an operator funds it or sets its
//! limits; until then its people's client work is charged to them, as before.
//! Usage is reported per client workspace, never with anything from its books.

use axum::{
    extract::{Path, State},
    Json,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, TransactionTrait, Value};
use serde::Deserialize;
use serde_json::{json, Value as JsonValue};
use std::str::FromStr;
use uuid::Uuid;

use super::{
    audit,
    auth::AdminPrincipal,
    credits::{claim_key, clean_key, keep_key, map_error},
    error::AdminError,
    page::{self, Keyed},
    registry,
    sql::{self, SqlBuilder},
    validate, AdminJson, AdminQuery,
};
use crate::{
    copilot::metering::{self, LedgerEntry},
    AppState,
};

fn credits_of(row: &sea_orm::QueryResult, column: &str) -> Result<Option<String>, AdminError> {
    sql::get::<Option<String>>(row, column)?
        .map(|raw| {
            Decimal::from_str(raw.trim())
                .map(|value| metering::format_credits(&value))
                .map_err(|e| AdminError::Internal(format!("bad numeric in {column}: {e}")))
        })
        .transpose()
}

/// Pools with their firm. `$2` is the month's start (the use subquery's bind).
fn pool_select() -> String {
    format!(
        "SELECT p.firm_id::text AS firm_id, f.name AS firm_name, p.balance::text AS balance, \
         p.monthly_limit::text AS monthly_limit, p.low_balance_at::text AS low_balance_at, \
         p.created_at, p.updated_at, {} AS used \
         FROM global_catalog.firm_credit_pools p \
         JOIN global_catalog.firms f ON f.id = p.firm_id",
        metering::POOL_USED
    )
}

fn month_param() -> Value {
    Value::from(sql::ts_param(metering::month_start(Utc::now())))
}

fn pool_json(row: &sea_orm::QueryResult) -> Result<JsonValue, AdminError> {
    Ok(json!({
        "firm_id": sql::get::<String>(row, "firm_id")?,
        "firm_name": sql::get::<String>(row, "firm_name")?,
        "balance": credits_of(row, "balance")?,
        "monthly_limit": credits_of(row, "monthly_limit")?,
        "used_this_month": credits_of(row, "used")?,
        "low_balance_at": credits_of(row, "low_balance_at")?,
        "updated_at": sql::ts(row, "updated_at")?,
    }))
}

async fn load<C: ConnectionTrait>(conn: &C, firm: Uuid) -> Result<Option<JsonValue>, AdminError> {
    conn.query_one(sql::stmt(
        format!("{} WHERE p.firm_id = $1::uuid", pool_select()),
        vec![Value::from(firm.to_string()), month_param()],
    ))
    .await?
    .map(|row| pool_json(&row))
    .transpose()
}

async fn firm_name<C: ConnectionTrait>(conn: &C, firm: Uuid) -> Result<String, AdminError> {
    let row = conn
        .query_one(sql::stmt(
            "SELECT name FROM global_catalog.firms WHERE id = $1::uuid",
            vec![Value::from(firm.to_string())],
        ))
        .await?
        .ok_or_else(|| AdminError::not_found("firm not found"))?;
    sql::get(&row, "name")
}

/// The pool, or what a firm without one looks like: an empty one with
/// `updated_at` null.
async fn view<C: ConnectionTrait>(conn: &C, firm: Uuid) -> Result<JsonValue, AdminError> {
    let name = firm_name(conn, firm).await?;
    let zero = metering::format_credits(&Decimal::ZERO);
    Ok(load(conn, firm).await?.unwrap_or_else(|| {
        json!({
            "firm_id": firm.to_string(),
            "firm_name": name,
            "balance": zero,
            "monthly_limit": null,
            "used_this_month": zero,
            "low_balance_at": null,
            "updated_at": null,
        })
    }))
}

/// Open the firm's pool if it has none.
async fn ensure_pool<C: ConnectionTrait>(conn: &C, firm: Uuid) -> Result<(), AdminError> {
    conn.execute(sql::stmt(
        "INSERT INTO global_catalog.firm_credit_pools (firm_id) VALUES ($1::uuid) \
         ON CONFLICT (firm_id) DO NOTHING",
        vec![Value::from(firm.to_string())],
    ))
    .await?;
    Ok(())
}

fn entry_json(entry: &LedgerEntry) -> JsonValue {
    let mut json = entry.json();
    json["user_id"] = json!(entry.user_id.map(|id| id.to_string()));
    json["tenant_id"] = json!(entry.tenant_id.map(|id| id.to_string()));
    json
}

/// `GET /credit-pools?search=&limit=&cursor=`: every pool, the newest first.
pub async fn list(
    State(state): State<AppState>,
    _admin: AdminPrincipal,
    AdminQuery(query): AdminQuery,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let page = page::parse_page(query.get("limit"), query.get("cursor"))?;
    let mut builder = SqlBuilder::new(pool_select());
    // The use subquery names the month as `$2`, so `$1` is bound first.
    let any = builder.bind(true);
    builder.bind(month_param());
    builder.cond(any);
    if let Some(search) = query.get("search") {
        let p = builder.bind(sql::like_pattern(search));
        builder.cond(format!("(f.name ILIKE {p} OR p.firm_id::text ILIKE {p})"));
    }
    builder.after("p.created_at", "p.firm_id", page.after.as_ref());
    let rows = registry
        .catalog
        .query_all(builder.finish(&format!(
            "ORDER BY p.created_at DESC, p.firm_id DESC LIMIT {}",
            page.limit + 1
        )))
        .await?;
    let mut keyed = Vec::with_capacity(rows.len());
    for row in &rows {
        keyed.push(Keyed {
            at: sql::get::<DateTime<Utc>>(row, "created_at")?,
            id: sql::uuid_col(row, "firm_id")?,
            json: pool_json(row)?,
        });
    }
    let (items, next) = page::finish(keyed, page.limit);
    Ok(Json(page::envelope(items, next)))
}

/// `GET /firms/{id}/credit-pool?limit=&cursor=`: the pool and its newest rows.
pub async fn detail(
    State(state): State<AppState>,
    _admin: AdminPrincipal,
    Path(id): Path<String>,
    AdminQuery(query): AdminQuery,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let firm = sql::parse_uuid(&id, "firm id")?;
    let page = page::parse_page(query.get("limit"), query.get("cursor"))?;
    let mut pool = view(&registry.catalog, firm).await?;
    let limit = query.get("limit").map(|_| page.limit);
    let (entries, next) = metering::pool_ledger(
        registry,
        firm,
        metering::clamp_ledger_limit(limit),
        page.after,
    )
    .await
    .map_err(map_error)?;
    pool["recent"] = json!(entries.iter().map(entry_json).collect::<Vec<_>>());
    pool["next_cursor"] = json!(next);
    Ok(Json(pool))
}

/// Where a page of usage ends: the last client's use and id.
fn usage_cursor(used: &str, tenant: &str) -> String {
    URL_SAFE_NO_PAD.encode(format!("{used}~{tenant}"))
}

fn parse_usage_cursor(raw: &str) -> Result<(Decimal, Uuid), AdminError> {
    URL_SAFE_NO_PAD
        .decode(raw)
        .ok()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .and_then(|text| {
            let (used, tenant) = text.split_once('~')?;
            Some((Decimal::from_str(used).ok()?, Uuid::parse_str(tenant).ok()?))
        })
        .ok_or_else(|| AdminError::invalid("malformed cursor"))
}

/// `GET /firms/{id}/credit-pool/usage?limit=&cursor=`: this month's use per
/// client workspace, the most used first. A client that has left the firm still
/// shows what it used.
pub async fn usage(
    State(state): State<AppState>,
    _admin: AdminPrincipal,
    Path(id): Path<String>,
    AdminQuery(query): AdminQuery,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let firm = sql::parse_uuid(&id, "firm id")?;
    let limit = page::parse_limit(query.get("limit"))?;
    let after = query.get("cursor").map(parse_usage_cursor).transpose()?;
    firm_name(&registry.catalog, firm).await?;
    let month = metering::month_start(Utc::now());
    let mut values = vec![
        Value::from(firm.to_string()),
        Value::from(sql::ts_param(month)),
    ];
    let mut having = "";
    if let Some((used, tenant)) = after {
        values.push(Value::from(used.to_string()));
        values.push(Value::from(tenant.to_string()));
        having = "HAVING (SUM(-l.amount), l.tenant_id) < ($3::numeric, $4::uuid) ";
    }
    // A pool only ever pays for work in a workspace, so every charge names one.
    let rows = registry
        .catalog
        .query_all(sql::stmt(
            format!(
                "SELECT l.tenant_id::text AS tenant_id, t.name AS tenant_name, \
                 SUM(-l.amount)::text AS used \
                 FROM global_catalog.ai_credit_ledger l \
                 LEFT JOIN global_catalog.tenants t ON t.id = l.tenant_id \
                 WHERE l.pool_firm_id = $1::uuid AND l.run_id IS NOT NULL \
                   AND l.tenant_id IS NOT NULL \
                   AND l.entry_kind IN ('DEBIT', 'ADJUST') AND l.created_at >= $2::timestamptz \
                 GROUP BY l.tenant_id, t.name {having}\
                 ORDER BY SUM(-l.amount) DESC, l.tenant_id DESC LIMIT {}",
                limit + 1
            ),
            values,
        ))
        .await?;
    let keep = usize::try_from(limit).unwrap_or(usize::MAX);
    let mut items = Vec::with_capacity(rows.len().min(keep));
    let mut last = None;
    for row in rows.iter().take(keep) {
        let tenant: String = sql::get(row, "tenant_id")?;
        last = Some(usage_cursor(&sql::get::<String>(row, "used")?, &tenant));
        items.push(json!({
            "tenant_id": tenant,
            "tenant_name": sql::get::<Option<String>>(row, "tenant_name")?,
            "used_this_month": credits_of(row, "used")?,
        }));
    }
    let next = last.filter(|_| rows.len() > keep);
    Ok(Json(page::envelope(items, next)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdjustBody {
    /// Signed decimal string: positive adds credits, negative removes them.
    amount: String,
    reason: String,
    idempotency_key: String,
}

/// `POST /firms/{id}/credit-pool/adjust`
pub async fn adjust(
    State(state): State<AppState>,
    admin: AdminPrincipal,
    Path(id): Path<String>,
    AdminJson(body): AdminJson<AdjustBody>,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let firm = sql::parse_uuid(&id, "firm id")?;
    let amount = metering::parse_adjustment(&body.amount).map_err(AdminError::invalid)?;
    let reason = validate::require_reason(&body.reason)?;
    let key = clean_key(Some(&body.idempotency_key))?
        .ok_or_else(|| AdminError::invalid("idempotency_key must not be empty"))?;
    let answer = |entry: &LedgerEntry, replayed: bool| {
        Json(json!({
            "entry": entry_json(entry),
            "balance": metering::format_credits(&entry.balance_after),
            "replayed": replayed,
        }))
    };
    let tx = registry.catalog.begin().await?;
    firm_name(&tx, firm).await?;
    if let Some(first) = claim_key(&tx, &key, "FIRM", firm, amount).await? {
        return Ok(answer(&first, true));
    }
    ensure_pool(&tx, firm).await?;
    let entry = metering::adjust_pool_in(&tx, firm, amount, &reason, &admin.subject)
        .await
        .map_err(map_error)?;
    keep_key(&tx, &key, "FIRM", firm, amount, &entry, &admin.subject).await?;
    audit::record(
        &tx,
        &admin,
        "credit_pool.adjust",
        "firm",
        &firm.to_string(),
        json!({
            "amount": metering::format_credits(&amount),
            "balance_after": metering::format_credits(&entry.balance_after),
            "reason": reason,
        }),
    )
    .await?;
    tx.commit().await?;
    Ok(answer(&entry, false))
}

/// Both limits are always sent: `null` means none.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LimitsBody {
    monthly_limit: JsonValue,
    low_balance_at: JsonValue,
    reason: String,
}

fn limit_of(field: &str, value: &JsonValue) -> Result<Option<Decimal>, AdminError> {
    match value {
        JsonValue::Null => Ok(None),
        JsonValue::String(raw) => metering::parse_credit_amount(field, raw)
            .map(Some)
            .map_err(AdminError::invalid),
        _ => Err(AdminError::invalid(format!(
            "{field} must be a decimal string such as \"500\", or null"
        ))),
    }
}

/// `PUT /firms/{id}/credit-pool/limits`
pub async fn put_limits(
    State(state): State<AppState>,
    admin: AdminPrincipal,
    Path(id): Path<String>,
    AdminJson(body): AdminJson<LimitsBody>,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let firm = sql::parse_uuid(&id, "firm id")?;
    let monthly_limit = limit_of("monthly_limit", &body.monthly_limit)?;
    let low_balance_at = limit_of("low_balance_at", &body.low_balance_at)?;
    let reason = validate::require_reason(&body.reason)?;
    let text = |value: Option<Decimal>| value.map(|v| v.to_string());
    let tx = registry.catalog.begin().await?;
    firm_name(&tx, firm).await?;
    ensure_pool(&tx, firm).await?;
    tx.execute(sql::stmt(
        "UPDATE global_catalog.firm_credit_pools SET monthly_limit = $2::numeric, \
         low_balance_at = $3::numeric, updated_at = NOW() WHERE firm_id = $1::uuid",
        vec![
            Value::from(firm.to_string()),
            Value::from(text(monthly_limit)),
            Value::from(text(low_balance_at)),
        ],
    ))
    .await?;
    audit::record(
        &tx,
        &admin,
        "credit_pool.limits",
        "firm",
        &firm.to_string(),
        json!({
            "monthly_limit": monthly_limit.map(|v| metering::format_credits(&v)),
            "low_balance_at": low_balance_at.map(|v| metering::format_credits(&v)),
            "reason": reason,
        }),
    )
    .await?;
    let pool = view(&tx, firm).await?;
    tx.commit().await?;
    Ok(Json(pool))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_usage_cursor_round_trips_and_rejects_garbage() {
        let tenant = Uuid::from_u128(7);
        let token = usage_cursor("12.500000", &tenant.to_string());
        assert_eq!(
            parse_usage_cursor(&token).unwrap(),
            (Decimal::new(125, 1), tenant)
        );
        let wrong = usage_cursor("x", "y");
        for bad in ["", "!!", "bm9wZQ", wrong.as_str()] {
            assert!(parse_usage_cursor(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn limits_are_decimal_strings_or_null_and_both_are_named() {
        assert_eq!(limit_of("monthly_limit", &JsonValue::Null).unwrap(), None);
        assert_eq!(
            limit_of("monthly_limit", &json!("500.5")).unwrap(),
            Some(Decimal::new(5005, 1))
        );
        for bad in [
            json!(500),
            json!("-1"),
            json!("1e3"),
            json!(""),
            json!(true),
        ] {
            assert!(limit_of("monthly_limit", &bad).is_err(), "{bad}");
        }
        let missing = r#"{"monthly_limit":null,"reason":"x"}"#;
        assert!(serde_json::from_str::<LimitsBody>(missing).is_err());
    }
}
