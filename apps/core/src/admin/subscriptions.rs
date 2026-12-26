//! Tenant subscriptions — commercial state only; no payment is processed.
//!
//! A tenant has at most one live (non-`CANCELED`) subscription, enforced by the
//! partial unique index `ux_tenant_subscriptions_live`. There is no billing
//! scheduler: `cancel_at_period_end` is recorded but nothing flips the status
//! when the period elapses.

use axum::{
    extract::{Path, State},
    Json,
};
use chrono::{DateTime, Months, Utc};
use sea_orm::{ConnectionTrait, TransactionTrait, Value};
use serde::Deserialize;
use serde_json::{json, Value as JsonValue};
use uuid::Uuid;

use super::{
    audit,
    auth::AdminPrincipal,
    error::AdminError,
    page::{self, Keyed},
    reason::{self, noted},
    registry, sql,
    sql::SqlBuilder,
    AdminJson, AdminQuery,
};
use crate::AppState;

const SUB_SELECT: &str = "SELECT s.id::text AS id, s.tenant_id::text AS tenant_id, \
     t.name AS tenant_name, s.plan_id::text AS plan_id, p.code AS plan_code, p.name AS plan_name, \
     s.price_id::text AS price_id, pp.currency::text AS currency, \
     pp.billing_interval AS billing_interval, pp.amount::text AS amount, s.status AS status, \
     s.trial_ends_at AS trial_ends_at, s.current_period_start AS current_period_start, \
     s.current_period_end AS current_period_end, s.cancel_at_period_end AS cancel_at_period_end, \
     s.canceled_at AS canceled_at, s.created_at AS created_at, s.updated_at AS updated_at \
     FROM global_catalog.tenant_subscriptions s \
     JOIN global_catalog.tenants t ON t.id = s.tenant_id \
     JOIN global_catalog.plans p ON p.id = s.plan_id \
     JOIN global_catalog.plan_prices pp ON pp.id = s.price_id";

const STATUSES: [&str; 4] = ["TRIALING", "ACTIVE", "PAST_DUE", "CANCELED"];

fn map_row(row: &sea_orm::QueryResult) -> Result<(DateTime<Utc>, Uuid, JsonValue), AdminError> {
    let id = sql::uuid_col(row, "id")?;
    let created: DateTime<Utc> = sql::get(row, "created_at")?;
    Ok((
        created,
        id,
        json!({
            "id": id.to_string(),
            "tenant_id": sql::get::<String>(row, "tenant_id")?,
            "tenant_name": sql::get::<String>(row, "tenant_name")?,
            "plan_id": sql::get::<String>(row, "plan_id")?,
            "plan_code": sql::get::<String>(row, "plan_code")?,
            "plan_name": sql::get::<String>(row, "plan_name")?,
            "price_id": sql::get::<String>(row, "price_id")?,
            "currency": sql::get::<String>(row, "currency")?,
            "interval": sql::get::<String>(row, "billing_interval")?,
            "amount": sql::money(row, "amount")?,
            "status": sql::get::<String>(row, "status")?,
            "trial_ends_at": sql::opt_ts(row, "trial_ends_at")?,
            "current_period_start": sql::ts(row, "current_period_start")?,
            "current_period_end": sql::ts(row, "current_period_end")?,
            "cancel_at_period_end": sql::get::<bool>(row, "cancel_at_period_end")?,
            "canceled_at": sql::opt_ts(row, "canceled_at")?,
            "created_at": crate::render::format_utc_isoformat(created),
            "updated_at": sql::ts(row, "updated_at")?,
        }),
    ))
}

pub async fn load_by_id<C: ConnectionTrait>(
    conn: &C,
    subscription_id: Uuid,
) -> Result<JsonValue, AdminError> {
    let mut builder = SqlBuilder::new(SUB_SELECT);
    let p = builder.bind(subscription_id.to_string());
    builder.cond(format!("s.id = {p}::uuid"));
    let row = conn
        .query_one(builder.finish("LIMIT 1"))
        .await?
        .ok_or_else(|| AdminError::not_found("subscription not found"))?;
    Ok(map_row(&row)?.2)
}

/// The tenant's live (non-canceled) subscription, if any.
pub async fn live_for_tenant<C: ConnectionTrait>(
    conn: &C,
    tenant_id: Uuid,
) -> Result<Option<JsonValue>, AdminError> {
    let mut builder = SqlBuilder::new(SUB_SELECT);
    let p = builder.bind(tenant_id.to_string());
    builder.cond(format!("s.tenant_id = {p}::uuid"));
    builder.cond("s.status <> 'CANCELED'");
    let row = conn.query_one(builder.finish("LIMIT 1")).await?;
    row.map(|row| map_row(&row).map(|mapped| mapped.2))
        .transpose()
}

