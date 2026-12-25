//! Loopback HTTP surface for local mode.
//!
//! Mounted by [`crate::app_router_local`] — routes exist only when
//! `AppState.local` is populated:
//!
//! * `POST /api/v1/local/session` — mint the 12h HS256 session token the SPA
//!   stores as its bearer. Needs this launch's secret in
//!   `x-ledgermind-launch` (ADR-0016 §6): reaching the port proves nothing.
//! * `POST /api/v1/local/mcp-session` — the same for MCP, with the MCP secret,
//!   only while MCP access is on; the token opens `/mcp` only.
//! * `POST /api/v1/local/mcp-access` — turn MCP access on or off.
//! * `GET /api/v1/local/status` — runtime health: data dir, tenant, whether
//!   cloud inference is connected, whether OCR models are bundled.
//! * `POST /api/v1/local/cloud/connect` + `.../disconnect` — persist the
//!   cloud access token (`<data>/cloud-session.json`, 0600, see
//!   [`super::tokens`]) and live-rebind the copilot LM to the hosted provider.
//!   Inference is the only egress.
//! * `POST /api/v1/local/cloud/sign-in` — finish a browser sign-in: exchange
//!   its one-time code here, so no token reaches the page.
//! * `GET /runtime-config.json` — SPA runtime config (same-origin API,
//!   `desktop: true`, cloud-login issuer details when configured).
//! * `POST /mcp` — bearer-gated single-shot MCP JSON-RPC (Streamable-HTTP
//!   style) for agentic harnesses; `ledgermind-mcp` mints an MCP token first
//!   and attaches it.
//! * Fallback — static SPA serving from the resolved web dir with
//!   client-route fallback to `index.html`.

