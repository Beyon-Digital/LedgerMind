//! Unified FinOps Engine — unified Rust core library.
//!
//! The binary (`main.rs`) assembles state from this library; integration
//! tests exercise it through [`app_router`].

pub mod accounting;
pub mod admin;
mod billing_link;
pub mod api;
pub mod auth;
pub mod config;
pub mod copilot;
pub mod db;
pub mod document_process;
pub mod errors;
pub mod finance;
pub mod graphql;
pub mod identifiers;
pub mod ledger;
pub mod local;
pub mod mcp;
pub mod media;
pub mod ocr;
pub mod realtime;
pub mod render;
pub mod tax;
pub mod vault;
pub mod workspaces;

use std::sync::Arc;

use axum::{extract::State, http::HeaderMap, response::IntoResponse, routing::get};
use sea_orm::{ConnectionTrait, DatabaseBackend, Statement};

/// Shared application state handed to every handler/resolver.
///
/// The DB registry is populated when the process is configured — production
/// `main` builds it fail-fast from env (Requirement 1). Tests may exercise the
/// perimeter without it: guarded resolver bodies then surface an internal
/// error instead of silently degrading isolation.
#[derive(Clone)]
pub struct AppState {
    pub schema:
        Arc<graphql::Schema<graphql::RootQuery, graphql::RootMutation, graphql::EmptySubscription>>,
    pub registry: Option<Arc<db::DbRegistry>>,
    /// Canonical auth-service verifier. `None` is retained only for tests and
    /// explicit local/dev compatibility, where the legacy HS256 path applies.
    pub auth_verifier: Option<Arc<auth::ExternalVerifier>>,
    /// Media bucket byte backend (env-resolved; `MEDIA_STORAGE_BACKEND` selects
    /// `local`|`azure`, defaulting to azure when vault envs are present).
    pub media_backend: Option<Arc<media::MediaBackend>>,
    /// Durable Copilot run engine (Task 7A) — populated when a data plane
    /// exists; the per-process event fanout lives on it.
    pub runner: Option<Arc<copilot::conversations::runner::RunnerEngine>>,
    /// Local-runtime context — populated only when the process runs the
    /// loopback perimeter (`ledgermind-local`, desktop, `core --local`).
    /// Its presence switches the canonical-only auth surface
    /// (`/auth/tenants`, workspaces) onto the fixed local identity.
    pub local: Option<Arc<local::LocalContext>>,
}

/// Unauthenticated liveness probe (Requirement 4.4) — body parity with the
/// reference `GET /health` (`{"status": "ok"}`).
async fn health() -> axum::Json<serde_json::Value> {
    axum::Json(serde_json::json!({"status": "ok"}))
}

/// Comma-separated browser origins allowed to call the GraphQL perimeter from
/// a web app (CORS). Defaults to the local Next.js dev server origins.
pub const CORE_CORS_ORIGINS_ENV: &str = "CORE_CORS_ORIGINS";

pub fn cors_layer() -> tower_http::cors::CorsLayer {
    let origins = std::env::var(CORE_CORS_ORIGINS_ENV)
        .unwrap_or_else(|_| "http://localhost:3000,http://127.0.0.1:3000".to_string());
    let allowed: Vec<axum::http::HeaderName> = vec![
        axum::http::header::AUTHORIZATION,
        axum::http::header::CONTENT_TYPE,
        axum::http::HeaderName::from_static(auth::TENANT_CONTEXT_HEADER),
        // Raw-body media uploads carry the filename in this custom header —
        // it must be CORS-allowed or browsers block the POST at preflight.
        axum::http::HeaderName::from_static("x-filename"),
        // SSE reconnects send Last-Event-ID (sse.ts); non-safelisted header,
        // so without this entry every resume dies at preflight.
        axum::http::HeaderName::from_static("last-event-id"),
        // POST /auth/workspaces requires the Idempotency-Key header
        // (workspaces::http::create_workspace).
        axum::http::HeaderName::from_static("idempotency-key"),
        // v2 command scope: journal.post clients bind the book via the
        // x-book-id header (RequestSelection) — without it Chrome kills the
        // write at preflight. x-entity-id is the other scope header; no
        // client sends it today so it is deliberately not allowed yet.
        axum::http::HeaderName::from_static("x-book-id"),
    ];
    let list = origins
        .split(',')
        .map(str::trim)
        .filter(|o| !o.is_empty())
        .filter_map(|o| o.parse::<axum::http::HeaderValue>().ok())
        .collect::<Vec<_>>();
    tower_http::cors::CorsLayer::new()
        .allow_origin(list)
        .allow_methods([
            axum::http::Method::GET,
            axum::http::Method::POST,
            // PUT /api/v1/preferences (workspace settings writes).
            axum::http::Method::PUT,
            axum::http::Method::PATCH,
            axum::http::Method::DELETE,
            axum::http::Method::OPTIONS,
        ])
        .allow_headers(allowed)
        .max_age(std::time::Duration::from_secs(3600))
}

