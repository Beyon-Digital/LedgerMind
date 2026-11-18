//! Tenant directory and suspension.
//!
//! `tenants.status` is never modified. Suspension flips
//! `legal_entity_directory.status` for the tenant's entity, which the finance
//! authorization resolver (`resolve_context`) already denies with
//! `entity_suspended`. The API status is derived: `SUSPENDED` when the entity is
//! suspended, otherwise `tenants.status`.

use axum::{
    extract::{Path, State},
    Json,
};
use chrono::{DateTime, Utc};
use sea_orm::{ConnectionTrait, TransactionTrait, Value};
use serde::Deserialize;
use serde_json::{json, Value as JsonValue};
use uuid::Uuid;

use super::{
    audit,
    auth::AdminPrincipal,
    error::AdminError,
    page::{self, Keyed},
    registry, sql,
    sql::SqlBuilder,
    subscriptions, validate, AdminJson, AdminQuery,
};
use crate::AppState;

pub(crate) const DERIVED_STATUS: &str =
    "(CASE WHEN e.status::text = 'SUSPENDED' THEN 'SUSPENDED' ELSE t.status END)";
const STATUSES: [&str; 4] = ["ACTIVE", "PROVISIONING", "FAILED", "SUSPENDED"];

fn tenant_select() -> String {
    format!(
        "SELECT t.id::text AS id, t.name AS name, t.tier::text AS tier, t.region AS region, \
         {DERIVED_STATUS} AS status, e.status::text AS entity_status, t.created_at AS created_at, \
         (SELECT COUNT(*) FROM global_catalog.tenant_assignments ta \
           WHERE ta.tenant_id = t.id)::bigint AS member_count, \
         sp.code AS sub_plan_code, sp.name AS sub_plan_name, sp.status AS sub_status \
         FROM global_catalog.tenants t \
         LEFT JOIN global_catalog.legal_entity_directory e ON e.tenant_id = t.id \
         LEFT JOIN LATERAL ( \
           SELECT p.code AS code, p.name AS name, ts.status AS status \
           FROM global_catalog.tenant_subscriptions ts \
           JOIN global_catalog.plans p ON p.id = ts.plan_id \
           WHERE ts.tenant_id = t.id AND ts.status <> 'CANCELED' LIMIT 1) sp ON TRUE"
    )
}

struct TenantRow {
    at: DateTime<Utc>,
    id: Uuid,
    json: JsonValue,
    entity_status: Option<String>,
}

fn map_row(row: &sea_orm::QueryResult) -> Result<TenantRow, AdminError> {
    let id = sql::uuid_col(row, "id")?;
    let at: DateTime<Utc> = sql::get(row, "created_at")?;
    let plan_code: Option<String> = sql::get(row, "sub_plan_code")?;
    let subscription = match plan_code {
        Some(code) => json!({
            "plan_code": code,
            "plan_name": sql::get::<Option<String>>(row, "sub_plan_name")?,
            "status": sql::get::<Option<String>>(row, "sub_status")?,
        }),
        None => JsonValue::Null,
    };
    let entity_status: Option<String> = sql::get(row, "entity_status")?;
    Ok(TenantRow {
        at,
        id,
        entity_status,
        json: json!({
            "id": id.to_string(),
            "name": sql::get::<String>(row, "name")?,
            "tier": sql::get::<String>(row, "tier")?,
            "region": sql::get::<String>(row, "region")?,
            "status": sql::get::<String>(row, "status")?,
            "created_at": crate::render::format_utc_isoformat(at),
            "member_count": sql::get::<i64>(row, "member_count")?,
            "subscription": subscription,
        }),
    })
}