/// `GET /subscriptions?status=&tenant_id=&limit=&cursor=`
pub async fn list(
    State(state): State<AppState>,
    _admin: AdminPrincipal,
    AdminQuery(query): AdminQuery,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let page = page::parse_page(query.get("limit"), query.get("cursor"))?;
    let mut builder = SqlBuilder::new(SUB_SELECT);
    if let Some(status) = query.get("status") {
        let status = status.to_ascii_uppercase();
        if !STATUSES.contains(&status.as_str()) {
            return Err(AdminError::invalid(
                "status must be TRIALING, ACTIVE, PAST_DUE or CANCELED",
            ));
        }
        let p = builder.bind(status);
        builder.cond(format!("s.status = {p}"));
    }
    if let Some(tenant) = query.get("tenant_id") {
        let tenant_id = sql::parse_uuid(tenant, "tenant_id")?;
        let p = builder.bind(tenant_id.to_string());
        builder.cond(format!("s.tenant_id = {p}::uuid"));
    }
    builder.after("s.created_at", "s.id", page.after.as_ref());
    let statement = builder.finish(&format!(
        "ORDER BY s.created_at DESC, s.id DESC LIMIT {}",
        page.limit + 1
    ));
    let rows = registry.catalog.query_all(statement).await?;
    let mut keyed = Vec::with_capacity(rows.len());
    for row in &rows {
        let (at, id, json) = map_row(row)?;
        keyed.push(Keyed { at, id, json });
    }
    let (items, next) = page::finish(keyed, page.limit);
    Ok(Json(page::envelope(items, next)))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PutSubscription {
    plan_id: String,
    price_id: String,
    status: String,
    #[serde(default)]
    trial_ends_at: Option<String>,
    /// Why, for the audit log.
    #[serde(default)]
    reason: Option<String>,
}

/// Statuses a PUT may assign (cancellation has its own endpoint).
pub fn validate_put_status(status: &str) -> Result<&'static str, AdminError> {
    match status {
        "TRIALING" => Ok("TRIALING"),
        "ACTIVE" => Ok("ACTIVE"),
        "PAST_DUE" => Ok("PAST_DUE"),
        _ => Err(AdminError::invalid(
            "status must be TRIALING, ACTIVE or PAST_DUE",
        )),
    }
}

/// End of a billing period that starts at `start`.
pub fn period_end(start: DateTime<Utc>, interval: &str) -> Result<DateTime<Utc>, AdminError> {
    let months = if interval == "YEAR" { 12 } else { 1 };
    start
        .checked_add_months(Months::new(months))
        .ok_or_else(|| AdminError::Internal("billing period overflow".to_string()))
}

fn parse_trial_end(
    status: &str,
    raw: Option<&str>,
    now: DateTime<Utc>,
) -> Result<Option<DateTime<Utc>>, AdminError> {
    let Some(raw) = raw.map(str::trim).filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    if status != "TRIALING" {
        return Err(AdminError::invalid(
            "trial_ends_at is only valid when status is TRIALING",
        ));
    }
    let parsed = DateTime::parse_from_rfc3339(raw)
        .map_err(|_| AdminError::invalid("trial_ends_at must be an RFC 3339 timestamp"))?
        .with_timezone(&Utc);
    if parsed <= now {
        return Err(AdminError::invalid("trial_ends_at must be in the future"));
    }
    Ok(Some(parsed))
}