use axum::{
    body::Body,
    extract::{rejection::JsonRejection, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::json;

use crate::{auth, mcp, AppState};

use super::launch::{self, LAUNCH_HEADER};
use super::{
    CloudSession, LocalContext, CLOUD_BASE_URL_ENV, CLOUD_TOKEN_ENV, LOCAL_AUTH_AUDIENCE_ENV,
    LOCAL_AUTH_CLIENT_ID_ENV, LOCAL_AUTH_ISSUER_ENV,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .merge(super::gmail::router())
        .route("/api/v1/local/session", post(local_session))
        .route("/api/v1/local/session/renew", post(renew_session))
        .route("/api/v1/local/workspaces", get(list_workspaces))
        .route("/api/v1/local/mcp-session", post(mcp_session))
        .route("/api/v1/local/mcp-access", post(mcp_access))
        .route("/api/v1/local/status", get(local_status))
        .route("/api/v1/local/cloud/connect", post(cloud_connect))
        .route("/api/v1/local/cloud/sign-in", post(cloud_sign_in))
        .route("/api/v1/local/cloud/disconnect", post(cloud_disconnect))
        .route("/runtime-config.json", get(runtime_config))
        .route("/mcp", post(mcp_http))
}

fn local_ctx(state: &AppState) -> Option<&LocalContext> {
    state.local.as_deref()
}

fn err(status: StatusCode, message: impl Into<String>) -> Response {
    error_response(status, status_code_label(status), message.into())
}

fn status_code_label(status: StatusCode) -> &'static str {
    match status {
        StatusCode::BAD_REQUEST => "BAD_USER_INPUT",
        StatusCode::UNAUTHORIZED => "UNAUTHENTICATED",
        StatusCode::FORBIDDEN => "FORBIDDEN",
        StatusCode::NOT_FOUND => "NOT_FOUND",
        StatusCode::SERVICE_UNAVAILABLE => "SERVICE_UNAVAILABLE",
        _ => "INTERNAL_ERROR",
    }
}

fn error_response(status: StatusCode, code: &'static str, message: String) -> Response {
    (
        status,
        Json(json!({"error": {"code": code, "message": message}})),
    )
        .into_response()
}

/// Refuse a request that did not arrive under a loopback host name.
fn require_loopback_host(headers: &HeaderMap) -> Option<Response> {
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    // HTTP/2 and test clients may omit Host; a browser never does.
    if host.is_empty() || launch::is_loopback_host(host) {
        return None;
    }
    Some(err(StatusCode::FORBIDDEN, "not a loopback host"))
}

fn presented_secret(headers: &HeaderMap) -> &str {
    headers
        .get(LAUNCH_HEADER)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
}

/// `POST /api/v1/local/session` → `{token, user_id, tenant_id, expires_in}`,
/// only for a caller that holds this launch's secret.
async fn local_session(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let Some(local) = local_ctx(&state) else {
        return err(StatusCode::NOT_FOUND, "local mode is not active");
    };
    if let Some(r) = require_loopback_host(&headers) {
        return r;
    }
    if !local.auth.launch_matches(presented_secret(&headers)) {
        return err(StatusCode::UNAUTHORIZED, "launch secret required");
    }
    let secret = match std::env::var(auth::JWT_SIGNING_SECRET_ENV) {
        Ok(s) if !s.is_empty() => s,
        _ => {
            return err(
                StatusCode::INTERNAL_SERVER_ERROR,
                "signing secret unavailable",
            )
        }
    };
    let workspaces = super::workspaces::list_or_boot(state.registry.as_deref(), local).await;
    session_response(
        local,
        super::mint_session_token_for(local, &secret, &workspaces),
    )
}

/// `POST /api/v1/local/session/renew` → a fresh token that reaches every
/// workspace on this computer (call it after creating one). Needs a valid
/// session token.
async fn renew_session(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let Some(local) = local_ctx(&state) else {
        return err(StatusCode::NOT_FOUND, "local mode is not active");
    };
    if let Some(r) = require_local_auth(local, &headers) {
        return r;
    }
    let secret = std::env::var(auth::JWT_SIGNING_SECRET_ENV).unwrap_or_default();
    let workspaces = super::workspaces::list_or_boot(state.registry.as_deref(), local).await;
    session_response(
        local,
        super::mint_session_token_for(local, &secret, &workspaces),
    )
}

/// `GET /api/v1/local/workspaces` → the workspaces on this computer. Every one
/// is `storage: "local"`.
async fn list_workspaces(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let Some(local) = local_ctx(&state) else {
        return err(StatusCode::NOT_FOUND, "local mode is not active");
    };
    if let Some(r) = require_local_auth(local, &headers) {
        return r;
    }
    let workspaces = super::workspaces::list_or_boot(state.registry.as_deref(), local).await;
    Json(json!({
        "workspaces": workspaces.iter().map(|w| json!({
            "tenant_id": w.tenant_id,
            "label": w.label,
            "storage": "local",
        })).collect::<Vec<_>>(),
        "active_tenant_context": local.tenant_id,
    }))
    .into_response()
}

fn session_response(
    local: &LocalContext,
    token: Result<String, jsonwebtoken::errors::Error>,
) -> Response {
    match token {
        Ok(token) => Json(json!({
            "token": token,
            "user_id": local.user_id,
            "tenant_id": local.tenant_id,
            "tenant_label": local.tenant_label,
            "expires_in": 12 * 3600,
        }))
        .into_response(),
        Err(e) => err(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("token sign failed: {e}"),
        ),
    }
}

/// `POST /api/v1/local/mcp-session` → a token for `/mcp` only.
async fn mcp_session(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let Some(local) = local_ctx(&state) else {
        return err(StatusCode::NOT_FOUND, "local mode is not active");
    };
    if let Some(r) = require_loopback_host(&headers) {
        return r;
    }
    let presented = presented_secret(&headers);
    let allowed = local.auth.launch_matches(presented)
        || (launch::mcp_enabled(&local.data_dir) && local.auth.mcp_matches(presented));
    if !allowed {
        return err(
            StatusCode::UNAUTHORIZED,
            "MCP access is off, or its secret is wrong",
        );
    }
    session_response(local, super::mint_mcp_token(local))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct McpAccessBody {
    enabled: bool,
}

/// `POST /api/v1/local/mcp-access` — the signed-in person turns MCP on or off.
async fn mcp_access(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<McpAccessBody>, JsonRejection>,
) -> Response {
    let Some(local) = local_ctx(&state) else {
        return err(StatusCode::NOT_FOUND, "local mode is not active");
    };
    if let Some(r) = require_local_auth(local, &headers) {
        return r;
    }
    // A body that is not the JSON this route takes is answered here, as it was
    // when the bytes were read by hand, and only after the caller is known.
    let Json(body) = match body {
        Ok(body) => body,
        Err(_) => return err(StatusCode::BAD_REQUEST, "request body must be JSON"),
    };
    match local.auth.set_mcp_access(&local.data_dir, body.enabled) {
        Ok(()) => Json(json!({"enabled": body.enabled})).into_response(),
        Err(e) => err(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("could not change MCP access: {e}"),
        ),
    }
}

/// `GET /api/v1/local/status` → runtime inventory for the SPA status card.
/// It leaks local filesystem paths, so it requires the session bearer.
async fn local_status(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let Some(local) = local_ctx(&state) else {
        return err(StatusCode::NOT_FOUND, "local mode is not active");
    };
    if let Some(r) = require_local_auth(local, &headers) {
        return r;
    }
    Json(json!({
        "mode": "local",
        "version": env!("CARGO_PKG_VERSION"),
        "port": local.port,
        "data_dir": local.data_dir,
        "tenant": {
            "tenant_id": local.tenant_id,
            "schema_name": local.schema_name,
            "label": local.tenant_label,
        },
        "cloud": {
            "connected": local.cloud_connected(),
            "expired": local.cloud_expired(),
            "provider": cloud_provider_label(local),
            "model": CloudSession::load(&local.data_dir).map(|s| s.model()),
            "auth_configured": auth_login_configured(),
            "kept_in": if super::tokens::sealed() { "keychain" } else { "file" },
        },
        "ocr": { "models_bundled": ocr_models_available() },
        "mcp_access": launch::mcp_enabled(&local.data_dir),
        "media_root": local.media_root,
    }))
    .into_response()
}

fn cloud_provider_label(local: &LocalContext) -> Option<String> {
    if local.cloud_connected()
        || std::env::var(CLOUD_TOKEN_ENV).is_ok()
        || std::env::var(CLOUD_BASE_URL_ENV).is_ok()
    {
        return Some("hosted".to_string());
    }
    None
}

fn auth_login_configured() -> bool {
    std::env::var(LOCAL_AUTH_ISSUER_ENV).is_ok() && std::env::var(LOCAL_AUTH_CLIENT_ID_ENV).is_ok()
}

/// Whether OCR can actually run in this process — compile-time bundling or a
/// caller-provided `LEDGERMIND_OCR_MODELS_DIR` both count.
fn ocr_models_available() -> bool {
    #[cfg(feature = "ocr")]
    {
        crate::ocr::available()
    }
    #[cfg(not(feature = "ocr"))]
    {
        false
    }
}

/// `/auth/tenants` in local mode: every workspace on this computer, from the
/// catalog, the boot workspace first.
pub async fn local_tenants(
    state: &AppState,
    local: &LocalContext,
    headers: &HeaderMap,
) -> Response {
    // Still requires a valid bearer — the endpoint's contract stays honest
    // even though the loopback perimeter is trusted.
    if let Some(r) = require_local_auth(local, headers) {
        return r;
    }
    let workspaces = super::workspaces::list_or_boot(state.registry.as_deref(), local).await;
    Json(json!({
        "tenant_mappings": workspaces.iter().map(|w| json!({
            "tenant_id": w.tenant_id,
            "label": w.label,
            "scopes": w.scopes,
        })).collect::<Vec<_>>(),
        "active_tenant_context": local.tenant_id,
    }))
    .into_response()
}

/// The persisted cloud session's token is sent to `base_url` on every Copilot
/// call — confine it to https origins (plain http only for loopback, for local
/// inference gateways) so a caller-supplied endpoint cannot redirect
/// credentials to arbitrary/internal hosts.
pub(super) fn allowed_base_url(url: &str) -> bool {
    let (scheme, rest) = match url.split_once("://") {
        Some(pair) => pair,
        None => return false,
    };
    let authority = rest
        .split(['/', '?', '#'])
        .next()
        .and_then(|a| a.rsplit('@').next())
        .unwrap_or("");
    let host = if let Some(inner) = authority.strip_prefix('[') {
        inner.split(']').next().unwrap_or("")
    } else {
        authority.split(':').next().unwrap_or("")
    };
    match scheme {
        "https" => !host.is_empty(),
        "http" => matches!(host, "localhost" | "127.0.0.1" | "::1"),
        _ => false,
    }
}

fn bearer(headers: &HeaderMap) -> Option<String> {
    headers
        .get(header::AUTHORIZATION)?
        .to_str()
        .ok()
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
}

/// Loopback routes that mutate local state still require the session bearer —
/// any local process can hit 127.0.0.1, so the token is the only gate.
pub(super) fn require_local_auth(_local: &LocalContext, headers: &HeaderMap) -> Option<Response> {
    if let Some(r) = require_loopback_host(headers) {
        return Some(r);
    }
    let Some(token) = bearer(headers) else {
        return Some(err(StatusCode::UNAUTHORIZED, "missing bearer token"));
    };
    let Ok(secret) = std::env::var(auth::JWT_SIGNING_SECRET_ENV) else {
        return Some(err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "signing secret unavailable",
        ));
    };
    if super::resolve_local_context(&token, &secret).is_err() {
        return Some(err(StatusCode::UNAUTHORIZED, "invalid bearer token"));
    }
    None
}

/// A session token, or an MCP token while MCP access is on.
fn require_mcp_auth(local: &LocalContext, headers: &HeaderMap) -> Option<Response> {
    if let Some(r) = require_loopback_host(headers) {
        return Some(r);
    }
    let mcp_token_ok = launch::mcp_enabled(&local.data_dir)
        && bearer(headers)
            .is_some_and(|t| super::resolve_local_context(&t, local.auth.mcp_key()).is_ok());
    if mcp_token_ok {
        return None;
    }
    require_local_auth(local, headers)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CloudConnectBody {
    /// Access token returned by the cloud sign-in (PKCE) flow.
    token: String,
    /// Optional override for the hosted inference endpoint.
    base_url: Option<String>,
    /// Optional override for the hosted model slug.
    model: Option<String>,
    /// The model reads images.
    #[serde(default)]
    vision: Option<bool>,
    /// From the sign-in token response: lets core renew the token itself.
    #[serde(default)]
    refresh_token: Option<String>,
    /// Seconds the access token lives, from the sign-in token response.
    #[serde(default)]
    expires_in: Option<i64>,
}

/// `POST /api/v1/local/cloud/connect` — persist + live-rebind the LM.
/// The body arrives as a `Result` so authentication is checked before JSON
/// validation: a caller who is not signed in is refused first.
async fn cloud_connect(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<CloudConnectBody>, JsonRejection>,
) -> Response {
    let Some(local) = local_ctx(&state) else {
        return err(StatusCode::NOT_FOUND, "local mode is not active");
    };
    if let Some(r) = require_local_auth(local, &headers) {
        return r;
    }
    let Json(body) = match body {
        Ok(body) => body,
        Err(_) => return err(StatusCode::BAD_REQUEST, "request body must be JSON"),
    };
    if body.token.trim().is_empty() {
        return err(
            StatusCode::BAD_REQUEST,
            "token is required to connect cloud inference",
        );
    }
    let base_url = body
        .base_url
        .map(|v| v.trim().trim_end_matches('/').to_string())
        .filter(|v| !v.is_empty());
    if let Some(url) = &base_url {
        if !allowed_base_url(url) {
            return err(
                StatusCode::BAD_REQUEST,
                "base_url must be an https URL (http only for loopback hosts)",
            );
        }
    }
    let refresh_token = body
        .refresh_token
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());
    let session = CloudSession {
        token: body.token.trim().to_string(),
        base_url,
        model: body
            .model
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty()),
        vision: body.vision,
        expires_at: super::refresh::expiry_for(
            super::unix_now(),
            body.expires_in,
            refresh_token.is_some(),
        ),
        refresh_token,
    };
    keep_and_bind(local, &session).await
}

