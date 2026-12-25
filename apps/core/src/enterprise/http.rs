//! `/api/v2/workspace/*`: the owner's controls. Every route goes through
//! `wire::resolve`, which takes people only, then [`owner`] (the duty report is
//! also open to holders of `audit:read`). Errors have the v2 envelope,
//! `{"error":{"code","reason","next_action"}}`.

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::NaiveDate;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;
use uuid::Uuid;

use super::roles::{Owner, RoleInput};
use super::{api_keys, duties, exports, owner, roles, webhooks};
use crate::admin::page;
use crate::api::v2::wire::{self, ApiErr};
use crate::db::DbRegistry;
use crate::finance::authorization::{capability, ResolvedExecutionContext};
use crate::workspaces::WorkspaceError;
use crate::AppState;

pub fn router() -> Router<AppState> {
    let at = |path: &str| format!("/api/v2/workspace{path}");
    Router::new()
        .route(&at("/roles"), get(list_roles).post(create_role))
        .route(&at("/roles/{id}"), post(update_role))
        .route(&at("/roles/{id}/archive"), post(archive_role))
        .route(&at("/duty-conflicts"), get(duty_conflicts))
        .route(&at("/exports"), get(list_exports).post(request_export))
        .route(&at("/exports/{id}/files/{name}"), get(download_export))
        .route(&at("/api-keys"), get(list_keys).post(create_key))
        .route(&at("/api-keys/{id}/revoke"), post(revoke_key))
        .route(&at("/webhooks"), get(list_webhooks).post(add_webhook))
        .route(&at("/webhooks/{id}"), post(change_webhook))
        .route(&at("/webhooks/{id}/remove"), post(remove_webhook))
        .route(&at("/webhooks/{id}/test"), post(test_webhook))
        .route(&at("/webhook-deliveries"), get(list_deliveries))
        .route(&at("/webhook-deliveries/{id}"), get(read_delivery))
        .route(&at("/webhook-deliveries/{id}/resend"), post(resend))
}

fn refusal(error: WorkspaceError) -> ApiErr {
    match error {
        WorkspaceError::Invalid(reason) => ApiErr::invalid(reason),
        WorkspaceError::Conflict(reason) => {
            ApiErr::new("VERSION_CONFLICT", reason, "reload and retry")
        }
        WorkspaceError::Forbidden => {
            ApiErr::new("FORBIDDEN", "not_allowed", "ask a workspace owner")
        }
        WorkspaceError::Refused { code, message } => {
            let mut refused = ApiErr::new("FORBIDDEN", message, "choose something else");
            refused.code = code.to_string();
            refused
        }
        WorkspaceError::NotFound => ApiErr::new(
            "RESOURCE_NOT_FOUND",
            "not_found",
            "check the identifier and retry",
        ),
        WorkspaceError::Storage => ApiErr::dependency("workspace_storage"),
    }
}

type Answer = Result<Response, ApiErr>;

fn ok(data: Value) -> Answer {
    Ok(wire::ok_json(json!({ "ok": true, "data": data })))
}

fn created(data: Value) -> Answer {
    Ok((
        StatusCode::CREATED,
        Json(json!({ "ok": true, "data": data })),
    )
        .into_response())
}

fn body<T: DeserializeOwned>(bytes: &Bytes) -> Result<T, ApiErr> {
    if bytes.len() > wire::MAX_BODY_BYTES {
        return Err(ApiErr::invalid("body_too_large"));
    }
    serde_json::from_slice(bytes).map_err(|_| ApiErr::invalid("the body has the wrong fields"))
}

/// The acting owner and where they act.
struct Acting {
    registry: Arc<DbRegistry>,
    ctx: ResolvedExecutionContext,
    id: Uuid,
}

impl Acting {
    fn owner(&self) -> Owner<'_> {
        Owner {
            id: self.id,
            capabilities: self.ctx.capabilities(),
        }
    }
}

async fn acting(state: &AppState, headers: &HeaderMap) -> Result<Acting, ApiErr> {
    let (registry, ctx) = wire::resolve(state, headers).await?;
    let id = owner(&ctx)?;
    Ok(Acting { registry, ctx, id })
}

