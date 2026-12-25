//! Platform user directory (`global_catalog.users`) and (de)activation.
//!
//! Deactivation sets `users.is_active = false`. Every request path reads it: the
//! workspace paths with the membership, the others through
//! `auth::ensure_account_active`, and the operator gate. Sessions are not ended;
//! they open nothing.

use axum::{
    extract::{Path, State},
    Json,
};
use chrono::{DateTime, Utc};
use sea_orm::{ConnectionTrait, TransactionTrait, Value};
use serde_json::{json, Value as JsonValue};
use uuid::Uuid;

use super::{
    admins, audit,
    auth::AdminPrincipal,
    error::AdminError,
    page::{self, Keyed},
    registry,
    roles::Role,
    sql,
    sql::SqlBuilder,
    tenants::ReasonBody,
    validate, AdminJson, AdminQuery,
};
use crate::AppState;

const USER_SELECT: &str = "SELECT u.id::text AS id, u.email AS email, u.first_name AS first_name, \
     u.last_name AS last_name, u.is_active AS is_active, u.created_at AS created_at, \
     (SELECT COUNT(*) FROM global_catalog.tenant_assignments ta \
       WHERE ta.user_id = u.id)::bigint AS tenant_count \
     FROM global_catalog.users u";

fn map_row(row: &sea_orm::QueryResult) -> Result<(DateTime<Utc>, Uuid, JsonValue), AdminError> {
    let id = sql::uuid_col(row, "id")?;
    let at: DateTime<Utc> = sql::get(row, "created_at")?;
    Ok((
        at,
        id,
        json!({
            "id": id.to_string(),
            "email": sql::get::<String>(row, "email")?,
            "first_name": sql::get::<String>(row, "first_name")?,
            "last_name": sql::get::<String>(row, "last_name")?,
            "is_active": sql::get::<bool>(row, "is_active")?,
            "created_at": crate::render::format_utc_isoformat(at),
            "tenant_count": sql::get::<i64>(row, "tenant_count")?,
        }),
    ))
}