async fn graphql_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: async_graphql_axum::GraphQLRequest,
) -> async_graphql_axum::GraphQLResponse {
    // Resolve the tenant context from the bearer token; ANY authentication
    // failure yields a None context so guarded fields surface GraphQL errors
    // instead of HTTP 401 (Requirement 4.1). Production auth is delegated to
    // the canonical issuer; HS256 is only the explicit local/test fallback.
    let tenant_context = match (state.auth_verifier.as_ref(), state.registry.as_ref()) {
        (Some(verifier), Some(registry)) => {
            let requested_tenant = headers
                .get(auth::TENANT_CONTEXT_HEADER)
                .and_then(|value| value.to_str().ok());
            match bearer_token(&headers) {
                Some(token) => auth::resolve_external_tenant_context(
                    verifier,
                    registry,
                    &token,
                    requested_tenant,
                )
                .await
                .ok(),
                None => None,
            }
        }
        // Never downgrade a canonical-auth deployment because the data plane
        // is unavailable. The request remains unauthenticated instead.
        (Some(_), None) => None,
        (None, _) => {
            let secret = std::env::var(auth::JWT_SIGNING_SECRET_ENV).unwrap_or_default();
            let requested_tenant = headers
                .get(auth::TENANT_CONTEXT_HEADER)
                .and_then(|value| value.to_str().ok());
            bearer_token(&headers)
                .map(|token| auth::resolve_tenant_context(&token, &secret, requested_tenant).ok())
                .unwrap_or(None)
        }
    };

    let inner = request
        .into_inner()
        .data(graphql::PerimeterContext { tenant_context });
    let query = match state.registry.clone() {
        Some(registry) => inner.data(registry),
        None => inner,
    };
    state.schema.execute(query).await.into()
}

fn bearer_token(headers: &HeaderMap) -> Option<String> {
    headers
        .get(axum::http::header::AUTHORIZATION)?
        .to_str()
        .ok()
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
}

