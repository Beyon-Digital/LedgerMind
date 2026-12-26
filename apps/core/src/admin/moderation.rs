//! The operators' moderation queue, content-check settings, and stopping a
//! person's AI.
//!
//! Items never carry text. [`open`] gives the flagged text of one item, for a
//! reason, and writes that to the operators' audit log and to the workspace's
//! own event log first. Resolving an item records what was decided; suspending
//! a workspace, deactivating a person and stopping their AI are actions of
//! their own.

use std::collections::BTreeMap;

use axum::{
    extract::{Path, State},
    http::StatusCode,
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
    registry, settings,
    sql::{self, SqlBuilder},
    users, validate, AdminJson, AdminQuery,
};
use crate::ai_records::{
    self, keys,
    moderation::{self, Checks},
    store::{self, Actor, Place},
};
use crate::{db::DbRegistry, AppState};

/// The most text an opened item answers.
const EXCERPT_CHARS: usize = 4_000;

const ITEM: &str = "SELECT i.id::text AS id, i.created_at, i.status, i.source, i.surface, \
     i.categories::text AS categories, i.tenant_id::text AS tenant_id, t.name AS tenant_name, \
     i.user_id::text AS user_id, i.record_id::text AS record_id, i.report_reason, \
     i.resolved_at, i.resolved_by, i.resolution_reason \
     FROM global_catalog.moderation_items i \
     LEFT JOIN global_catalog.tenants t ON t.id = i.tenant_id";

struct Item {
    id: Uuid,
    at: DateTime<Utc>,
    status: String,
    surface: String,
    tenant_id: Option<Uuid>,
    user_id: Option<Uuid>,
    record_id: Option<Uuid>,
    json: JsonValue,
}

fn opt_uuid(row: &sea_orm::QueryResult, column: &str) -> Result<Option<Uuid>, AdminError> {
    Ok(sql::get::<Option<String>>(row, column)?.and_then(|raw| Uuid::parse_str(&raw).ok()))
}

fn item(row: &sea_orm::QueryResult) -> Result<Item, AdminError> {
    let id = sql::uuid_col(row, "id")?;
    let at: DateTime<Utc> = sql::get(row, "created_at")?;
    let status: String = sql::get(row, "status")?;
    let surface: String = sql::get(row, "surface")?;
    let categories: String = sql::get(row, "categories")?;
    let (tenant_id, user_id) = (opt_uuid(row, "tenant_id")?, opt_uuid(row, "user_id")?);
    let record_id = opt_uuid(row, "record_id")?;
    let json = json!({
        "id": id.to_string(),
        "status": status,
        "source": sql::get::<String>(row, "source")?,
        "surface": surface,
        "categories": serde_json::from_str::<JsonValue>(&categories).unwrap_or_else(|_| json!([])),
        "tenant_id": tenant_id.map(|id| id.to_string()),
        "tenant_name": sql::get::<Option<String>>(row, "tenant_name")?,
        "user_id": user_id.map(|id| id.to_string()),
        "report_reason": sql::get::<Option<String>>(row, "report_reason")?,
        "recorded": record_id.is_some(),
        "created_at": crate::render::format_utc_isoformat(at),
        "resolved_at": sql::opt_ts(row, "resolved_at")?,
        "resolved_by": sql::get::<Option<String>>(row, "resolved_by")?,
        "resolution_reason": sql::get::<Option<String>>(row, "resolution_reason")?,
    });
    Ok(Item {
        id,
        at,
        status,
        surface,
        tenant_id,
        user_id,
        record_id,
        json,
    })
}

async fn load<C: ConnectionTrait>(conn: &C, id: Uuid, lock: bool) -> Result<Item, AdminError> {
    let suffix = if lock { " FOR UPDATE OF i" } else { "" };
    let row = conn
        .query_one(sql::stmt(
            format!("{ITEM} WHERE i.id = $1::uuid{suffix}"),
            vec![Value::from(id.to_string())],
        ))
        .await?
        .ok_or_else(|| AdminError::not_found("moderation item not found"))?;
    item(&row)
}

async fn notes<C: ConnectionTrait>(conn: &C, id: Uuid) -> Result<Vec<JsonValue>, AdminError> {
    let rows = conn
        .query_all(sql::stmt(
            "SELECT id::text AS id, created_at, created_by, note \
             FROM global_catalog.moderation_notes WHERE item_id = $1::uuid \
             ORDER BY created_at, id",
            vec![Value::from(id.to_string())],
        ))
        .await?;
    rows.iter()
        .map(|row| {
            Ok(json!({
                "id": sql::get::<String>(row, "id")?,
                "created_at": sql::ts(row, "created_at")?,
                "created_by": sql::get::<String>(row, "created_by")?,
                "note": sql::get::<String>(row, "note")?,
            }))
        })
        .collect()
}

