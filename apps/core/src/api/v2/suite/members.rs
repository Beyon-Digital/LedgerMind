//! Team access routes (usable-core decision 3), over `workspaces::members`.
//!
//! These are catalog operations, not tenant commands, so they are plain
//! authenticated routes rather than `wire::command` ops. Each one:
//! * resolves the caller's entity through `wire::resolve` (no bare ids),
//! * requires `entity:manage` (owners) and a human principal,
//! * passes only the caller's own entity and the scopes they hold to the module,
//!   which refuses to grant more than the grantor has.
//!
//! The raw invite token is returned once, by `POST invite-links`, and is not
//! stored or listed again.

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::api::v2::wire::{self, ApiErr};
use crate::finance::authorization::ResolvedExecutionContext;
use crate::workspaces::members::{self, Access, INVITABLE_ROLES};
use crate::workspaces::{WorkspaceError, OWNER_SCOPES};
use crate::AppState;

pub static READS: &[(&str, &str, &str)] = &[
    ("identity", "members", "/api/v2/finance/identity/members"),
    (
        "identity",
        "invite-links",
        "/api/v2/finance/identity/invite-links",
    ),
];

fn map_err(e: WorkspaceError) -> ApiErr {
    match e {
        WorkspaceError::Invalid(reason) => ApiErr::invalid(reason),
        WorkspaceError::Conflict(reason) => {
            ApiErr::new("VERSION_CONFLICT", reason, "reload and retry")
        }
        WorkspaceError::Forbidden => ApiErr::new(
            "FORBIDDEN",
            "not_allowed",
            "ask an owner who holds that access",
        ),
        WorkspaceError::Refused { message, .. } => {
            ApiErr::new("FORBIDDEN", message, "ask an owner who holds that access")
        }
        WorkspaceError::NotFound => ApiErr::new(
            "RESOURCE_NOT_FOUND",
            "not_found",
            "check the identifier and retry",
        ),
        WorkspaceError::Storage => ApiErr::dependency("workspace_storage"),
    }
}

/// The acting owner and the scopes they hold (a grantor may not exceed them).
fn admin(ctx: &ResolvedExecutionContext) -> Result<(Uuid, Vec<String>), ApiErr> {
    if !ctx.has_capability("entity:manage") {
        return Err(ApiErr::new(
            "FORBIDDEN",
            "capability:entity:manage",
            "ask a workspace owner",
        ));
    }
    if ctx.principal().kind_str() != "USER" {
        return Err(ApiErr::new(
            "FORBIDDEN",
            "user_principal_required",
            "sign in as a person",
        ));
    }
    // An owner, not whoever holds the capability: a custom role with
    // `entity:manage` could otherwise invite somebody above itself.
    if !ctx.is_owner() {
        return Err(ApiErr::new(
            "FORBIDDEN",
            "owner_required",
            "ask a workspace owner",
        ));
    }
    let scopes = OWNER_SCOPES
        .iter()
        .filter(|s| ctx.has_scope(s))
        .map(|s| s.to_string())
        .collect();
    Ok((ctx.principal().id(), scopes))
}

/// A built-in role with optional scopes, or a role the workspace defined.
fn access(
    role: Option<String>,
    custom_role_id: Option<Uuid>,
    scopes: Option<Vec<String>>,
) -> Result<Access, ApiErr> {
    match (role, custom_role_id, scopes) {
        (Some(role), None, scopes) => Ok(Access::BuiltIn { role, scopes }),
        (None, Some(id), None) => Ok(Access::Custom(id)),
        (None, Some(_), Some(_)) => Err(ApiErr::invalid_field(
            "scopes",
            "a custom role brings its own scopes",
        )),
        _ => Err(ApiErr::invalid("give either role or custom_role_id")),
    }
}

macro_rules! admin_ctx {
    ($state:expr, $headers:expr) => {{
        let (registry, ctx) = match wire::resolve(&$state, &$headers).await {
            Ok(v) => v,
            Err(e) => return e.into_response(),
        };
        let (actor, scopes) = match admin(&ctx) {
            Ok(v) => v,
            Err(e) => return e.into_response(),
        };
        (registry, ctx, actor, scopes)
    }};
}