/// `GET /tenants?search=&status=&limit=&cursor=`
pub async fn list(
    State(state): State<AppState>,
    _admin: AdminPrincipal,
    AdminQuery(query): AdminQuery,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let page = page::parse_page(query.get("limit"), query.get("cursor"))?;
    let mut builder = SqlBuilder::new(tenant_select());
    if let Some(search) = query.get("search") {
        let p = builder.bind(sql::like_pattern(search));
        builder.cond(format!("(t.name ILIKE {p} OR t.id::text ILIKE {p})"));
    }
    if let Some(status) = query.get("status") {
        let status = status.to_ascii_uppercase();
        if !STATUSES.contains(&status.as_str()) {
            return Err(AdminError::invalid(
                "status must be ACTIVE, PROVISIONING, FAILED or SUSPENDED",
            ));
        }
        let p = builder.bind(status);
        builder.cond(format!("{DERIVED_STATUS} = {p}"));
    }
    builder.after("t.created_at", "t.id", page.after.as_ref());
    let statement = builder.finish(&format!(
        "ORDER BY t.created_at DESC, t.id DESC LIMIT {}",
        page.limit + 1
    ));
    let rows = registry.catalog.query_all(statement).await?;
    let mut keyed = Vec::with_capacity(rows.len());
    for row in &rows {
        let mapped = map_row(row)?;
        keyed.push(Keyed {
            at: mapped.at,
            id: mapped.id,
            json: mapped.json,
        });
    }
    let (items, next) = page::finish(keyed, page.limit);
    Ok(Json(page::envelope(items, next)))
}

/// Full tenant detail (also the response of suspend/reactivate).
pub async fn load_detail<C: ConnectionTrait>(
    conn: &C,
    tenant_id: Uuid,
) -> Result<JsonValue, AdminError> {
    let mut builder = SqlBuilder::new(tenant_select());
    let p = builder.bind(tenant_id.to_string());
    builder.cond(format!("t.id = {p}::uuid"));
    let row = conn
        .query_one(builder.finish("LIMIT 1"))
        .await?
        .ok_or_else(|| AdminError::not_found("tenant not found"))?;
    let mapped = map_row(&row)?;
    let mut detail = mapped.json;

    let member_rows = conn
        .query_all(sql::stmt(
            "SELECT u.id::text AS user_id, u.email AS email, ta.assigned_role::text AS role, \
             ta.granted_scopes AS granted_scopes \
             FROM global_catalog.tenant_assignments ta \
             JOIN global_catalog.users u ON u.id = ta.user_id \
             WHERE ta.tenant_id = $1::uuid ORDER BY ta.created_at ASC, u.id ASC",
            vec![Value::from(tenant_id.to_string())],
        ))
        .await?;
    let mut members = Vec::with_capacity(member_rows.len());
    for member in &member_rows {
        members.push(json!({
            "user_id": sql::get::<String>(member, "user_id")?,
            "email": sql::get::<String>(member, "email")?,
            "role": sql::get::<String>(member, "role")?,
            "granted_scopes": sql::get::<Vec<String>>(member, "granted_scopes")?,
        }));
    }
    let subscription = subscriptions::live_for_tenant(conn, tenant_id).await?;
    if let Some(object) = detail.as_object_mut() {
        object.insert("entity_status".into(), json!(mapped.entity_status));
        object.insert("members".into(), JsonValue::Array(members));
        object.insert(
            "subscription".into(),
            subscription.unwrap_or(JsonValue::Null),
        );
    }
    Ok(detail)
}

