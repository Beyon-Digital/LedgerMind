//! Unified FinOps Engine — unified Rust core binary entry point.

use std::sync::Arc;

use core_lib::{app_router_with, config::Settings, db::DbRegistry};

fn main() {
    if let Some(code) = core_lib::document_process::maybe_run_worker() {
        std::process::exit(code);
    }
    run();
}

#[tokio::main]
async fn run() {
    // `core --local` runs the loopback local runtime — same code path as
    // `ledgermind-local`; gated on the `local` feature so a non-local build
    // fails fast with a clear message rather than silently serving.
    if std::env::args().any(|a| a == "--local") {
        #[cfg(feature = "local")]
        {
            tracing_subscriber::fmt()
                .with_env_filter(
                    tracing_subscriber::EnvFilter::try_from_default_env()
                        .unwrap_or_else(|_| "core=info,tower=info".into()),
                )
                .init();
            if let Err(e) =
                core_lib::local::run_server(&core_lib::local::LocalOptions::default()).await
            {
                eprintln!("local mode failed: {e}");
                std::process::exit(1);
            }
            return;
        }
        #[cfg(not(feature = "local"))]
        {
            eprintln!("this build lacks the 'local' feature; use ledgermind-local");
            std::process::exit(2);
        }
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "core=info,tower=info".into()),
        )
        .init();

    core_lib::ocr::log_boot_status("core");

    // Fail-fast configuration: both DB targets validated before any pool opens
    // (Requirement 1.2/1.3). A misconfigured process refuses to start.
    let settings = Settings::from_env().unwrap_or_else(|e| panic!("configuration error: {e}"));
    let registry = Arc::new(
        DbRegistry::from_settings(&settings)
            .await
            .unwrap_or_else(|e| panic!("registry init failed: {e}")),
    );

    // Idempotent bootstrap: catalog migrations → seed tenant → template
    // provision (Requirement 12.4); a restart is a success no-op.
    let boot = core_lib::db::bootstrap(&registry)
        .await
        .unwrap_or_else(|e| panic!("bootstrap failed: {e}"));
    tracing::info!(
        seed_tenant = %boot.tenant_id,
        schema = %boot.schema_name,
        created = boot.created,
        "bootstrap complete"
    );

    // Every AI call this process makes is recorded from here on.
    core_lib::ai_records::observer::install(&registry);

    // Bind the copilot LM from the environment when configured; absent or
    // invalid configuration is non-fatal here (copilot fields then surface an
    // internal error instead of issuing any request — Req 2.2 posture).
    let lm_bound = core_lib::copilot::lm::bind_from_env_lenient().await;
    tracing::info!(lm_bound, "copilot LM binding resolved");

    // The AI provider every backend process uses comes from the admin-managed
    // registry (DB default > environment > unbound). A fresh install imports
    // the environment configuration once so the panel shows what is in use;
    // then one synchronous refresh binds the DB default before serving, and a
    // background loop adopts later changes made on any replica.
    let seeded = core_lib::admin::lm_sync::seed_from_env_if_empty(&registry).await;
    tracing::info!(?seeded, "AI provider registry seed check complete");
    let mut lm_stamp = None;
    core_lib::admin::lm_sync::sync_once(&registry, &mut lm_stamp).await;
    let _lm_sync =
        core_lib::admin::lm_sync::spawn_platform_lm_sync_from(Arc::clone(&registry), lm_stamp);

    let app = app_router_with(Some(Arc::clone(&registry)));

    // DEV-ONLY convenience issuer (compose/dev): when CORE_DEV_AUTH=1, expose
    // POST /dev/token minting a JWT for a tenant of the catalog so the web
    // dashboard's reserved login seam has something to call. The route is NOT
    // mounted unless the flag is set — production/golden posture unchanged.
    let canonical_auth_configured = std::env::var(core_lib::auth::AUTH_SERVICE_ISSUER_ENV)
        .ok()
        .is_some_and(|issuer| !issuer.trim().is_empty());
    if std::env::var("CORE_DEV_AUTH").as_deref() == Ok("1") && !canonical_auth_configured {
        let secret = std::env::var(core_lib::auth::JWT_SIGNING_SECRET_ENV).unwrap_or_default();
        let dev = DevAuthState {
            registry: Arc::clone(&registry),
            secret,
        };
        // The dev router merges after `app` was layered — give it the same
        // CORS layer or browser preflights to /dev/token 405 and the
        // email-code sign-in UI can never complete on dev-auth stacks.
        let dev_router = axum::Router::new()
            .route("/dev/token", axum::routing::post(dev_token))
            .with_state(dev)
            .layer(core_lib::cors_layer());
        let app = app.merge(dev_router);
        serve(app).await;
    } else {
        serve(app).await;
    }
}

