use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use uuid::Uuid;

use super::{CreateWorkspace, Preferences, WorkspaceError};
use crate::{auth, errors::AuthError, AppState};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/auth/workspaces", post(create_workspace))
        .route("/auth/workspaces/{id}", get(workspace_status))
        .route("/auth/invitations/{token}/accept", post(accept_invitation))
        .route(
            "/api/v1/preferences",
            get(get_preferences).put(update_preferences),
        )
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PreferenceUpdate {
    #[serde(flatten)]
    preferences: Preferences,
    expected_version: i32,
}

fn error(error: WorkspaceError) -> Response {
    let message = error.to_string();
    let (status, code) = match &error {
        WorkspaceError::Invalid(_) => (StatusCode::BAD_REQUEST, "BAD_USER_INPUT"),
        WorkspaceError::Conflict(_) => (StatusCode::CONFLICT, "CONFLICT"),
        WorkspaceError::Forbidden => (StatusCode::FORBIDDEN, "FORBIDDEN"),
        WorkspaceError::NotFound => (StatusCode::NOT_FOUND, "NOT_FOUND"),
        WorkspaceError::Storage => (StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL_ERROR"),
    };
    (
        status,
        Json(serde_json::json!({ "error": { "code": code, "message": message } })),
    )
        .into_response()
}

fn auth_error(error: AuthError) -> Response {
    let message = error.to_string();
    let (status, code) = match &error {
        AuthError::Unauthorized(_) => (StatusCode::UNAUTHORIZED, "UNAUTHENTICATED"),
        AuthError::Forbidden(_) => (StatusCode::FORBIDDEN, "FORBIDDEN"),
        AuthError::ServerMisconfiguration(_) => {
            (StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL_ERROR")
        }
    };
    (
        status,
        Json(serde_json::json!({ "error": { "code": code, "message": message } })),
    )
        .into_response()
}

fn bearer(headers: &HeaderMap) -> Result<String, AuthError> {
    headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .ok_or(AuthError::Unauthorized("missing bearer token"))
}

async fn external_identity(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<(Uuid, String), Response> {
    // Missing credentials are a client error even when the process is not
    // configured with the canonical verifier. This keeps the REST perimeter
    // honest (401 for an anonymous request, 500 only for a configured server
    // that cannot verify a supplied token).
    let token = bearer(headers).map_err(auth_error)?;
    // Local mode: the HS256 session token resolves to the fixed owner
    // identity — the workspace rows carry the `local` issuer.
    if let Some(local) = state.local.as_deref() {
        let secret = std::env::var(auth::JWT_SIGNING_SECRET_ENV).unwrap_or_default();
        let _ctx = crate::local::resolve_local_context(&token, &secret).map_err(|e| {
            auth_error(match e {
                crate::errors::AuthError::ServerMisconfiguration(m) => {
                    crate::errors::AuthError::ServerMisconfiguration(m)
                }
                _ => crate::errors::AuthError::Unauthorized("invalid or expired token"),
            })
        })?;
        let id = Uuid::parse_str(&local.user_id).map_err(|_| {
            auth_error(AuthError::ServerMisconfiguration(
                "local user id is malformed",
            ))
        })?;
        return Ok((id, local.issuer.clone()));
    }
    let verifier = state.auth_verifier.as_ref().ok_or_else(|| {
        auth_error(AuthError::ServerMisconfiguration(
            "canonical auth is required for workspace creation",
        ))
    })?;
    let user = verifier
        .verify(&token)
        .await
        .map_err(|_| auth_error(AuthError::Unauthorized("invalid or expired token")))?;
    let id = Uuid::parse_str(user.central_identity_id())
        .map_err(|_| auth_error(AuthError::Unauthorized("malformed bearer subject")))?;
    Ok((
        id,
        std::env::var(auth::AUTH_SERVICE_ISSUER_ENV).unwrap_or_else(|_| "external".to_owned()),
    ))
}

async fn tenant_context(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<auth::TenantContext, Response> {
    // Parse the bearer first so anonymous requests consistently receive 401;
    // a missing database is a server configuration failure only after a
    // caller has presented credentials.
    let token = bearer(headers).map_err(auth_error)?;
    let registry = state.registry.as_ref().ok_or_else(|| {
        auth_error(AuthError::ServerMisconfiguration(
            "auth data plane is not configured",
        ))
    })?;
    // Local mode: the session token IS the tenant context — no external
    // verifier or catalog membership lookup applies.
    if state.local.is_some() {
        let secret = std::env::var(auth::JWT_SIGNING_SECRET_ENV).unwrap_or_default();
        return crate::local::resolve_local_context(&token, &secret)
            .map_err(|_| auth_error(AuthError::Unauthorized("invalid or expired token")));
    }
    let verifier = state.auth_verifier.as_ref().ok_or_else(|| {
        auth_error(AuthError::ServerMisconfiguration(
            "canonical auth is required",
        ))
    })?;
    let requested = headers
        .get(auth::TENANT_CONTEXT_HEADER)
        .and_then(|value| value.to_str().ok());
    auth::resolve_external_tenant_context(verifier, registry, &token, requested)
        .await
        .map_err(auth_error)
}

async fn create_workspace(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<CreateWorkspace>,
) -> Response {
    let (owner, issuer) = match external_identity(&state, &headers).await {
        Ok(value) => value,
        Err(response) => return response,
    };
    // Local mode is single-tenant: sessions always resolve to the tenant
    // provisioned at boot, so a second workspace would be unreachable.
    if state.local.is_some() {
        return error(WorkspaceError::Invalid(
            "the local runtime is single-tenant — the workspace provisioned at boot is already active",
        ));
    }
    let Some(registry) = state.registry.as_ref() else {
        return auth_error(AuthError::ServerMisconfiguration(
            "auth data plane is not configured",
        ));
    };
    let Some(key) = headers
        .get("idempotency-key")
        .and_then(|value| value.to_str().ok())
    else {
        return error(WorkspaceError::Invalid(
            "Idempotency-Key header is required",
        ));
    };
    match super::provision(registry, owner, &issuer, key, request).await {
        Ok(workspace) => (StatusCode::CREATED, Json(workspace)).into_response(),
        Err(error_value) => error(error_value),
    }
}

async fn workspace_status(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Response {
    let (owner, _) = match external_identity(&state, &headers).await {
        Ok(value) => value,
        Err(response) => return response,
    };
    let Some(registry) = state.registry.as_ref() else {
        return auth_error(AuthError::ServerMisconfiguration(
            "auth data plane is not configured",
        ));
    };
    match super::status(registry, owner, id).await {
        Ok(workspace) => Json(workspace).into_response(),
        Err(error_value) => error(error_value),
    }
}

async fn get_preferences(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let context = match tenant_context(&state, &headers).await {
        Ok(value) => value,
        Err(response) => return response,
    };
    let Some(registry) = state.registry.as_ref() else {
        return auth_error(AuthError::ServerMisconfiguration(
            "auth data plane is not configured",
        ));
    };
    if !context
        .scopes
        .iter()
        .any(|scope| scope == "workspace:read" || scope == "workspace:*")
    {
        return auth_error(AuthError::Forbidden("missing workspace:read scope"));
    }
    match super::preferences(registry, &context, None).await {
        Ok(value) => Json(value).into_response(),
        Err(error_value) => error(error_value),
    }
}

async fn update_preferences(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<PreferenceUpdate>,
) -> Response {
    let context = match tenant_context(&state, &headers).await {
        Ok(value) => value,
        Err(response) => return response,
    };
    let Some(registry) = state.registry.as_ref() else {
        return auth_error(AuthError::ServerMisconfiguration(
            "auth data plane is not configured",
        ));
    };
    if !context
        .scopes
        .iter()
        .any(|scope| scope == "workspace:write" || scope == "workspace:*")
    {
        return auth_error(AuthError::Forbidden("missing workspace:write scope"));
    }
    match super::preferences(
        registry,
        &context,
        Some((request.preferences, request.expected_version)),
    )
    .await
    {
        Ok(value) => Json(value).into_response(),
        Err(error_value) => error(error_value),
    }
}

async fn accept_invitation(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(token): Path<String>,
) -> Response {
    let (identity, issuer) = match external_identity(&state, &headers).await {
        Ok(value) => value,
        Err(response) => return response,
    };
    let Some(registry) = state.registry.as_ref() else {
        return auth_error(AuthError::ServerMisconfiguration(
            "auth data plane is not configured",
        ));
    };
    match super::accept_invitation(registry, identity, &issuer, &token).await {
        Ok(workspace) => Json(workspace).into_response(),
        Err(error_value) => error(error_value),
    }
}