async fn keep_and_bind(local: &LocalContext, session: &CloudSession) -> Response {
    if let Err(e) = session.save(&local.data_dir) {
        return err(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("could not persist cloud session: {e}"),
        );
    }
    let bound = crate::copilot::lm::configure_lm(&session.lm_settings()).await;
    Json(json!({
        "connected": true,
        "lm_bound": bound,
        "model": session.model(),
        "base_url": session.base_url(),
    }))
    .into_response()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CloudSignInBody {
    /// The one-time code the browser brought back.
    code: String,
    /// The page's proof that it started this sign-in (PKCE).
    code_verifier: String,
    /// Where the code came back to; the issuer compares it with the request.
    redirect_uri: String,
}

/// `POST /api/v1/local/cloud/sign-in` — exchange the code and keep the session.
async fn cloud_sign_in(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<CloudSignInBody>, JsonRejection>,
) -> Response {
    let Some(local) = local_ctx(&state) else {
        return err(StatusCode::NOT_FOUND, "local mode is not active");
    };
    if let Some(r) = require_local_auth(local, &headers) {
        return r;
    }
    let Json(body) = match body {
        Ok(body) => body,
        Err(_) => return err(StatusCode::BAD_REQUEST, "request body must be JSON"),
    };
    let Some(config) = super::refresh::RefreshConfig::from_env() else {
        return err(
            StatusCode::SERVICE_UNAVAILABLE,
            "Sign-in is not set up on this computer.",
        );
    };
    let signed_in = super::refresh::sign_in(
        &config,
        &body.code,
        &body.code_verifier,
        &body.redirect_uri,
        super::unix_now(),
    )
    .await;
    match signed_in {
        Ok(session) => keep_and_bind(local, &session).await,
        Err(super::refresh::IssuerError::Refused) => err(
            StatusCode::BAD_REQUEST,
            "This sign-in has expired or was already used. Start again.",
        ),
        Err(super::refresh::IssuerError::Unavailable) => err(
            StatusCode::SERVICE_UNAVAILABLE,
            "The sign-in service is unavailable. Try again shortly.",
        ),
    }
}

/// `POST /api/v1/local/cloud/disconnect` — remove the persisted session.
async fn cloud_disconnect(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let Some(local) = local_ctx(&state) else {
        return err(StatusCode::NOT_FOUND, "local mode is not active");
    };
    if let Some(r) = require_local_auth(local, &headers) {
        return r;
    }
    CloudSession::clear(&local.data_dir);
    // Drop the live binding first so the just-revoked hosted session can't
    // serve another request, then rebind from env when an operator configured
    // a provider there (env config outranks the file session).
    crate::copilot::lm::unbind_lm();
    let _ = crate::copilot::lm::bind_from_env_lenient().await;
    Json(json!({"connected": false})).into_response()
}

/// `GET /runtime-config.json` — the SPA reads this before bootstrapping.
/// Same-origin: relative URLs keep the web bundle ignorant of the port.
async fn runtime_config(State(state): State<AppState>) -> Response {
    let Some(_local) = local_ctx(&state) else {
        // A hosted deployment answers the static file the bundler emitted;
        // reaching here means no web dir — mirror the SPA's own defaults.
        return Json(json!({})).into_response();
    };
    Json(json!({
        "apiBaseUrl": "",
        "authIssuerUrl": std::env::var(LOCAL_AUTH_ISSUER_ENV).unwrap_or_default(),
        "authClientId": std::env::var(LOCAL_AUTH_CLIENT_ID_ENV).unwrap_or_default(),
        "authAudience": std::env::var(LOCAL_AUTH_AUDIENCE_ENV).unwrap_or_default(),
        "desktop": true,
        "local": true,
    }))
    .into_response()
}

/// `POST /mcp` — bearer-gated loopback MCP dispatch (Streamable-HTTP style:
/// one JSON-RPC message in, one JSON response or 202 for notifications).
/// `tools/call` can mutate the ledger, so a token is required: a session token,
/// or an MCP token from `/api/v1/local/mcp-session` while MCP access is on.
async fn mcp_http(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(message): Json<serde_json::Value>,
) -> Response {
    let Some(local) = local_ctx(&state) else {
        return err(StatusCode::NOT_FOUND, "local mode is not active");
    };
    if let Some(r) = require_mcp_auth(local, &headers) {
        return r;
    }
    let Some(registry) = state.registry.as_deref() else {
        return err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "data plane is not configured",
        );
    };
    let ctx = local.tenant_context();
    match mcp::dispatch(registry, &ctx, state.media_backend.as_deref(), &message).await {
        mcp::Outcome::Response(value) => Json(value).into_response(),
        mcp::Outcome::Ignored => StatusCode::ACCEPTED.into_response(),
    }
}