// --- roles ------------------------------------------------------------------

async fn list_roles(State(state): State<AppState>, headers: HeaderMap) -> Answer {
    let me = acting(&state, &headers).await?;
    ok(roles::list(&me.registry, me.ctx.tenant_id())
        .await
        .map_err(refusal)?)
}

async fn create_role(State(state): State<AppState>, headers: HeaderMap, bytes: Bytes) -> Answer {
    let me = acting(&state, &headers).await?;
    let input: RoleInput = body(&bytes)?;
    let role = roles::create(&me.registry, me.ctx.tenant_id(), &me.owner(), &input)
        .await
        .map_err(refusal)?;
    created(json!({ "role": role.json() }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateRole {
    expected_version: i32,
    role: RoleInput,
}

async fn update_role(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    bytes: Bytes,
) -> Answer {
    let me = acting(&state, &headers).await?;
    let input: UpdateRole = body(&bytes)?;
    let (role, people) = roles::update(
        &me.registry,
        me.ctx.tenant_id(),
        &me.owner(),
        id,
        input.expected_version,
        &input.role,
    )
    .await
    .map_err(refusal)?;
    ok(json!({ "role": role.json(), "people": people }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Version {
    expected_version: i32,
}

async fn archive_role(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    bytes: Bytes,
) -> Answer {
    let me = acting(&state, &headers).await?;
    let input: Version = body(&bytes)?;
    roles::archive(
        &me.registry,
        me.ctx.tenant_id(),
        &me.owner(),
        id,
        input.expected_version,
    )
    .await
    .map_err(refusal)?;
    ok(json!({ "archived": id }))
}

// --- duties -----------------------------------------------------------------

async fn duty_conflicts(State(state): State<AppState>, headers: HeaderMap) -> Answer {
    let (registry, ctx) = wire::resolve(&state, &headers).await?;
    if !ctx.has_capability(capability::AUDIT_READ) {
        owner(&ctx)?;
    }
    ok(duties::report(&registry, ctx.tenant_id(), ctx.entity_id())
        .await
        .map_err(refusal)?)
}

// --- exports ----------------------------------------------------------------

async fn list_exports(State(state): State<AppState>, headers: HeaderMap) -> Answer {
    let me = acting(&state, &headers).await?;
    let items = exports::list(&me.registry, &me.ctx)
        .await
        .map_err(refusal)?;
    ok(json!({ "items": items, "keep_days": exports::KEEP_DAYS }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RequestExport {
    kind: String,
    #[serde(default)]
    from: Option<NaiveDate>,
    #[serde(default)]
    to: Option<NaiveDate>,
}

fn no_file_store() -> ApiErr {
    ApiErr::new(
        "FEATURE_UNAVAILABLE",
        "file_storage_not_configured",
        "ask the server's administrator to set up file storage",
    )
}

async fn request_export(State(state): State<AppState>, headers: HeaderMap, bytes: Bytes) -> Answer {
    let me = acting(&state, &headers).await?;
    let input: RequestExport = body(&bytes)?;
    let kind = exports::Kind::parse(&input.kind)
        .ok_or_else(|| ApiErr::invalid_field("kind", "expected audit or workspace"))?;
    if state.media_backend.is_none() {
        return Err(no_file_store());
    }
    let made = exports::request(&me.registry, &me.ctx, me.id, kind, input.from, input.to)
        .await
        .map_err(refusal)?;
    created(json!({ "export": made }))
}

async fn download_export(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((id, name)): Path<(Uuid, String)>,
) -> Answer {
    let me = acting(&state, &headers).await?;
    let media = state.media_backend.as_ref().ok_or_else(no_file_store)?;
    let kind = if name.ends_with(".json") {
        "application/json"
    } else {
        "application/zip"
    };
    let bytes = exports::download(&me.registry, &me.ctx, media, id, name.clone())
        .await
        .map_err(refusal)?;
    Ok((
        [
            (header::CONTENT_TYPE, kind.to_string()),
            // The name matched one of ours, which hold no quote.
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{name}\""),
            ),
            (header::CACHE_CONTROL, "no-store".to_string()),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
        ],
        bytes,
    )
        .into_response())
}

// --- keys -------------------------------------------------------------------

async fn list_keys(State(state): State<AppState>, headers: HeaderMap) -> Answer {
    let me = acting(&state, &headers).await?;
    ok(api_keys::list(&me.registry, me.ctx.tenant_id())
        .await
        .map_err(refusal)?)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateKey {
    name: String,
    capabilities: Vec<String>,
    #[serde(default)]
    expires_in_days: Option<i64>,
}

async fn create_key(State(state): State<AppState>, headers: HeaderMap, bytes: Bytes) -> Answer {
    let me = acting(&state, &headers).await?;
    let input: CreateKey = body(&bytes)?;
    let made = api_keys::create(
        &me.registry,
        me.ctx.tenant_id(),
        me.ctx.entity_id(),
        &me.owner(),
        &input.name,
        &input.capabilities,
        input.expires_in_days,
    )
    .await
    .map_err(refusal)?;
    // The key itself: shown once.
    created(json!({ "api_key": made.view, "key": made.key }))
}

async fn revoke_key(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Answer {
    let me = acting(&state, &headers).await?;
    api_keys::revoke(&me.registry, me.ctx.tenant_id(), &me.owner(), id)
        .await
        .map_err(refusal)?;
    ok(json!({ "revoked": id }))
}

// --- webhooks ---------------------------------------------------------------

async fn list_webhooks(State(state): State<AppState>, headers: HeaderMap) -> Answer {
    let me = acting(&state, &headers).await?;
    ok(webhooks::list(&me.registry, &me.ctx)
        .await
        .map_err(refusal)?)
}

async fn add_webhook(State(state): State<AppState>, headers: HeaderMap, bytes: Bytes) -> Answer {
    let me = acting(&state, &headers).await?;
    let (made, secret) = webhooks::add(&me.registry, &me.ctx, me.id, body(&bytes)?)
        .await
        .map_err(refusal)?;
    // The signing secret: shown once.
    created(json!({ "webhook": made, "secret": secret }))
}

async fn change_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    bytes: Bytes,
) -> Answer {
    let me = acting(&state, &headers).await?;
    let changed = webhooks::change(&me.registry, &me.ctx, id, body(&bytes)?)
        .await
        .map_err(refusal)?;
    ok(json!({ "webhook": changed }))
}

async fn remove_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Answer {
    let me = acting(&state, &headers).await?;
    webhooks::remove(&me.registry, &me.ctx, id)
        .await
        .map_err(refusal)?;
    ok(json!({ "removed": id }))
}

async fn test_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Answer {
    let me = acting(&state, &headers).await?;
    let delivery = webhooks::test(&me.registry, &me.ctx, id)
        .await
        .map_err(refusal)?;
    created(json!({ "delivery_id": delivery }))
}

#[derive(Deserialize)]
struct DeliveryQuery {
    webhook_id: Option<Uuid>,
    state: Option<String>,
    limit: Option<String>,
    cursor: Option<String>,
}

async fn list_deliveries(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<DeliveryQuery>,
) -> Answer {
    let me = acting(&state, &headers).await?;
    let page = page::parse_page(query.limit.as_deref(), query.cursor.as_deref())
        .map_err(|_| ApiErr::invalid("limit or cursor is not usable"))?;
    ok(webhooks::deliveries(
        &me.registry,
        &me.ctx,
        webhooks::Narrow {
            endpoint: query.webhook_id,
            state: query.state,
            limit: page.limit,
            after: page.after,
        },
    )
    .await
    .map_err(refusal)?)
}

async fn read_delivery(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Answer {
    let me = acting(&state, &headers).await?;
    ok(webhooks::read_delivery(&me.registry, &me.ctx, id)
        .await
        .map_err(refusal)?)
}

async fn resend(State(state): State<AppState>, headers: HeaderMap, Path(id): Path<Uuid>) -> Answer {
    let me = acting(&state, &headers).await?;
    webhooks::resend(&me.registry, &me.ctx, id)
        .await
        .map_err(refusal)?;
    ok(json!({ "queued": id }))
}