/// `GET /moderation/items?status=&source=&limit=&cursor=`
pub async fn list(
    State(state): State<AppState>,
    _admin: AdminPrincipal,
    AdminQuery(query): AdminQuery,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let page = page::parse_page(query.get("limit"), query.get("cursor"))?;
    let mut builder = SqlBuilder::new(ITEM);
    for (field, allowed) in [
        ("status", &["open", "dismissed", "actioned"][..]),
        ("source", &["auto", "report"][..]),
    ] {
        if let Some(value) = query.get(field) {
            if !allowed.contains(&value) {
                return Err(AdminError::invalid(format!(
                    "{field} must be one of {}",
                    allowed.join(", ")
                )));
            }
            let p = builder.bind(value.to_string());
            builder.cond(format!("i.{field} = {p}"));
        }
    }
    builder.after("i.created_at", "i.id", page.after.as_ref());
    let rows = registry
        .catalog
        .query_all(builder.finish(&format!(
            "ORDER BY i.created_at DESC, i.id DESC LIMIT {}",
            page.limit + 1
        )))
        .await?;
    let mut keyed = Vec::with_capacity(rows.len());
    for row in &rows {
        let item = item(row)?;
        keyed.push(Keyed {
            at: item.at,
            id: item.id,
            json: item.json,
        });
    }
    let (items, next) = page::finish(keyed, page.limit);
    Ok(Json(page::envelope(items, next)))
}