/// Return tenant mappings resolved from the canonical identity and LedgerMind's
/// catalog assignments. Tenant membership never comes from client JWT claims.
async fn canonical_tenants_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> axum::response::Response {
    // Local mode: the single seeded tenant's mapping is resolved from the
    // verified local session token — no external verifier exists to consult.
    if let Some(local) = state.local.as_deref() {
        return local::http::local_tenants(&state, local, &headers).await;
    }
    let Some(verifier) = state.auth_verifier.as_ref() else {
        // Dev/test mode: no canonical verifier — the HS256 claims path is the
        // trust root (the same posture the GraphQL fallback uses), so the
        // verified token's own mapping list answers the workspace switcher.
        // Membership still cannot be forged: the token itself is verified.
        let Some(token) = bearer_token(&headers) else {
            return (axum::http::StatusCode::UNAUTHORIZED, "missing bearer token").into_response();
        };
        let secret = std::env::var(auth::JWT_SIGNING_SECRET_ENV).unwrap_or_default();
        let payload = match auth::resolve_claims_payload(&token, &secret) {
            Ok(payload) => payload,
            Err(_) => {
                return (axum::http::StatusCode::UNAUTHORIZED, "invalid bearer token")
                    .into_response()
            }
        };
        let mappings = payload
            .get("tenant_mappings")
            .and_then(serde_json::Value::as_array)
            .cloned()
            .unwrap_or_default();
        let active = payload
            .get("active_tenant_context")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_string();
        // Claim entries carry tenant_id/schema_name/scopes; enrich with the
        // catalog's display names when a data plane is attached (labels are
        // cosmetic — a lookup failure degrades to the id, never a 500).
        let mut labels = std::collections::HashMap::new();
        if let Some(registry) = state.registry.as_ref() {
            let ids: Vec<String> = mappings
                .iter()
                .filter_map(|m| m.get("tenant_id").and_then(|t| t.as_str()))
                .map(str::to_string)
                .collect();
            if let Ok(rows) = registry
                .catalog
                .query_all(Statement::from_sql_and_values(
                    DatabaseBackend::Postgres,
                    "SELECT id::text AS id, name FROM global_catalog.tenants \
                     WHERE id::text = ANY($1::varchar[])",
                    [ids.into()],
                ))
                .await
            {
                for row in rows {
                    if let (Ok(id), Ok(name)) = (
                        row.try_get::<String>("", "id"),
                        row.try_get::<String>("", "name"),
                    ) {
                        labels.insert(id, name);
                    }
                }
            }
        }
        let mappings: Vec<serde_json::Value> = mappings
            .iter()
            .map(|entry| {
                let tenant_id = entry
                    .get("tenant_id")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                serde_json::json!({
                    "tenant_id": tenant_id,
                    "label": labels.get(tenant_id).cloned().unwrap_or_else(|| tenant_id.to_string()),
                    "scopes": entry.get("scopes").cloned().unwrap_or(serde_json::json!([])),
                })
            })
            .collect();
        return axum::Json(serde_json::json!({
            "tenant_mappings": mappings,
            "active_tenant_context": active,
        }))
        .into_response();
    };
    let Some(registry) = state.registry.as_ref() else {
        return (
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            "auth data plane is not configured",
        )
            .into_response();
    };
    let Some(token) = bearer_token(&headers) else {
        return (axum::http::StatusCode::UNAUTHORIZED, "missing bearer token").into_response();
    };
    let user = match verifier.verify(&token).await {
        Ok(user) => user,
        Err(_) => {
            return (axum::http::StatusCode::UNAUTHORIZED, "invalid bearer token").into_response()
        }
    };
    match auth::ensure_not_revoked(registry, &user).await {
        Ok(()) => {}
        Err(errors::AuthError::Unauthorized(detail)) => {
            return (axum::http::StatusCode::UNAUTHORIZED, detail).into_response()
        }
        Err(_) => {
            return (
                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                "token revocation check unavailable",
            )
                .into_response()
        }
    }
    let identity_id = match uuid::Uuid::parse_str(user.central_identity_id()) {
        Ok(id) => id,
        Err(_) => {
            return (
                axum::http::StatusCode::UNAUTHORIZED,
                "malformed bearer subject",
            )
                .into_response()
        }
    };
    // First sign-in: the account and its signup credits exist from here on.
    if auth::ensure_account(registry, user.central_identity_id())
        .await
        .is_err()
    {
        return (
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            "account setup unavailable",
        )
            .into_response();
    }
    let rows = match registry
        .catalog
        .query_all(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT ta.tenant_id::text AS tenant_id, t.name, ta.granted_scopes \
             FROM global_catalog.tenant_assignments ta \
             JOIN global_catalog.tenants t ON t.id = ta.tenant_id \
             WHERE ta.user_id = $1::uuid ORDER BY ta.created_at ASC",
            [identity_id.to_string().into()],
        ))
        .await
    {
        Ok(rows) => rows,
        Err(_) => {
            return (
                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                "catalog lookup failed",
            )
                .into_response()
        }
    };

    let mut mappings = Vec::with_capacity(rows.len());
    for row in rows {
        let tenant_id: String = match row.try_get("", "tenant_id") {
            Ok(value) => value,
            Err(_) => continue,
        };
        let label: String = match row.try_get("", "name") {
            Ok(value) => value,
            Err(_) => continue,
        };
        let granted_scopes: Vec<String> = match row.try_get("", "granted_scopes") {
            Ok(value) => value,
            Err(_) => continue,
        };
        let scopes = granted_scopes
            .into_iter()
            .filter(|scope| user.has_scope(scope))
            .collect::<Vec<_>>();
        mappings.push(serde_json::json!({
            "tenant_id": tenant_id,
            "label": label,
            "scopes": scopes,
        }));
    }
    let active = mappings
        .first()
        .and_then(|mapping| mapping.get("tenant_id"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    axum::Json(serde_json::json!({
        "tenant_mappings": mappings,
        "active_tenant_context": active,
    }))
    .into_response()
}

/// Assemble the router without a DB registry (perimeter-only; tests).
pub fn app_router() -> axum::Router {
    app_router_with(None)
}

/// Assemble the full axum router with a live data plane (production path).
pub fn app_router_with(registry: Option<Arc<db::DbRegistry>>) -> axum::Router {
    app_router_inner(registry, None).0
}

/// Assemble the local-mode router: the full hosted surface plus the
/// loopback routes (`/api/v1/local/*`, `/mcp`, runtime-config) and the SPA
/// static fallback. `local` is the resolved runtime context.
pub fn app_router_local(
    registry: Option<Arc<db::DbRegistry>>,
    local: Arc<local::LocalContext>,
) -> axum::Router {
    app_router_inner(registry, Some(local)).0
}

/// [`app_router_local`] plus the run engine behind it, so the local runtime's
/// schedule dispatcher starts runs whose live events reach the same streams.
pub fn app_router_local_with_runner(
    registry: Option<Arc<db::DbRegistry>>,
    local: Arc<local::LocalContext>,
) -> (
    axum::Router,
    Option<Arc<copilot::conversations::runner::RunnerEngine>>,
) {
    app_router_inner(registry, Some(local))
}

fn app_router_inner(
    registry: Option<Arc<db::DbRegistry>>,
    local: Option<Arc<local::LocalContext>>,
) -> (
    axum::Router,
    Option<Arc<copilot::conversations::runner::RunnerEngine>>,
) {
    let schema = graphql::build_schema();
    let auth_verifier = auth::external_verifier_from_env()
        .unwrap_or_else(|error| panic!("auth configuration error: {error}"));
    // Media backend resolves at startup and fails fast on misconfiguration —
    // same posture as the auth verifier. The size cap is validated here too:
    // an unparseable MEDIA_MAX_UPLOAD_BYTES must fail startup, not every upload.
    // Local mode pins the filesystem backend to the data dir: inherited
    // MEDIA_STORAGE_* env must never redirect a desktop vault to Azure or an
    // unrelated root.
    let media_backend = match &local {
        Some(local) => media::MediaBackend::Local {
            root: local.media_root.clone(),
        },
        None => media::MediaBackend::from_env()
            .unwrap_or_else(|error| panic!("media backend configuration error: {error}")),
    };
    let media_max_bytes =
        media::max_bytes().unwrap_or_else(|error| panic!("media configuration error: {error}"));
    let media_backend = Arc::new(media_backend);
    let runner = registry.clone().map(|registry| {
        let mut engine = copilot::conversations::runner::RunnerEngine::new(
            registry,
            Some(media_backend.clone()),
            copilot::conversations::fanout::Fanout::default(),
        );
        // Local mode: a connected cloud account serves durable runs too.
        if let Some(local) = &local {
            let data_dir = local.data_dir.clone();
            engine = engine.with_lm_settings(Arc::new(move || local::run_lm_settings(&data_dir)));
        }
        Arc::new(engine)
    });
    let mut router = realtime::ws::route(axum::Router::new())
        .route("/health", get(health))
        .route("/auth/tenants", get(canonical_tenants_handler))
        .merge(workspaces::router())
        .route("/graphql", get(graphql_handler).post(graphql_handler))
        .merge(api::api_router(media_max_bytes))
        .merge(api::v2::v2_router())
        .merge(admin::router())
        .merge(admin::billing_interface::router())
        .merge(copilot::relay::relay_router())
        .merge(billing_link::router());
    if local.is_some() {
        router = router
            .merge(local::http::router())
            .fallback(local::http::spa_fallback);
    }
    let router = router.layer(cors_layer()).with_state(AppState {
        schema: Arc::new(schema),
        registry,
        auth_verifier,
        media_backend: Some(media_backend),
        runner: runner.clone(),
        local,
    });
    (router, runner)
}

/// Process-wide env-mutation lock shared by integration tests (JWT secret is
/// process-global). Async-aware so guards may be held across awaits.
static TESTS_ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub async fn tests_env_lock() -> tokio::sync::MutexGuard<'static, ()> {
    TESTS_ENV_LOCK.lock().await
}
