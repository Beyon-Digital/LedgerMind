//! `/api/v2/firm/*`: the routes of the firm module. Each one acts as the
//! signed-in person, never as a workspace: a firm sits above workspaces. The
//! two routes a workspace's owner uses name the workspace in the path.

use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, post, put},
    Json, Router,
};
use serde::Deserialize;
use serde_json::json;
use std::collections::HashMap;
use std::sync::Arc;
use uuid::Uuid;

use super::LinkKind;
use crate::db::DbRegistry;
use crate::errors::AuthError;
use crate::workspaces::http::{auth_error, error, external_identity};
use crate::workspaces::WorkspaceError;
use crate::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v2/firm/firms", get(list_firms).post(create_firm))
        .route(
            "/api/v2/firm/firms/{firm}/clients",
            get(list_clients).post(attach_own),
        )
        .route(
            "/api/v2/firm/firms/{firm}/clients/{tenant}",
            delete(end_client).patch(set_highest_role),
        )
        .route(
            "/api/v2/firm/firms/{firm}/clients/{tenant}/assignments",
            get(list_assignments),
        )
        .route(
            "/api/v2/firm/firms/{firm}/clients/{tenant}/assignments/{user}",
            put(assign).delete(unassign),
        )
        .route(
            "/api/v2/firm/firms/{firm}/clients/{tenant}/roles",
            get(list_custom_roles),
        )
        .route("/api/v2/firm/firms/{firm}/inbox", get(inbox))
        .route("/api/v2/firm/firms/{firm}/members", get(list_members))
        .route(
            "/api/v2/firm/firms/{firm}/members/{user}",
            delete(remove_member).patch(change_member_role),
        )
        .route(
            "/api/v2/firm/firms/{firm}/links",
            get(list_links).post(create_link),
        )
        .route(
            "/api/v2/firm/firms/{firm}/links/{link}",
            delete(revoke_link),
        )
        .route("/api/v2/firm/member-links/{token}/accept", post(join_firm))
        .route("/api/v2/firm/client-links/{token}", get(client_link))
        .route(
            "/api/v2/firm/client-links/{token}/accept",
            post(attach_with_link),
        )
        .route(
            "/api/v2/firm/workspaces/{tenant}/firms",
            get(firms_of_workspace),
        )
}