#[derive(Clone)]
struct DevAuthState {
    registry: Arc<DbRegistry>,
    secret: String,
}

/// Mint a 12-hour HS256 bearer for a catalog tenant. Body is optional:
/// `{ "tenantId": "...", "userId": "...", "scopes": ["ledger:read", ...] }`;
/// omitted fields default to the seed tenant / a fixed dev user / full scopes.
async fn dev_token(
    axum::extract::State(state): axum::extract::State<DevAuthState>,
    body: Option<axum::Json<serde_json::Value>>,
) -> axum::response::Response {
    use sea_orm::{ConnectionTrait, DbBackend, Statement};

    let body = body
        .map(|axum::Json(v)| v)
        .unwrap_or(serde_json::Value::Null);
    let requested_tenant = body
        .get("tenantId")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let user_id = body
        .get("userId")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .unwrap_or_else(|| "11111111-1111-1111-1111-111111111111".to_string());
    let scopes: Vec<String> = body
        .get("scopes")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|s| s.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_else(core_lib::local::local_scopes);

    let pick_sql = match &requested_tenant {
        Some(id) => (
            "SELECT id::text AS id, target_schema_name FROM global_catalog.tenants \
             WHERE id = $1::uuid"
                .to_string(),
            vec![id.clone().into()],
        ),
        None => (
            // Prefer the most recently provisioned real tenant: bootstrap
            // always inserts its "Seed Tenant" row at startup, so it sorts
            // last regardless of created_at — callers no longer need to
            // backdate real tenants to beat it. When only the seed exists
            // it is still picked, so fresh dev boxes keep working.
            "SELECT id::text AS id, target_schema_name FROM global_catalog.tenants \
             ORDER BY (target_schema_name = 'tenant_bootstrap_seed'), created_at DESC \
             LIMIT 1"
                .to_string(),
            vec![],
        ),
    };

    let row = state
        .registry
        .catalog
        .query_one(Statement::from_sql_and_values(
            DbBackend::Postgres,
            &pick_sql.0,
            pick_sql.1,
        ))
        .await;

    let Ok(Some(row)) = row else {
        return axum::http::StatusCode::NOT_FOUND
            .into_response_with("no matching tenant in global_catalog");
    };
    let tenant_id: String = match row.try_get("", "id") {
        Ok(v) => v,
        Err(_) => {
            return axum::http::StatusCode::INTERNAL_SERVER_ERROR
                .into_response_with("catalog decode failed")
        }
    };
    let schema_name: String = match row.try_get("", "target_schema_name") {
        Ok(v) => v,
        Err(_) => {
            return axum::http::StatusCode::INTERNAL_SERVER_ERROR
                .into_response_with("catalog decode failed")
        }
    };

    let now = chrono::Utc::now().timestamp();
    let claims = serde_json::json!({
        "sub": user_id,
        "iat": now,
        "exp": now + 12 * 3600,
        "active_tenant_context": tenant_id,
        "tenant_mappings": [{
            "tenant_id": tenant_id,
            "schema_name": schema_name,
            "scopes": scopes,
        }],
    });
    let token = jsonwebtoken::encode(
        &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256),
        &claims,
        &jsonwebtoken::EncodingKey::from_secret(state.secret.as_bytes()),
    );
    match token {
        Ok(t) => axum::Json(serde_json::json!({"token": t, "claims": claims})).into_response(),
        Err(e) => axum::http::StatusCode::INTERNAL_SERVER_ERROR
            .into_response_with(&format!("token sign failed: {e}")),
    }
}

trait IntoApiResponse {
    fn into_response_with(self, msg: &str) -> axum::response::Response;
}

impl IntoApiResponse for axum::http::StatusCode {
    fn into_response_with(self, msg: &str) -> axum::response::Response {
        let mut response = axum::Json(serde_json::json!({"error": msg})).into_response();
        *response.status_mut() = self;
        response
    }
}

use axum::response::IntoResponse as _;

async fn serve(app: axum::Router) {
    let listener = tokio::net::TcpListener::bind("0.0.0.0:8000")
        .await
        .expect("failed to bind 0.0.0.0:8000");
    tracing::info!("unified core listening on http://0.0.0.0:8000");

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .expect("server error");
}

/// Resolve on Ctrl-C or SIGTERM so pooled connections can be disposed cleanly.
async fn shutdown_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c()
            .await
            .expect("failed to install Ctrl-C handler");
    };
    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("failed to install SIGTERM handler")
            .recv()
            .await;
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    tracing::info!("shutdown signal received");
}
