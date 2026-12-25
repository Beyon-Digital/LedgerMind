//! Subscription plans and their immutable prices.

use std::collections::HashMap;

use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use sea_orm::{ConnectionTrait, TransactionTrait, Value};
use serde::Deserialize;
use serde_json::{json, Value as JsonValue};
use uuid::Uuid;

use super::{
    audit,
    auth::AdminPrincipal,
    error::AdminError,
    reason::{self, noted, OptionalReason},
    registry, sql, validate, AdminJson, AdminQuery,
};
use crate::{render, AppState};

const PLAN_COLUMNS: &str =
    "id::text AS id, code, name, description, status, created_at, updated_at";
const PRICE_COLUMNS: &str =
    "id::text AS id, plan_id::text AS plan_id, currency::text AS currency, \
     billing_interval, amount::text AS amount, status, created_at";

fn price_json(row: &sea_orm::QueryResult) -> Result<JsonValue, AdminError> {
    Ok(json!({
        "id": sql::get::<String>(row, "id")?,
        "plan_id": sql::get::<String>(row, "plan_id")?,
        "currency": sql::get::<String>(row, "currency")?,
        "interval": sql::get::<String>(row, "billing_interval")?,
        "amount": sql::money(row, "amount")?,
        "status": sql::get::<String>(row, "status")?,
        "created_at": sql::ts(row, "created_at")?,
    }))
}

fn plan_json(row: &sea_orm::QueryResult, prices: Vec<JsonValue>) -> Result<JsonValue, AdminError> {
    Ok(json!({
        "id": sql::get::<String>(row, "id")?,
        "code": sql::get::<String>(row, "code")?,
        "name": sql::get::<String>(row, "name")?,
        "description": sql::get::<String>(row, "description")?,
        "status": sql::get::<String>(row, "status")?,
        "created_at": sql::ts(row, "created_at")?,
        "updated_at": sql::ts(row, "updated_at")?,
        "prices": prices,
    }))
}

/// One plan with its prices (all statuses; callers filter for the list view).
pub async fn load_plan<C: ConnectionTrait>(
    conn: &C,
    plan_id: Uuid,
) -> Result<JsonValue, AdminError> {
    let row = conn
        .query_one(sql::stmt(
            format!("SELECT {PLAN_COLUMNS} FROM global_catalog.plans WHERE id = $1::uuid"),
            vec![Value::from(plan_id.to_string())],
        ))
        .await?
        .ok_or_else(|| AdminError::not_found("plan not found"))?;
    let price_rows = conn
        .query_all(sql::stmt(
            format!(
                "SELECT {PRICE_COLUMNS} FROM global_catalog.plan_prices \
                 WHERE plan_id = $1::uuid ORDER BY created_at ASC, id ASC"
            ),
            vec![Value::from(plan_id.to_string())],
        ))
        .await?;
    let prices = price_rows
        .iter()
        .map(price_json)
        .collect::<Result<Vec<_>, _>>()?;
    plan_json(&row, prices)
}

async fn load_price<C: ConnectionTrait>(conn: &C, price_id: Uuid) -> Result<JsonValue, AdminError> {
    let row = conn
        .query_one(sql::stmt(
            format!("SELECT {PRICE_COLUMNS} FROM global_catalog.plan_prices WHERE id = $1::uuid"),
            vec![Value::from(price_id.to_string())],
        ))
        .await?
        .ok_or_else(|| AdminError::not_found("price not found"))?;
    price_json(&row)
}