/// `GET /moderation/items/{id}`: the item and its case notes, never the text.
pub async fn read(
    State(state): State<AppState>,
    _admin: AdminPrincipal,
    Path(id): Path<String>,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let id = sql::parse_uuid(&id, "item id")?;
    let mut view = load(&registry.catalog, id, false).await?.json;
    view["notes"] = json!(notes(&registry.catalog, id).await?);
    Ok(Json(view))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenBody {
    reason: String,
}

fn actor_id(admin: &AdminPrincipal) -> Result<Uuid, AdminError> {
    Uuid::parse_str(admin.subject.trim())
        .map_err(|_| AdminError::Internal("operator subject is not a uuid".to_string()))
}

/// The flagged text: what was checked of the request, or the answer.
fn excerpt_of(item: &Item, record: &store::Opened) -> String {
    let text = if item.surface == moderation::PROMPT {
        let place = match (item.tenant_id, item.user_id) {
            (None, Some(account)) => Place::Account(account),
            (tenant, _) => Place::Workspace(tenant.unwrap_or_default()),
        };
        ai_records::checked_text(place, &record.request)
    } else {
        let answer = record.answer.as_ref().unwrap_or(&JsonValue::Null);
        match answer.pointer("/choices/0/message/content") {
            // A relayed answer keeps the provider's own shape.
            Some(content) => ai_records::texts_of(Some(content)),
            None => ai_records::texts_of(answer.get("content")),
        }
    };
    text.chars().take(EXCERPT_CHARS).collect()
}

/// Read an item's record where it lives, writing the visit to the workspace's
/// own event log in the same transaction.
async fn fetch(
    registry: &DbRegistry,
    item: &Item,
    operator: Uuid,
    reason: &str,
) -> Result<Option<store::Opened>, AdminError> {
    let Some(record) = item.record_id else {
        return Ok(None);
    };
    let place = match (item.tenant_id, item.user_id) {
        (Some(tenant), _) => Place::Workspace(tenant),
        (None, Some(account)) => Place::Account(account),
        (None, None) => return Ok(None),
    };
    let detail = json!({ "item_id": item.id.to_string(), "reason": reason });
    let sealed = store::at(registry, place, move |tx| {
        Box::pin(async move {
            let found = store::get_sealed(tx, place, record).await?;
            if found.is_some() && matches!(place, Place::Workspace(_)) {
                store::event(
                    tx,
                    Actor::Operator(operator),
                    "OPERATOR_OPENED",
                    Some(record),
                    detail,
                )
                .await?;
            }
            Ok(found)
        })
    })
    .await?;
    let Some(sealed) = sealed else {
        return Ok(None);
    };
    let key = keys::data_key(registry, place, false)
        .await
        .map_err(|error| AdminError::Internal(error.to_string()))?;
    match key {
        Some(key) => Ok(Some(store::unseal(&key, place, sealed)?)),
        None => Ok(None),
    }
}

/// `POST /moderation/items/{id}/open`: the flagged text, for a reason. Written
/// down first, so no text is ever given out unrecorded.
pub async fn open(
    State(state): State<AppState>,
    admin: AdminPrincipal,
    Path(id): Path<String>,
    AdminJson(body): AdminJson<OpenBody>,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let id = sql::parse_uuid(&id, "item id")?;
    let reason = validate::require_reason(&body.reason)?;
    let operator = actor_id(&admin)?;
    let item = load(&registry.catalog, id, false).await?;
    audit::record(
        &registry.catalog,
        &admin,
        "moderation.item_open",
        "moderation_item",
        &id.to_string(),
        json!({
            "tenant_id": item.tenant_id.map(|id| id.to_string()),
            "user_id": item.user_id.map(|id| id.to_string()),
            "surface": item.surface,
            "reason": reason,
        }),
    )
    .await?;
    let opened = fetch(registry, &item, operator, &reason).await?;
    let excerpt = opened.as_ref().map(|record| excerpt_of(&item, record));
    let mut view = item.json;
    // No text: the call was not recorded, or its record is no longer kept.
    view["excerpt_available"] = json!(excerpt.is_some());
    view["excerpt"] = json!(excerpt.unwrap_or_default());
    Ok(Json(view))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResolveBody {
    status: String,
    reason: String,
}

/// `POST /moderation/items/{id}/resolve`: once, as dismissed or actioned.
pub async fn resolve(
    State(state): State<AppState>,
    admin: AdminPrincipal,
    Path(id): Path<String>,
    AdminJson(body): AdminJson<ResolveBody>,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let id = sql::parse_uuid(&id, "item id")?;
    let status = body.status.trim().to_string();
    if !matches!(status.as_str(), "dismissed" | "actioned") {
        return Err(AdminError::invalid("status must be dismissed or actioned"));
    }
    let reason = validate::require_reason(&body.reason)?;
    let tx = registry.catalog.begin().await?;
    if load(&tx, id, true).await?.status != "open" {
        return Err(AdminError::conflict("this item is already resolved"));
    }
    tx.execute(sql::stmt(
        "UPDATE global_catalog.moderation_items SET status = $2, resolved_at = NOW(), \
         resolved_by = $3, resolution_reason = $4 WHERE id = $1::uuid",
        vec![
            Value::from(id.to_string()),
            Value::from(status.clone()),
            Value::from(admin.subject.clone()),
            Value::from(reason.clone()),
        ],
    ))
    .await?;
    audit::record(
        &tx,
        &admin,
        "moderation.item_resolve",
        "moderation_item",
        &id.to_string(),
        json!({ "status": status, "reason": reason }),
    )
    .await?;
    let view = load(&tx, id, false).await?.json;
    tx.commit().await?;
    Ok(Json(view))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoteBody {
    note: String,
}

/// `POST /moderation/items/{id}/notes`: a case note, also on a resolved item.
pub async fn add_note(
    State(state): State<AppState>,
    admin: AdminPrincipal,
    Path(id): Path<String>,
    AdminJson(body): AdminJson<NoteBody>,
) -> Result<(StatusCode, Json<JsonValue>), AdminError> {
    let registry = registry(&state)?;
    let id = sql::parse_uuid(&id, "item id")?;
    let note = validate::clean_text("note", &body.note, 2_000, false)?;
    let tx = registry.catalog.begin().await?;
    load(&tx, id, false).await?;
    let note_id = Uuid::new_v4();
    tx.execute(sql::stmt(
        "INSERT INTO global_catalog.moderation_notes (id, item_id, created_by, note) \
         VALUES ($1::uuid, $2::uuid, $3, $4)",
        vec![
            Value::from(note_id.to_string()),
            Value::from(id.to_string()),
            Value::from(admin.subject.clone()),
            Value::from(note),
        ],
    ))
    .await?;
    audit::record(
        &tx,
        &admin,
        "moderation.item_note",
        "moderation_item",
        &id.to_string(),
        json!({ "note_id": note_id.to_string() }),
    )
    .await?;
    let all = notes(&tx, id).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(json!({ "notes": all }))))
}

/// `GET /moderation/settings`
pub async fn get_settings(
    State(state): State<AppState>,
    _admin: AdminPrincipal,
) -> Result<Json<JsonValue>, AdminError> {
    let stored = settings::load(registry(&state)?, settings::MODERATION).await?;
    let checks = Checks::from_value(stored.as_ref().map(|setting| &setting.value));
    Ok(Json(checks.json()))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettingsBody {
    prompt_mode: String,
    answer_mode: String,
    thresholds: BTreeMap<String, String>,
    /// The AI provider whose `/moderations` endpoint is asked; default
    /// `moderation`.
    #[serde(default)]
    provider_code: Option<String>,
    reason: String,
}

/// A check that is on needs a provider that can answer it: without one, `block`
/// would refuse every call and `flag` would find nothing.
async fn require_provider(registry: &DbRegistry, checks: &Checks) -> Result<(), AdminError> {
    use super::providers::{relay_upstream, Upstream};
    if checks.prompt == moderation::Direction::Off && checks.answer == moderation::Direction::Off {
        return Ok(());
    }
    let code = &checks.provider_code;
    let why = match relay_upstream(registry, code).await? {
        Upstream::Row { .. } => return Ok(()),
        Upstream::NotConfigured => "does not exist or has no key",
        Upstream::Refused => "is turned off, or its key cannot be read",
    };
    Err(AdminError::invalid(format!(
        "the AI provider {code} {why}; set it up under AI providers before turning a check on"
    )))
}

/// `PUT /moderation/settings`: the whole value is replaced.
pub async fn put_settings(
    State(state): State<AppState>,
    admin: AdminPrincipal,
    AdminJson(body): AdminJson<SettingsBody>,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let checks = moderation::accept(
        &body.prompt_mode,
        &body.answer_mode,
        &body.thresholds,
        body.provider_code.as_deref(),
    )?;
    let reason = validate::require_reason(&body.reason)?;
    require_provider(registry, &checks).await?;
    let value = checks.json();
    let tx = registry.catalog.begin().await?;
    tx.execute(sql::stmt(
        "INSERT INTO global_catalog.platform_settings (key, value, updated_by) \
         VALUES ($1, $2::jsonb, $3) \
         ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value, \
           updated_by = EXCLUDED.updated_by, updated_at = NOW()",
        vec![
            Value::from(settings::MODERATION.to_string()),
            Value::from(value.to_string()),
            Value::from(admin.subject.clone()),
        ],
    ))
    .await?;
    audit::record(
        &tx,
        &admin,
        "moderation.settings",
        "setting",
        settings::MODERATION,
        json!({ "value": value, "reason": reason }),
    )
    .await?;
    tx.commit().await?;
    settings::refresh_cache(registry).await;
    Ok(Json(value))
}

async fn ai_access_view<C: ConnectionTrait>(conn: &C, user: Uuid) -> Result<JsonValue, AdminError> {
    let row = conn
        .query_one(sql::stmt(
            "SELECT blocked_at, blocked_by, reason FROM global_catalog.ai_blocks \
             WHERE user_id = $1::uuid",
            vec![Value::from(user.to_string())],
        ))
        .await?;
    Ok(match row {
        Some(row) => json!({
            "user_id": user.to_string(),
            "blocked": true,
            "blocked_at": sql::ts(&row, "blocked_at")?,
            "blocked_by": sql::get::<String>(&row, "blocked_by")?,
            "reason": sql::get::<String>(&row, "reason")?,
        }),
        None => json!({
            "user_id": user.to_string(),
            "blocked": false,
            "blocked_at": null,
            "blocked_by": null,
            "reason": null,
        }),
    })
}

/// `GET /users/{id}/ai-access`
pub async fn ai_access(
    State(state): State<AppState>,
    _admin: AdminPrincipal,
    Path(id): Path<String>,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let user = sql::parse_uuid(&id, "user id")?;
    users::require_user(&registry.catalog, user).await?;
    Ok(Json(ai_access_view(&registry.catalog, user).await?))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccessBody {
    blocked: bool,
    reason: String,
}

/// `PUT /users/{id}/ai-access`: stop a person using AI, or allow it again. It
/// applies to their next model call, relayed calls included.
pub async fn put_ai_access(
    State(state): State<AppState>,
    admin: AdminPrincipal,
    Path(id): Path<String>,
    AdminJson(body): AdminJson<AccessBody>,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let user = sql::parse_uuid(&id, "user id")?;
    let reason = validate::require_reason(&body.reason)?;
    let tx = registry.catalog.begin().await?;
    users::require_user(&tx, user).await?;
    let statement = if body.blocked {
        sql::stmt(
            "INSERT INTO global_catalog.ai_blocks (user_id, blocked_by, reason) \
             VALUES ($1::uuid, $2, $3) \
             ON CONFLICT (user_id) DO UPDATE SET blocked_by = EXCLUDED.blocked_by, \
               reason = EXCLUDED.reason",
            vec![
                Value::from(user.to_string()),
                Value::from(admin.subject.clone()),
                Value::from(reason.clone()),
            ],
        )
    } else {
        sql::stmt(
            "DELETE FROM global_catalog.ai_blocks WHERE user_id = $1::uuid",
            vec![Value::from(user.to_string())],
        )
    };
    tx.execute(statement).await?;
    audit::record(
        &tx,
        &admin,
        if body.blocked {
            "user.ai_block"
        } else {
            "user.ai_allow"
        },
        "user",
        &user.to_string(),
        json!({ "reason": reason }),
    )
    .await?;
    let view = ai_access_view(&tx, user).await?;
    tx.commit().await?;
    Ok(Json(view))
}
