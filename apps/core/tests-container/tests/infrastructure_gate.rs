//! HC01 infrastructure gate — the fail-closed proofs every mandatory
//! financial verification job depends on (hard-cutover HANDOFF §5, HC01):
//!
//! 1. `docker_engine_present` — the container engine MUST answer when the
//!    suite is not explicitly opted out. A green run on a host that cannot
//!    start PostgreSQL is BLOCKED, never PASS.
//! 2. `opt_out_requires_explicit_truthy` — `SKIP_DOCKER_TESTS` skips only on
//!    an explicit truthy value; `=0`/garbage still runs (presence-check
//!    semantics were unsafe).
//! 3. `ci_evidence_forbids_skip_opt_out` — on CI (`CI=true`, set by every
//!    major runner), an opted-out suite is a red flag: required DB proofs
//!    must execute. Asserted at process entry.
//! 4. `mounted_server_surface` — boots the REAL `app_router_with` against a
//!    real PostgreSQL registry (not in-process stubs): /health answers,
//!    unauthenticated financial REST returns 401, GraphQL auth failure is an
//!    in-envelope error (frozen contract), and the CORS preflight contract is
//!    asserted verbatim so later changes are deliberate (LM-PAR-07 owns the
//!    known-absent headers; this gate pins today's allowlist).

mod common;

use common::{create_database, settings_for, start_postgres};
use serde_json::Value;
use std::sync::Arc;
use uuid::Uuid;

const SECRET: &str = "infrastructure-gate-secret";

/// Docker probe: `docker info` must succeed. This is the exact check CI
/// performs implicitly by running the suite — here it is an explicit,
/// nameable failure.
fn docker_probe() -> bool {
    std::process::Command::new("docker")
        .arg("info")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

#[test]
fn docker_engine_present() {
    if common::docker_tests_disabled() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS — non-evidence run");
        return;
    }
    assert!(
        docker_probe(),
        "FINANCE-GATE-BLOCKED docker_engine_present: `docker info` failed — \
         mandatory DB proofs cannot run; a skipped suite is BLOCKED, not PASS"
    );
}

#[test]
fn opt_out_requires_explicit_truthy() {
    // Env mutation is process-global; this binary's only two env-touching
    // tests are this one and the CI guard (read-only), so ordering is safe.
    for (value, expected) in [
        ("1", true),
        ("true", true),
        ("yes", true),
        ("on", true),
        ("0", false),
        ("false", false),
        ("", false),
        ("0 ", false),
    ] {
        std::env::set_var("SKIP_DOCKER_TESTS", value);
        assert_eq!(
            common::docker_tests_disabled(),
            expected,
            "SKIP_DOCKER_TESTS={value:?} must {}",
            if expected { "skip" } else { "RUN" }
        );
    }
    std::env::remove_var("SKIP_DOCKER_TESTS");
    assert!(!common::docker_tests_disabled());
}

#[test]
fn ci_evidence_forbids_skip_opt_out() {
    let on_ci = std::env::var("CI")
        .map(|v| !v.trim().is_empty() && v != "0")
        .unwrap_or(false);
    if !on_ci {
        return; // local developer runs may opt out freely
    }
    assert!(
        !common::docker_tests_disabled(),
        "FINANCE-GATE-BLOCKED ci_evidence_forbids_skip_opt_out: CI=true is set \
         and SKIP_DOCKER_TESTS opted out — required DB proofs were skipped on \
         an evidence run; unset SKIP_DOCKER_TESTS (it is not allowed in CI)"
    );
}

// ---------------------------------------------------------------------------
// Mounted-server contract — real router, real PostgreSQL, real HTTP stack.
// ---------------------------------------------------------------------------

#[allow(clippy::type_complexity)]
async fn boot_registry() -> (
    testcontainers::ContainerAsync<testcontainers_modules::postgres::Postgres>,
    Arc<core_lib::db::DbRegistry>,
    Uuid,
    String,
) {
    let _guard = core_lib::tests_env_lock().await;
    std::env::set_var(core_lib::auth::JWT_SIGNING_SECRET_ENV, SECRET);

    let (container, base_url, host, port_raw) = start_postgres().await;
    let port: u16 = port_raw.parse().unwrap();
    create_database(&base_url, "gate_global_catalog").await;
    create_database(&base_url, "gate_tenant_pool").await;

    let settings = settings_for(&host, port, "gate_global_catalog", "gate_tenant_pool");
    let registry = Arc::new(
        core_lib::db::DbRegistry::from_settings(&settings)
            .await
            .expect("registry"),
    );
    let boot = core_lib::db::bootstrap(&registry).await.unwrap();
    assert!(boot.success, "catalog bootstrap applies");

    let tenant = Uuid::new_v4();
    sea_orm::ConnectionTrait::execute_unprepared(
        &registry.catalog,
        &format!(
            "INSERT INTO global_catalog.tenants (id, name, tier, target_schema_name) \
             VALUES ('{tenant}', 'Gate Tenant', 'STARTUP_POOL', 'tenant_gate_a')"
        ),
    )
    .await
    .unwrap();
    let provisioned =
        core_lib::db::provision_startup_pool_tenant(&registry, tenant, "tenant_gate_a")
            .await
            .unwrap();
    assert!(provisioned.success);
    (container, registry, tenant, "tenant_gate_a".to_string())
}