/// `PUT /tenants/{id}/subscription` — create or replace the live subscription.
pub async fn put_for_tenant(
    State(state): State<AppState>,
    admin: AdminPrincipal,
    Path(id): Path<String>,
    AdminJson(body): AdminJson<PutSubscription>,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let tenant_id = sql::parse_uuid(&id, "tenant id")?;
    let plan_id = sql::parse_uuid(&body.plan_id, "plan_id")?;
    let price_id = sql::parse_uuid(&body.price_id, "price_id")?;
    let status = validate_put_status(body.status.trim())?;
    let reason = reason::clean(body.reason.as_deref())?;
    let now = Utc::now();
    let trial_ends_at = parse_trial_end(status, body.trial_ends_at.as_deref(), now)?;

    let tx = registry.catalog.begin().await?;
    // Serialise concurrent writers for this tenant.
    tx.query_one(sql::stmt(
        "SELECT id FROM global_catalog.tenants WHERE id = $1::uuid FOR UPDATE",
        vec![Value::from(tenant_id.to_string())],
    ))
    .await?
    .ok_or_else(|| AdminError::not_found("tenant not found"))?;

    let price = tx
        .query_one(sql::stmt(
            "SELECT pp.plan_id::text AS plan_id, pp.status AS price_status, \
             pp.billing_interval AS billing_interval, p.status AS plan_status \
             FROM global_catalog.plan_prices pp \
             JOIN global_catalog.plans p ON p.id = pp.plan_id WHERE pp.id = $1::uuid",
            vec![Value::from(price_id.to_string())],
        ))
        .await?
        .ok_or_else(|| AdminError::not_found("price not found"))?;
    let price_plan: String = sql::get(&price, "plan_id")?;
    if price_plan != plan_id.to_string() {
        return Err(AdminError::invalid(
            "price does not belong to the given plan",
        ));
    }
    let price_status: String = sql::get(&price, "price_status")?;
    let plan_status: String = sql::get(&price, "plan_status")?;
    if plan_status != "ACTIVE" || price_status != "ACTIVE" {
        return Err(AdminError::conflict(
            "plan and price must both be ACTIVE to subscribe a tenant",
        ));
    }
    let interval: String = sql::get(&price, "billing_interval")?;

    let live = tx
        .query_one(sql::stmt(
            "SELECT id::text AS id, price_id::text AS price_id, plan_id::text AS plan_id, \
             status FROM global_catalog.tenant_subscriptions \
             WHERE tenant_id = $1::uuid AND status <> 'CANCELED' FOR UPDATE",
            vec![Value::from(tenant_id.to_string())],
        ))
        .await?;
    let trial_param = trial_ends_at.map(sql::ts_param);
    let replaced = live.is_some();
    let (subscription_id, previous) = match live {
        Some(existing) => {
            let existing_id = sql::uuid_col(&existing, "id")?;
            let previous_price: String = sql::get(&existing, "price_id")?;
            let previous_plan: String = sql::get(&existing, "plan_id")?;
            let previous_status: String = sql::get(&existing, "status")?;
            let price_changed = previous_price != price_id.to_string();
            let start = now;
            // A price change starts a fresh period; otherwise the period
            // window is left untouched.
            let (period_sql, mut values) = if price_changed {
                (
                    "current_period_start = $7::timestamptz, current_period_end = $8::timestamptz, ",
                    vec![
                        Value::from(sql::ts_param(start)),
                        Value::from(sql::ts_param(period_end(start, &interval)?)),
                    ],
                )
            } else {
                ("", Vec::new())
            };
            let mut all = vec![
                Value::from(existing_id.to_string()),
                Value::from(plan_id.to_string()),
                Value::from(price_id.to_string()),
                Value::from(status.to_string()),
                Value::from(trial_param.clone()),
                Value::from(sql::ts_param(now)),
            ];
            all.append(&mut values);
            tx.execute(sql::stmt(
                format!(
                    "UPDATE global_catalog.tenant_subscriptions SET plan_id = $2::uuid, \
                     price_id = $3::uuid, status = $4, trial_ends_at = $5::timestamptz, \
                     {period_sql}cancel_at_period_end = FALSE, canceled_at = NULL, \
                     updated_at = $6::timestamptz WHERE id = $1::uuid"
                ),
                all,
            ))
            .await?;
            (
                existing_id,
                Some(json!({
                    "plan_id": previous_plan,
                    "price_id": previous_price,
                    "status": previous_status,
                })),
            )
        }
        None => {
            let new_id = Uuid::new_v4();
            tx.execute(sql::stmt(
                "INSERT INTO global_catalog.tenant_subscriptions \
                 (id, tenant_id, plan_id, price_id, status, trial_ends_at, \
                  current_period_start, current_period_end, created_at, updated_at) \
                 VALUES ($1::uuid, $2::uuid, $3::uuid, $4::uuid, $5, $6::timestamptz, \
                         $7::timestamptz, $8::timestamptz, $7::timestamptz, $7::timestamptz)",
                vec![
                    Value::from(new_id.to_string()),
                    Value::from(tenant_id.to_string()),
                    Value::from(plan_id.to_string()),
                    Value::from(price_id.to_string()),
                    Value::from(status.to_string()),
                    Value::from(trial_param.clone()),
                    Value::from(sql::ts_param(now)),
                    Value::from(sql::ts_param(period_end(now, &interval)?)),
                ],
            ))
            .await?;
            (new_id, None)
        }
    };
    audit::record(
        &tx,
        &admin,
        "subscription.set",
        "tenant",
        &tenant_id.to_string(),
        noted(
            json!({
                "subscription_id": subscription_id.to_string(),
                "plan_id": plan_id.to_string(),
                "price_id": price_id.to_string(),
                "status": status,
                "trial_ends_at": trial_param,
                "replaced": replaced,
                "previous": previous,
            }),
            &reason,
        ),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(load_by_id(&registry.catalog, subscription_id).await?))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CancelBody {
    at_period_end: bool,
    /// Why, for the audit log.
    #[serde(default)]
    reason: Option<String>,
}

/// `POST /tenants/{id}/subscription/cancel`
pub async fn cancel_for_tenant(
    State(state): State<AppState>,
    admin: AdminPrincipal,
    Path(id): Path<String>,
    AdminJson(body): AdminJson<CancelBody>,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let tenant_id = sql::parse_uuid(&id, "tenant id")?;
    let reason = reason::clean(body.reason.as_deref())?;
    let tx = registry.catalog.begin().await?;
    let live = tx
        .query_one(sql::stmt(
            "SELECT id::text AS id, status FROM global_catalog.tenant_subscriptions \
             WHERE tenant_id = $1::uuid AND status <> 'CANCELED' FOR UPDATE",
            vec![Value::from(tenant_id.to_string())],
        ))
        .await?
        .ok_or_else(|| AdminError::not_found("tenant has no live subscription"))?;
    let subscription_id = sql::uuid_col(&live, "id")?;
    let previous_status: String = sql::get(&live, "status")?;
    let update = if body.at_period_end {
        "UPDATE global_catalog.tenant_subscriptions SET cancel_at_period_end = TRUE, \
         updated_at = NOW() WHERE id = $1::uuid"
    } else {
        "UPDATE global_catalog.tenant_subscriptions SET status = 'CANCELED', \
         cancel_at_period_end = FALSE, canceled_at = NOW(), updated_at = NOW() \
         WHERE id = $1::uuid"
    };
    tx.execute(sql::stmt(
        update,
        vec![Value::from(subscription_id.to_string())],
    ))
    .await?;
    audit::record(
        &tx,
        &admin,
        "subscription.cancel",
        "tenant",
        &tenant_id.to_string(),
        noted(
            json!({
                "subscription_id": subscription_id.to_string(),
                "at_period_end": body.at_period_end,
                "previous_status": previous_status,
            }),
            &reason,
        ),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(load_by_id(&registry.catalog, subscription_id).await?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn put_status_excludes_canceled() {
        assert!(validate_put_status("TRIALING").is_ok());
        assert!(validate_put_status("ACTIVE").is_ok());
        assert!(validate_put_status("PAST_DUE").is_ok());
        assert!(validate_put_status("CANCELED").is_err());
        assert!(validate_put_status("active").is_err());
    }

    #[test]
    fn period_end_adds_one_month_or_one_year() {
        let start = Utc.with_ymd_and_hms(2026, 1, 31, 10, 0, 0).unwrap();
        assert_eq!(
            period_end(start, "MONTH").unwrap(),
            Utc.with_ymd_and_hms(2026, 2, 28, 10, 0, 0).unwrap()
        );
        assert_eq!(
            period_end(start, "YEAR").unwrap(),
            Utc.with_ymd_and_hms(2027, 1, 31, 10, 0, 0).unwrap()
        );
    }

    #[test]
    fn trial_end_rules() {
        let now = Utc.with_ymd_and_hms(2026, 11, 14, 0, 0, 0).unwrap();
        assert_eq!(parse_trial_end("TRIALING", None, now).unwrap(), None);
        assert_eq!(parse_trial_end("ACTIVE", Some("  "), now).unwrap(), None);
        assert!(parse_trial_end("ACTIVE", Some("2027-01-01T00:00:00Z"), now).is_err());
        assert!(parse_trial_end("TRIALING", Some("2026-11-01T00:00:00Z"), now).is_err());
        assert!(parse_trial_end("TRIALING", Some("tomorrow"), now).is_err());
        assert!(
            parse_trial_end("TRIALING", Some("2026-12-01T00:00:00+05:30"), now)
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn cancel_body_requires_the_flag() {
        assert!(serde_json::from_str::<CancelBody>(r#"{"at_period_end":true}"#).is_ok());
        assert!(serde_json::from_str::<CancelBody>(r#"{}"#).is_err());
    }
}