async fn list_members(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let (registry, ctx, actor, _) = admin_ctx!(state, headers);
    match members::list_members(&registry, ctx.tenant_id(), ctx.entity_id(), actor).await {
        Ok(items) => wire::ok_json(json!({ "ok": true, "data": { "items": items } })),
        Err(e) => map_err(e).into_response(),
    }
}

async fn list_links(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let (registry, ctx, _, _) = admin_ctx!(state, headers);
    match members::list_links(&registry, ctx.tenant_id()).await {
        Ok(items) => wire::ok_json(json!({
            "ok": true,
            "data": { "items": items, "invitable_roles": INVITABLE_ROLES }
        })),
        Err(e) => map_err(e).into_response(),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateLink {
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    custom_role_id: Option<Uuid>,
    #[serde(default)]
    scopes: Option<Vec<String>>,
    #[serde(default)]
    note: Option<String>,
    #[serde(default)]
    ttl_hours: Option<i64>,
}

/// Creates a single-use link. Not idempotent by design: each call is a new link.
async fn create_link(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<CreateLink>,
) -> Response {
    let (registry, ctx, actor, scopes) = admin_ctx!(state, headers);
    let access = match access(body.role, body.custom_role_id, body.scopes) {
        Ok(access) => access,
        Err(e) => return e.into_response(),
    };
    match members::invite(
        &registry,
        ctx.tenant_id(),
        actor,
        &scopes,
        &access,
        body.note,
        body.ttl_hours,
    )
    .await
    {
        Ok(created) => wire::ok_json(json!({
            "ok": true,
            "data": {
                "link": created.link,
                // Shown once. The web app builds the join URL from it.
                "token": created.token,
            }
        })),
        Err(e) => map_err(e).into_response(),
    }
}

async fn revoke_link(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(link_id): Path<Uuid>,
) -> Response {
    let (registry, ctx, actor, _) = admin_ctx!(state, headers);
    match members::revoke_link(&registry, ctx.tenant_id(), actor, link_id).await {
        Ok(()) => wire::ok_json(json!({ "ok": true, "data": { "revoked": link_id } })),
        Err(e) => map_err(e).into_response(),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ChangeRole {
    expected_version: i32,
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    custom_role_id: Option<Uuid>,
    #[serde(default)]
    scopes: Option<Vec<String>>,
}

async fn change_role(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(membership_id): Path<Uuid>,
    Json(body): Json<ChangeRole>,
) -> Response {
    let (registry, ctx, actor, scopes) = admin_ctx!(state, headers);
    let access = match access(body.role, body.custom_role_id, body.scopes) {
        Ok(access) => access,
        Err(e) => return e.into_response(),
    };
    match members::change_access(
        &registry,
        ctx.tenant_id(),
        ctx.entity_id(),
        actor,
        &scopes,
        membership_id,
        body.expected_version,
        &access,
    )
    .await
    {
        Ok(()) => wire::ok_json(json!({ "ok": true, "data": { "membership_id": membership_id } })),
        Err(e) => map_err(e).into_response(),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EndMember {
    expected_version: i32,
}

async fn end_member(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(membership_id): Path<Uuid>,
    Json(body): Json<EndMember>,
) -> Response {
    let (registry, ctx, actor, _) = admin_ctx!(state, headers);
    match members::end_member(
        &registry,
        ctx.tenant_id(),
        ctx.entity_id(),
        actor,
        membership_id,
        body.expected_version,
    )
    .await
    {
        Ok(()) => wire::ok_json(json!({ "ok": true, "data": { "membership_id": membership_id } })),
        Err(e) => map_err(e).into_response(),
    }
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v2/finance/identity/members", get(list_members))
        .route(
            "/api/v2/finance/identity/invite-links",
            get(list_links).post(create_link),
        )
        .route(
            "/api/v2/finance/identity/invite-links/{link_id}/revoke",
            post(revoke_link),
        )
        .route(
            "/api/v2/finance/identity/members/{membership_id}/role",
            post(change_role),
        )
        .route(
            "/api/v2/finance/identity/members/{membership_id}/end",
            post(end_member),
        )
}