/// `GET /tenants/{id}`
pub async fn detail(
    State(state): State<AppState>,
    _admin: AdminPrincipal,
    Path(id): Path<String>,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let tenant_id = sql::parse_uuid(&id, "tenant id")?;
    Ok(Json(load_detail(&registry.catalog, tenant_id).await?))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReasonBody {
    pub reason: String,
}

const SET_SUSPENDED: &str = "UPDATE global_catalog.legal_entity_directory \
     SET status = 'SUSPENDED', updated_at = NOW(), version = version + 1 \
     WHERE entity_id = $1::uuid";
const SET_ACTIVE: &str = "UPDATE global_catalog.legal_entity_directory \
     SET status = 'ACTIVE', updated_at = NOW(), version = version + 1 \
     WHERE entity_id = $1::uuid";

async fn change_entity_status(
    state: &AppState,
    admin: &AdminPrincipal,
    id: &str,
    reason: &str,
    suspend: bool,
) -> Result<JsonValue, AdminError> {
    let registry = registry(state)?;
    let tenant_id = sql::parse_uuid(id, "tenant id")?;
    let reason = validate::require_reason(reason)?;
    let (expected, update, action) = if suspend {
        ("ACTIVE", SET_SUSPENDED, "tenant.suspend")
    } else {
        ("SUSPENDED", SET_ACTIVE, "tenant.reactivate")
    };

    let tx = registry.catalog.begin().await?;
    let tenant = tx
        .query_one(sql::stmt(
            "SELECT status FROM global_catalog.tenants WHERE id = $1::uuid FOR SHARE",
            vec![Value::from(tenant_id.to_string())],
        ))
        .await?
        .ok_or_else(|| AdminError::not_found("tenant not found"))?;
    let tenant_status: String = sql::get(&tenant, "status")?;
    let entity = tx
        .query_one(sql::stmt(
            "SELECT entity_id::text AS entity_id, status::text AS status \
             FROM global_catalog.legal_entity_directory \
             WHERE tenant_id = $1::uuid FOR UPDATE",
            vec![Value::from(tenant_id.to_string())],
        ))
        .await?
        .ok_or_else(|| AdminError::conflict("tenant has no legal entity to change"))?;
    let entity_id: String = sql::get(&entity, "entity_id")?;
    let entity_status: String = sql::get(&entity, "status")?;
    if entity_status != expected {
        let message = if suspend {
            format!("tenant cannot be suspended while its entity is {entity_status}")
        } else {
            format!("tenant cannot be reactivated while its entity is {entity_status}")
        };
        return Err(AdminError::conflict(message));
    }
    tx.execute(sql::stmt(update, vec![Value::from(entity_id.clone())]))
        .await?;
    audit::record(
        &tx,
        admin,
        action,
        "tenant",
        &tenant_id.to_string(),
        json!({
            "reason": reason,
            "entity_id": entity_id,
            "previous_entity_status": entity_status,
            "tenant_status": tenant_status,
        }),
    )
    .await?;
    tx.commit().await?;
    registry.invalidate_resolved_row(&tenant_id);
    load_detail(&registry.catalog, tenant_id).await
}

/// `POST /tenants/{id}/suspend`
pub async fn suspend(
    State(state): State<AppState>,
    admin: AdminPrincipal,
    Path(id): Path<String>,
    AdminJson(body): AdminJson<ReasonBody>,
) -> Result<Json<JsonValue>, AdminError> {
    Ok(Json(
        change_entity_status(&state, &admin, &id, &body.reason, true).await?,
    ))
}

/// `POST /tenants/{id}/reactivate`
pub async fn reactivate(
    State(state): State<AppState>,
    admin: AdminPrincipal,
    Path(id): Path<String>,
    AdminJson(body): AdminJson<ReasonBody>,
) -> Result<Json<JsonValue>, AdminError> {
    Ok(Json(
        change_entity_status(&state, &admin, &id, &body.reason, false).await?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derived_status_filter_values_are_closed_set() {
        assert!(STATUSES.contains(&"SUSPENDED"));
        assert!(!STATUSES.contains(&"ARCHIVED"));
        assert!(tenant_select().contains("LEFT JOIN LATERAL"));
    }

    #[test]
    fn reason_body_rejects_unknown_fields() {
        assert!(serde_json::from_str::<ReasonBody>(r#"{"reason":"x"}"#).is_ok());
        assert!(serde_json::from_str::<ReasonBody>(r#"{"reason":"x","force":true}"#).is_err());
        assert!(serde_json::from_str::<ReasonBody>(r#"{}"#).is_err());
    }
}