// ---------------------------------------------------------------------------
// Static SPA serving
// ---------------------------------------------------------------------------

fn content_type(path: &std::path::Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "gif" => "image/gif",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "txt" => "text/plain; charset=utf-8",
        "mp4" => "video/mp4",
        "wasm" => "application/wasm",
        _ => "application/octet-stream",
    }
}

async fn serve_file(path: &std::path::Path) -> Option<Response> {
    let bytes = tokio::fs::read(path).await.ok()?;
    Some(
        (
            [(header::CONTENT_TYPE, content_type(path))],
            Body::from(bytes),
        )
            .into_response(),
    )
}

/// SPA fallback — registered as `Router::fallback` in local mode. Assets are
/// served from the resolved web dir; anything else hands `index.html` to the
/// client-side router. No directory traversal: `..` segments are refused.
pub async fn spa_fallback(State(state): State<AppState>, uri: axum::http::Uri) -> Response {
    let Some(local) = local_ctx(&state) else {
        return err(StatusCode::NOT_FOUND, "not found");
    };
    let Some(web_dir) = &local.web_dir else {
        return err(
            StatusCode::NOT_FOUND,
            "web bundle not installed (set LEDGERMIND_WEB_DIR)",
        );
    };
    let raw = uri.path().trim_start_matches('/');
    if raw.split('/').any(|seg| seg == "..") {
        return err(StatusCode::BAD_REQUEST, "invalid path");
    }
    if !raw.is_empty() {
        let candidate = web_dir.join(raw);
        // Canonicalize both ends: a symlink inside the bundle must not hand
        // out files outside it.
        let candidate = candidate.canonicalize().unwrap_or(candidate);
        let root = web_dir.canonicalize().unwrap_or_else(|_| web_dir.clone());
        if candidate.is_file() && candidate.starts_with(&root) {
            if let Some(resp) = serve_file(&candidate).await {
                return resp;
            }
        }
        // Has a file extension → it was meant as an asset; 404 rather than
        // silently serving index.html to a broken <script src>.
        if std::path::Path::new(raw).extension().is_some() {
            return err(StatusCode::NOT_FOUND, "not found");
        }
    }
    match serve_file(&web_dir.join("index.html")).await {
        Some(resp) => resp,
        None => err(StatusCode::NOT_FOUND, "web bundle has no index.html"),
    }
}