/// `GET /users?search=&is_active=&limit=&cursor=`
pub async fn list(
    State(state): State<AppState>,
    _admin: AdminPrincipal,
    AdminQuery(query): AdminQuery,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let page = page::parse_page(query.get("limit"), query.get("cursor"))?;
    let mut builder = SqlBuilder::new(USER_SELECT);
    if let Some(search) = query.get("search") {
        let p = builder.bind(sql::like_pattern(search));
        builder.cond(format!(
            "(u.email ILIKE {p} OR u.first_name ILIKE {p} OR u.last_name ILIKE {p} \
             OR (u.first_name || ' ' || u.last_name) ILIKE {p} OR u.id::text ILIKE {p})"
        ));
    }
    if let Some(active) = query.flag("is_active")? {
        let p = builder.bind(active);
        builder.cond(format!("u.is_active = {p}"));
    }
    builder.after("u.created_at", "u.id", page.after.as_ref());
    let statement = builder.finish(&format!(
        "ORDER BY u.created_at DESC, u.id DESC LIMIT {}",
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

/// 404 unless the person exists.
pub(super) async fn require_user<C: ConnectionTrait>(
    conn: &C,
    user_id: Uuid,
) -> Result<(), AdminError> {
    conn.query_one(sql::stmt(
        "SELECT 1 AS one FROM global_catalog.users WHERE id = $1::uuid",
        vec![Value::from(user_id.to_string())],
    ))
    .await?
    .map(|_| ())
    .ok_or_else(|| AdminError::not_found("user not found"))
}

async fn load_user<C: ConnectionTrait>(conn: &C, user_id: Uuid) -> Result<JsonValue, AdminError> {
    let mut builder = SqlBuilder::new(USER_SELECT);
    let p = builder.bind(user_id.to_string());
    builder.cond(format!("u.id = {p}::uuid"));
    let row = conn
        .query_one(builder.finish("LIMIT 1"))
        .await?
        .ok_or_else(|| AdminError::not_found("user not found"))?;
    Ok(map_row(&row)?.2)
}

/// `GET /users/{id}`
pub async fn detail(
    State(state): State<AppState>,
    _admin: AdminPrincipal,
    Path(id): Path<String>,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let user_id = sql::parse_uuid(&id, "user id")?;
    let mut user = load_user(&registry.catalog, user_id).await?;
    let rows = registry
        .catalog
        .query_all(sql::stmt(
            "SELECT t.id::text AS tenant_id, t.name AS tenant_name, \
             ta.assigned_role::text AS role, ta.granted_scopes AS granted_scopes \
             FROM global_catalog.tenant_assignments ta \
             JOIN global_catalog.tenants t ON t.id = ta.tenant_id \
             WHERE ta.user_id = $1::uuid ORDER BY ta.created_at ASC, t.id ASC",
            vec![Value::from(user_id.to_string())],
        ))
        .await?;
    let mut memberships = Vec::with_capacity(rows.len());
    for row in &rows {
        memberships.push(json!({
            "tenant_id": sql::get::<String>(row, "tenant_id")?,
            "tenant_name": sql::get::<String>(row, "tenant_name")?,
            "role": sql::get::<String>(row, "role")?,
            "granted_scopes": sql::get::<Vec<String>>(row, "granted_scopes")?,
        }));
    }
    if let Some(object) = user.as_object_mut() {
        object.insert("memberships".into(), JsonValue::Array(memberships));
    }
    Ok(Json(user))
}

/// An operator cannot lock themselves out (ids compared case-insensitively).
pub fn is_self(actor_subject: &str, target: &Uuid) -> bool {
    actor_subject
        .trim()
        .eq_ignore_ascii_case(&target.to_string())
}

async fn set_active(
    state: &AppState,
    admin: &AdminPrincipal,
    id: &str,
    reason: &str,
    activate: bool,
) -> Result<JsonValue, AdminError> {
    let registry = registry(state)?;
    let user_id = sql::parse_uuid(id, "user id")?;
    let reason = validate::require_reason(reason)?;
    if !activate && is_self(&admin.subject, &user_id) {
        return Err(AdminError::conflict(
            "platform operators cannot deactivate themselves",
        ));
    }
    let tx = registry.catalog.begin().await?;
    let row = tx
        .query_one(sql::stmt(
            "SELECT is_active FROM global_catalog.users WHERE id = $1::uuid FOR UPDATE",
            vec![Value::from(user_id.to_string())],
        ))
        .await?
        .ok_or_else(|| AdminError::not_found("user not found"))?;
    let current: bool = sql::get(&row, "is_active")?;
    if current == activate {
        return Err(AdminError::conflict(if activate {
            "user is already active"
        } else {
            "user is already inactive"
        }));
    }
    if !activate {
        // It also ends what the person may do as an operator, which is an
        // owner's decision, and never the last owner's access.
        let operators = admins::lock_active(&tx).await?;
        if operators.iter().any(|o| o.user_id == user_id) && admin.role != Role::Owner {
            return Err(AdminError::Forbidden(
                "only an owner can deactivate a platform operator",
            ));
        }
        let actor = Uuid::parse_str(admin.subject.trim())
            .map_err(|_| AdminError::Internal("operator subject is not a uuid".to_string()))?;
        admins::decide(&operators, actor, admins::Change::Deactivate { user_id })?;
    }
    tx.execute(sql::stmt(
        "UPDATE global_catalog.users SET is_active = $2 WHERE id = $1::uuid",
        vec![Value::from(user_id.to_string()), Value::from(activate)],
    ))
    .await?;
    audit::record(
        &tx,
        admin,
        if activate {
            "user.activate"
        } else {
            "user.deactivate"
        },
        "user",
        &user_id.to_string(),
        json!({ "reason": reason, "previous_is_active": current }),
    )
    .await?;
    tx.commit().await?;
    load_user(&registry.catalog, user_id).await
}

/// `POST /users/{id}/deactivate`
pub async fn deactivate(
    State(state): State<AppState>,
    admin: AdminPrincipal,
    Path(id): Path<String>,
    AdminJson(body): AdminJson<ReasonBody>,
) -> Result<Json<JsonValue>, AdminError> {
    Ok(Json(
        set_active(&state, &admin, &id, &body.reason, false).await?,
    ))
}

/// `POST /users/{id}/activate`
pub async fn activate(
    State(state): State<AppState>,
    admin: AdminPrincipal,
    Path(id): Path<String>,
    AdminJson(body): AdminJson<ReasonBody>,
) -> Result<Json<JsonValue>, AdminError> {
    Ok(Json(
        set_active(&state, &admin, &id, &body.reason, true).await?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn self_check_compares_uuid_text_case_insensitively() {
        let id = Uuid::new_v4();
        assert!(is_self(&id.to_string(), &id));
        assert!(is_self(&id.to_string().to_uppercase(), &id));
        assert!(is_self(&format!("  {id} "), &id));
        assert!(!is_self(&Uuid::new_v4().to_string(), &id));
        assert!(!is_self("operator-1", &id));
    }
}