/// `GET /plans?include_archived=false`
pub async fn list(
    State(state): State<AppState>,
    _admin: AdminPrincipal,
    AdminQuery(query): AdminQuery,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let include_archived = query.flag("include_archived")?.unwrap_or(false);
    let plan_filter = if include_archived {
        ""
    } else {
        " WHERE status = 'ACTIVE'"
    };
    let plan_rows = registry
        .catalog
        .query_all(sql::stmt(
            format!(
                "SELECT {PLAN_COLUMNS} FROM global_catalog.plans{plan_filter} \
                 ORDER BY created_at ASC, id ASC"
            ),
            vec![],
        ))
        .await?;
    let price_filter = if include_archived {
        ""
    } else {
        " WHERE status = 'ACTIVE'"
    };
    let price_rows = registry
        .catalog
        .query_all(sql::stmt(
            format!(
                "SELECT {PRICE_COLUMNS} FROM global_catalog.plan_prices{price_filter} \
                 ORDER BY created_at ASC, id ASC"
            ),
            vec![],
        ))
        .await?;
    let mut by_plan: HashMap<String, Vec<JsonValue>> = HashMap::new();
    for row in &price_rows {
        let plan_id: String = sql::get(row, "plan_id")?;
        by_plan.entry(plan_id).or_default().push(price_json(row)?);
    }
    let mut items = Vec::with_capacity(plan_rows.len());
    for row in &plan_rows {
        let id: String = sql::get(row, "id")?;
        items.push(plan_json(row, by_plan.remove(&id).unwrap_or_default())?);
    }
    Ok(Json(json!({ "items": items })))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreatePlan {
    code: String,
    name: String,
    #[serde(default)]
    description: String,
    /// Why, for the audit log.
    #[serde(default)]
    reason: Option<String>,
}

/// `POST /plans`
pub async fn create(
    State(state): State<AppState>,
    admin: AdminPrincipal,
    AdminJson(body): AdminJson<CreatePlan>,
) -> Result<(StatusCode, Json<JsonValue>), AdminError> {
    let registry = registry(&state)?;
    let reason = reason::clean(body.reason.as_deref())?;
    let code = validate::require_code(&body.code)?;
    let name = validate::clean_text("name", &body.name, 120, false)?;
    let description = validate::clean_text("description", &body.description, 2000, true)?;
    let plan_id = Uuid::new_v4();

    let tx = registry.catalog.begin().await?;
    let exists = tx
        .query_one(sql::stmt(
            "SELECT 1 AS one FROM global_catalog.plans WHERE code = $1",
            vec![Value::from(code.clone())],
        ))
        .await?;
    if exists.is_some() {
        return Err(AdminError::conflict("a plan with this code already exists"));
    }
    tx.execute(sql::stmt(
        "INSERT INTO global_catalog.plans (id, code, name, description) \
         VALUES ($1::uuid, $2, $3, $4)",
        vec![
            Value::from(plan_id.to_string()),
            Value::from(code.clone()),
            Value::from(name.clone()),
            Value::from(description),
        ],
    ))
    .await?;
    audit::record(
        &tx,
        &admin,
        "plan.create",
        "plan",
        &plan_id.to_string(),
        noted(json!({ "code": code, "name": name }), &reason),
    )
    .await?;
    tx.commit().await?;
    let plan = load_plan(&registry.catalog, plan_id).await?;
    Ok((StatusCode::CREATED, Json(plan)))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdatePlan {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    description: Option<String>,
    /// Why, for the audit log.
    #[serde(default)]
    reason: Option<String>,
}

/// `PATCH /plans/{id}` — `code` is immutable (unknown field → 422).
pub async fn update(
    State(state): State<AppState>,
    admin: AdminPrincipal,
    Path(id): Path<String>,
    AdminJson(body): AdminJson<UpdatePlan>,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let plan_id = sql::parse_uuid(&id, "plan id")?;
    let reason = reason::clean(body.reason.as_deref())?;
    if body.name.is_none() && body.description.is_none() {
        return Err(AdminError::invalid("provide name and/or description"));
    }
    let name = body
        .name
        .as_deref()
        .map(|v| validate::clean_text("name", v, 120, false))
        .transpose()?;
    let description = body
        .description
        .as_deref()
        .map(|v| validate::clean_text("description", v, 2000, true))
        .transpose()?;

    let tx = registry.catalog.begin().await?;
    let updated = tx
        .execute(sql::stmt(
            "UPDATE global_catalog.plans SET name = COALESCE($2, name), \
             description = COALESCE($3, description), updated_at = NOW() WHERE id = $1::uuid",
            vec![
                Value::from(plan_id.to_string()),
                Value::from(name.clone()),
                Value::from(description.clone()),
            ],
        ))
        .await?;
    if updated.rows_affected() == 0 {
        return Err(AdminError::not_found("plan not found"));
    }
    audit::record(
        &tx,
        &admin,
        "plan.update",
        "plan",
        &plan_id.to_string(),
        noted(json!({ "name": name, "description": description }), &reason),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(load_plan(&registry.catalog, plan_id).await?))
}

/// `POST /plans/{id}/archive` — 409 while a live subscription uses the plan.
pub async fn archive(
    State(state): State<AppState>,
    admin: AdminPrincipal,
    Path(id): Path<String>,
    OptionalReason(reason): OptionalReason,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let plan_id = sql::parse_uuid(&id, "plan id")?;
    let tx = registry.catalog.begin().await?;
    let row = tx
        .query_one(sql::stmt(
            "SELECT status FROM global_catalog.plans WHERE id = $1::uuid FOR UPDATE",
            vec![Value::from(plan_id.to_string())],
        ))
        .await?
        .ok_or_else(|| AdminError::not_found("plan not found"))?;
    let status: String = sql::get(&row, "status")?;
    if status == "ARCHIVED" {
        return Err(AdminError::conflict("plan is already archived"));
    }
    let live = tx
        .query_one(sql::stmt(
            "SELECT COUNT(*)::bigint AS n FROM global_catalog.tenant_subscriptions \
             WHERE plan_id = $1::uuid AND status IN ('ACTIVE', 'TRIALING', 'PAST_DUE')",
            vec![Value::from(plan_id.to_string())],
        ))
        .await?
        .ok_or_else(|| AdminError::Internal("count returned no row".to_string()))?;
    let live: i64 = sql::get(&live, "n")?;
    if live > 0 {
        return Err(AdminError::conflict(format!(
            "plan is used by {live} live subscription(s); move or cancel them first"
        )));
    }
    tx.execute(sql::stmt(
        "UPDATE global_catalog.plans SET status = 'ARCHIVED', updated_at = NOW() \
         WHERE id = $1::uuid",
        vec![Value::from(plan_id.to_string())],
    ))
    .await?;
    audit::record(
        &tx,
        &admin,
        "plan.archive",
        "plan",
        &plan_id.to_string(),
        noted(json!({}), &reason),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(load_plan(&registry.catalog, plan_id).await?))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreatePrice {
    currency: String,
    interval: String,
    amount: String,
    /// Why, for the audit log.
    #[serde(default)]
    reason: Option<String>,
}

/// `POST /plans/{id}/prices`
pub async fn create_price(
    State(state): State<AppState>,
    admin: AdminPrincipal,
    Path(id): Path<String>,
    AdminJson(body): AdminJson<CreatePrice>,
) -> Result<(StatusCode, Json<JsonValue>), AdminError> {
    let registry = registry(&state)?;
    let plan_id = sql::parse_uuid(&id, "plan id")?;
    let reason = reason::clean(body.reason.as_deref())?;
    let currency = body.currency.trim().to_string();
    if !validate::valid_currency(&currency) {
        return Err(AdminError::invalid(
            "currency must be an ISO-4217 code of three upper-case letters",
        ));
    }
    let interval = body.interval.trim().to_string();
    if interval != "MONTH" && interval != "YEAR" {
        return Err(AdminError::invalid("interval must be MONTH or YEAR"));
    }
    let amount = validate::parse_amount(&body.amount).map_err(AdminError::Invalid)?;
    let amount_text = render::format_money(&amount);
    let price_id = Uuid::new_v4();

    let tx = registry.catalog.begin().await?;
    let plan = tx
        .query_one(sql::stmt(
            "SELECT status FROM global_catalog.plans WHERE id = $1::uuid FOR UPDATE",
            vec![Value::from(plan_id.to_string())],
        ))
        .await?
        .ok_or_else(|| AdminError::not_found("plan not found"))?;
    let plan_status: String = sql::get(&plan, "status")?;
    if plan_status != "ACTIVE" {
        return Err(AdminError::conflict(
            "cannot add prices to an archived plan",
        ));
    }
    let existing = tx
        .query_one(sql::stmt(
            "SELECT 1 AS one FROM global_catalog.plan_prices \
             WHERE plan_id = $1::uuid AND currency = $2 AND billing_interval = $3 \
               AND status = 'ACTIVE'",
            vec![
                Value::from(plan_id.to_string()),
                Value::from(currency.clone()),
                Value::from(interval.clone()),
            ],
        ))
        .await?;
    if existing.is_some() {
        return Err(AdminError::conflict(
            "an ACTIVE price already exists for this plan, currency and interval; \
             archive it before creating a replacement",
        ));
    }
    tx.execute(sql::stmt(
        "INSERT INTO global_catalog.plan_prices \
         (id, plan_id, currency, billing_interval, amount) \
         VALUES ($1::uuid, $2::uuid, $3, $4, $5::numeric)",
        vec![
            Value::from(price_id.to_string()),
            Value::from(plan_id.to_string()),
            Value::from(currency.clone()),
            Value::from(interval.clone()),
            Value::from(amount_text.clone()),
        ],
    ))
    .await?;
    audit::record(
        &tx,
        &admin,
        "price.create",
        "price",
        &price_id.to_string(),
        noted(
            json!({
                "plan_id": plan_id.to_string(),
                "currency": currency,
                "interval": interval,
                "amount": amount_text,
            }),
            &reason,
        ),
    )
    .await?;
    tx.commit().await?;
    let price = load_price(&registry.catalog, price_id).await?;
    Ok((StatusCode::CREATED, Json(price)))
}

/// `POST /prices/{id}/archive`
pub async fn archive_price(
    State(state): State<AppState>,
    admin: AdminPrincipal,
    Path(id): Path<String>,
    OptionalReason(reason): OptionalReason,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let price_id = sql::parse_uuid(&id, "price id")?;
    let tx = registry.catalog.begin().await?;
    let row = tx
        .query_one(sql::stmt(
            "SELECT status, plan_id::text AS plan_id FROM global_catalog.plan_prices \
             WHERE id = $1::uuid FOR UPDATE",
            vec![Value::from(price_id.to_string())],
        ))
        .await?
        .ok_or_else(|| AdminError::not_found("price not found"))?;
    let status: String = sql::get(&row, "status")?;
    if status == "ARCHIVED" {
        return Err(AdminError::conflict("price is already archived"));
    }
    let plan_id: String = sql::get(&row, "plan_id")?;
    tx.execute(sql::stmt(
        "UPDATE global_catalog.plan_prices SET status = 'ARCHIVED' WHERE id = $1::uuid",
        vec![Value::from(price_id.to_string())],
    ))
    .await?;
    audit::record(
        &tx,
        &admin,
        "price.archive",
        "price",
        &price_id.to_string(),
        noted(json!({ "plan_id": plan_id }), &reason),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(load_price(&registry.catalog, price_id).await?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_bodies_reject_unknown_fields_and_immutable_code() {
        assert!(serde_json::from_str::<CreatePlan>(
            r#"{"code":"pro","name":"Pro","description":"x"}"#
        )
        .is_ok());
        assert!(serde_json::from_str::<CreatePlan>(r#"{"code":"pro","name":"Pro"}"#).is_ok());
        assert!(
            serde_json::from_str::<CreatePlan>(r#"{"code":"pro","name":"Pro","extra":1}"#).is_err()
        );
        assert!(serde_json::from_str::<UpdatePlan>(r#"{"code":"new"}"#).is_err());
        assert!(serde_json::from_str::<UpdatePlan>(r#"{"name":"x"}"#).is_ok());
    }

    #[test]
    fn price_body_takes_amount_as_string_only() {
        assert!(serde_json::from_str::<CreatePrice>(
            r#"{"currency":"INR","interval":"MONTH","amount":"499.00"}"#
        )
        .is_ok());
        // A JSON number is never accepted for money.
        assert!(serde_json::from_str::<CreatePrice>(
            r#"{"currency":"INR","interval":"MONTH","amount":499.0}"#
        )
        .is_err());
    }
}