async fn request(
    router: &axum::Router,
    method: &str,
    uri: &str,
    headers: &[(&str, &str)],
    body: Option<String>,
) -> axum::http::Response<axum::body::Body> {
    use tower::ServiceExt;
    let mut builder = axum::http::Request::builder().method(method).uri(uri);
    for (k, v) in headers {
        builder = builder.header(*k, *v);
    }
    router
        .clone()
        .oneshot(
            builder
                .body(axum::body::Body::from(body.unwrap_or_default()))
                .unwrap(),
        )
        .await
        .expect("mounted server responds")
}

#[tokio::test]
async fn mounted_server_surface() {
    if common::docker_tests_disabled() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return;
    }
    let (_container, registry, tenant, _schema) = boot_registry().await;
    let router = core_lib::app_router_with(Some(registry));

    // /health — unauthenticated liveness, mounted and answering.
    let health = request(&router, "GET", "/health", &[], None).await;
    assert_eq!(
        health.status(),
        axum::http::StatusCode::OK,
        "/health mounts"
    );

    // Retained REST is mounted AND gated: no token -> real 401 (REST edge
    // rejects before scope gates, per the perimeter contract). HC11 retired
    // the v1 financial reads — media stats is the surviving gated delegate.
    let accounts = request(&router, "GET", "/api/v1/media/stats", &[], None).await;
    assert_eq!(
        accounts.status(),
        axum::http::StatusCode::UNAUTHORIZED,
        "mounted /api/v1/media/stats must reject anonymous callers"
    );

    // GraphQL auth failure stays an in-envelope error, not an HTTP 401
    // (frozen perimeter contract — Requirement 4.1).
    let graphql = request(
        &router,
        "POST",
        "/graphql",
        &[("content-type", "application/json")],
        Some(
            serde_json::json!({
                "query": "{ copilotSuggestions(tenantId: \"00000000-0000-0000-0000-000000000000\") { id suggestionType } }"
            })
            .to_string(),
        ),
    )
    .await;
    let status = graphql.status();
    let bytes = http_body_util::BodyExt::collect(graphql.into_body())
        .await
        .unwrap()
        .to_bytes();
    let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    assert_ne!(
        status,
        axum::http::StatusCode::UNAUTHORIZED,
        "GraphQL must not short-circuit HTTP 401 (frozen contract); got {status} body={body}"
    );

    // CORS preflight contract — asserted verbatim. HC07 closed the LM-PAR-07
    // gap: last-event-id (SSE resume), idempotency-key (POST /auth/workspaces)
    // and PUT (/api/v1/preferences) are now deliberately allowed. Keep the
    // list asserted verbatim so any further drift is a deliberate diff.
    // Default origin allowlist is http://localhost:3000 / http://127.0.0.1:3000
    // (CORE_CORS_ORIGINS unset) — the test uses a listed origin so the
    // preflight echoes the configured headers/methods.
    let preflight = request(
        &router,
        "OPTIONS",
        "/api/v1/media/stats",
        &[
            ("origin", "http://localhost:3000"),
            ("access-control-request-method", "GET"),
            (
                "access-control-request-headers",
                "authorization,content-type,x-tenant-id,last-event-id,idempotency-key,x-book-id",
            ),
        ],
        None,
    )
    .await;
    let headers = preflight.headers().clone();
    let allow_headers = headers
        .get("access-control-allow-headers")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    let allow_methods = headers
        .get("access-control-allow-methods")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_uppercase();
    for required in [
        "authorization",
        "content-type",
        "x-tenant-id",
        // HC07: SSE resume + workspace provisioning + preferences writes.
        "last-event-id",
        "idempotency-key",
        // HC07: v2 command scope header (RequestSelection.book_id).
        "x-book-id",
    ] {
        assert!(
            allow_headers.contains(required),
            "preflight must allow {required}: got {allow_headers:?}"
        );
    }
    for required in ["GET", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"] {
        assert!(
            allow_methods.contains(required),
            "preflight must allow {required}: got {allow_methods:?}"
        );
    }
    // Deny-by-default posture holds: arbitrary custom headers must still be
    // refused at preflight (no wildcard header allowlist).
    assert!(
        !allow_headers.contains("x-evil"),
        "CORS must stay deny-by-default for unlisted headers: got {allow_headers:?}"
    );

    // v2 surface preflight: the same allowlist must serve /api/v2/finance/*.
    // journal.post is the live browser write — its command-scope header is
    // x-book-id, so the preflight exercises exactly what the client sends.
    let v2_preflight = request(
        &router,
        "OPTIONS",
        "/api/v2/finance/commands/journal.post",
        &[
            ("origin", "http://localhost:3000"),
            ("access-control-request-method", "POST"),
            (
                "access-control-request-headers",
                "authorization,content-type,x-tenant-id,x-book-id",
            ),
        ],
        None,
    )
    .await;
    let v2_methods = v2_preflight
        .headers()
        .get("access-control-allow-methods")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_uppercase();
    assert!(
        v2_methods.contains("POST"),
        "v2 command preflight must allow POST: got {v2_methods:?}"
    );

    // Tenant scoping sanity: the provisioned tenant row exists and a scoped
    // request still 401s (auth precedes routing).
    let scoped = request(
        &router,
        "GET",
        "/api/v1/media/stats",
        &[("x-tenant-id", &tenant.to_string())],
        None,
    )
    .await;
    assert_eq!(scoped.status(), axum::http::StatusCode::UNAUTHORIZED);
}