/// The signed-in person and the catalog, or the refusal to send.
async fn caller(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<(Uuid, String, Arc<DbRegistry>), Response> {
    let (identity, issuer) = external_identity(state, headers).await?;
    // Firms group cloud workspaces: the local runtime has one workspace on
    // this computer and nothing to group.
    if state.local.is_some() {
        return Err(error(WorkspaceError::NotFound));
    }
    let registry = state.registry.clone().ok_or_else(|| {
        auth_error(AuthError::ServerMisconfiguration(
            "auth data plane is not configured",
        ))
    })?;
    Ok((identity, issuer, registry))
}

fn answer<T: serde::Serialize>(status: StatusCode, result: Result<T, WorkspaceError>) -> Response {
    match result {
        Ok(value) => (status, Json(value)).into_response(),
        Err(refusal) => error(refusal),
    }
}

fn done(result: Result<(), WorkspaceError>) -> Response {
    match result {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(refusal) => error(refusal),
    }
}

macro_rules! caller {
    ($state:expr, $headers:expr) => {
        match caller(&$state, &$headers).await {
            Ok(value) => value,
            Err(response) => return response,
        }
    };
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct NewFirm {
    name: String,
}

async fn create_firm(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<NewFirm>,
) -> Response {
    let (me, issuer, registry) = caller!(state, headers);
    answer(
        StatusCode::CREATED,
        super::create_firm(&registry, me, &issuer, &body.name).await,
    )
}

async fn list_firms(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let (me, _, registry) = caller!(state, headers);
    answer(
        StatusCode::OK,
        super::firms_for(&registry, me)
            .await
            .map(|firms| json!({ "firms": firms })),
    )
}

async fn list_clients(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(firm): Path<Uuid>,
) -> Response {
    let (me, _, registry) = caller!(state, headers);
    answer(
        StatusCode::OK,
        super::clients(&registry, firm, me)
            .await
            .map(|clients| json!({ "clients": clients })),
    )
}

/// `GET /api/v2/firm/firms/{firm}/inbox?limit=&cursor=`: what waits for the
/// caller across the firm's clients they can open, newest first. Answers
/// `{items, next_cursor, count}`; each item is a `workflow/needs_you` item
/// with the `workspace` it belongs to.
async fn inbox(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(firm): Path<Uuid>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let (me, _, registry) = caller!(state, headers);
    let limit = match query.get("limit").map(|raw| raw.parse::<usize>()) {
        None => super::inbox::DEFAULT_PAGE,
        Some(Ok(limit)) if (1..=super::inbox::MAX_PAGE).contains(&limit) => limit,
        Some(_) => return error(WorkspaceError::Invalid("limit must be 1 to 100")),
    };
    let cursor = match query
        .get("cursor")
        .map(|raw| super::inbox::Cursor::parse(raw.as_str()))
    {
        None => None,
        Some(Some(cursor)) => Some(cursor),
        Some(None) => return error(WorkspaceError::Invalid("cursor is malformed")),
    };
    answer(
        StatusCode::OK,
        super::inbox::inbox(&registry, firm, me, limit, cursor.as_ref()).await,
    )
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct OwnClient {
    tenant_id: Uuid,
}

async fn attach_own(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(firm): Path<Uuid>,
    Json(body): Json<OwnClient>,
) -> Response {
    let (me, _, registry) = caller!(state, headers);
    answer(
        StatusCode::CREATED,
        super::attach_own(&registry, me, firm, body.tenant_id).await,
    )
}

async fn end_client(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((firm, tenant)): Path<(Uuid, Uuid)>,
) -> Response {
    let (me, _, registry) = caller!(state, headers);
    done(
        super::end_client(&registry, me, firm, tenant)
            .await
            .map(|_| ()),
    )
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct HighestRole {
    highest_role: String,
}

async fn set_highest_role(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((firm, tenant)): Path<(Uuid, Uuid)>,
    Json(body): Json<HighestRole>,
) -> Response {
    let (me, _, registry) = caller!(state, headers);
    answer(
        StatusCode::OK,
        super::set_highest_role(&registry, me, firm, tenant, &body.highest_role)
            .await
            .map(|lowered| json!({ "assignments_lowered": lowered })),
    )
}

async fn list_assignments(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((firm, tenant)): Path<(Uuid, Uuid)>,
) -> Response {
    let (me, _, registry) = caller!(state, headers);
    answer(
        StatusCode::OK,
        super::assignments(&registry, firm, me, tenant)
            .await
            .map(|people| json!({ "assignments": people })),
    )
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Role {
    role: String,
}

/// One of the two: a built-in role, or a role the client's workspace defined.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Assignment {
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    custom_role_id: Option<Uuid>,
}

async fn assign(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((firm, tenant, user)): Path<(Uuid, Uuid, Uuid)>,
    Json(body): Json<Assignment>,
) -> Response {
    let (me, _, registry) = caller!(state, headers);
    done(match (body.role, body.custom_role_id) {
        (Some(role), None) => super::assign(&registry, me, firm, tenant, user, &role).await,
        (None, Some(id)) => super::assign_custom(&registry, me, firm, tenant, user, id).await,
        _ => Err(super::FirmError::Invalid(
            "give either role or custom_role_id",
        )),
    })
}

async fn list_custom_roles(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((firm, tenant)): Path<(Uuid, Uuid)>,
) -> Response {
    let (me, _, registry) = caller!(state, headers);
    answer(
        StatusCode::OK,
        super::custom_roles(&registry, me, firm, tenant)
            .await
            .map(|roles| json!({ "roles": roles })),
    )
}

async fn unassign(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((firm, tenant, user)): Path<(Uuid, Uuid, Uuid)>,
) -> Response {
    let (me, _, registry) = caller!(state, headers);
    done(super::unassign(&registry, me, firm, tenant, user).await)
}

async fn list_members(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(firm): Path<Uuid>,
) -> Response {
    let (me, _, registry) = caller!(state, headers);
    answer(
        StatusCode::OK,
        super::members(&registry, firm, me)
            .await
            .map(|members| json!({ "members": members })),
    )
}

async fn change_member_role(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((firm, user)): Path<(Uuid, Uuid)>,
    Json(body): Json<Role>,
) -> Response {
    let (me, _, registry) = caller!(state, headers);
    done(super::change_member_role(&registry, firm, me, user, &body.role).await)
}

async fn remove_member(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((firm, user)): Path<(Uuid, Uuid)>,
) -> Response {
    let (me, _, registry) = caller!(state, headers);
    done(super::remove_member(&registry, firm, me, user).await)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct NewLink {
    /// `MEMBER` (with `firm_role`) or `CLIENT`.
    kind: String,
    firm_role: Option<String>,
    note: Option<String>,
    ttl_hours: Option<i64>,
}

async fn create_link(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(firm): Path<Uuid>,
    Json(body): Json<NewLink>,
) -> Response {
    let (me, _, registry) = caller!(state, headers);
    let kind = match (body.kind.as_str(), body.firm_role.as_deref()) {
        ("MEMBER", Some(firm_role)) => LinkKind::Member { firm_role },
        ("CLIENT", None) => LinkKind::Client,
        _ => {
            return error(WorkspaceError::Invalid(
                "kind is MEMBER with a firm_role, or CLIENT without one",
            ))
        }
    };
    answer(
        StatusCode::CREATED,
        super::create_link(&registry, firm, me, kind, body.note, body.ttl_hours)
            .await
            // The token is returned once, here, and never again.
            .map(|created| json!({ "link": created.link, "token": created.token })),
    )
}

/// The links that can still be used. The token of a link is given once, when
/// it is created, and is not in this list.
async fn list_links(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(firm): Path<Uuid>,
) -> Response {
    let (me, _, registry) = caller!(state, headers);
    answer(
        StatusCode::OK,
        super::links(&registry, firm, me)
            .await
            .map(|links| json!({ "links": links })),
    )
}

async fn revoke_link(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((firm, link)): Path<(Uuid, Uuid)>,
) -> Response {
    let (me, _, registry) = caller!(state, headers);
    done(super::revoke_link(&registry, firm, me, link).await)
}

async fn join_firm(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(token): Path<String>,
) -> Response {
    let (me, issuer, registry) = caller!(state, headers);
    answer(
        StatusCode::OK,
        super::join_firm(&registry, me, &issuer, &token).await,
    )
}

async fn client_link(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(token): Path<String>,
) -> Response {
    let (_, _, registry) = caller!(state, headers);
    answer(
        StatusCode::OK,
        super::client_link_firm(&registry, &token).await,
    )
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Attach {
    tenant_id: Uuid,
    highest_role: String,
}

async fn attach_with_link(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(token): Path<String>,
    Json(body): Json<Attach>,
) -> Response {
    let (me, _, registry) = caller!(state, headers);
    answer(
        StatusCode::CREATED,
        super::attach_with_link(&registry, me, body.tenant_id, &token, &body.highest_role).await,
    )
}

async fn firms_of_workspace(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(tenant): Path<Uuid>,
) -> Response {
    let (me, _, registry) = caller!(state, headers);
    answer(
        StatusCode::OK,
        super::firms_of_workspace(&registry, me, tenant)
            .await
            .map(|firms| json!({ "firms": firms })),
    )
}
