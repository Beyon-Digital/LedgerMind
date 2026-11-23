//! Task 24b (requirement 5.1): the admin API rolls AI usage up per workspace,
//! chat runs and eval runs kept apart, against real Postgres.
//!
//! This binary holds exactly ONE test function because it sets process
//! environment (`CORE_DEV_AUTH`, `JWT_SIGNING_SECRET`) for the admin gate; the
//! other test binaries run tests concurrently and must not share it.

mod common;

use std::sync::Arc;

use axum::http::{Request, StatusCode};
use chrono::Utc;
use common::{create_database, settings_for, start_postgres};
use core_lib::admin::{self, error::AdminError, metrics};
use core_lib::db::DbRegistry;
use http_body_util::BodyExt;
use sea_orm::ConnectionTrait;
use serde_json::{json, Value};
use tower::ServiceExt;
use uuid::Uuid;

const SECRET: &str = "admin-ai-usage-secret";

fn admin_token(subject: Uuid, scopes: &[&str]) -> String {
    jsonwebtoken::encode(
        &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256),
        &json!({
            "sub": subject.to_string(),
            "exp": Utc::now().timestamp() + 3_600,
            "scopes": scopes,
        }),
        &jsonwebtoken::EncodingKey::from_secret(SECRET.as_bytes()),
    )
    .unwrap()
}

async fn get(router: &axum::Router, uri: &str, token: Option<&str>) -> (StatusCode, Value) {
    let mut request = Request::builder().method("GET").uri(uri);
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    let response = router
        .clone()
        .oneshot(request.body(axum::body::Body::empty()).unwrap())
        .await
        .expect("responds");
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).expect("json body"))
}

async fn add_tenant(registry: &DbRegistry, id: Uuid, name: &str, schema: &str, status: &str) {
    registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.tenants (id, name, tier, target_schema_name, status) \
             VALUES ('{id}', '{name}', 'STARTUP_POOL', '{schema}', '{status}')"
        ))
        .await
        .unwrap();
}

async fn provision(registry: &Arc<DbRegistry>, id: Uuid, name: &str, schema: &str) {
    add_tenant(registry, id, name, schema, "ACTIVE").await;
    assert!(
        core_lib::db::provision_startup_pool_tenant(registry, id, schema)
            .await
            .unwrap()
            .success
    );
}

/// One run row: `(provider_id, model_id, effective_provider_id,
/// effective_model_id, tokens_used, prompt_tokens, completion_tokens,
/// days_ago)`; `None` columns are NULL.
type RunRow<'a> = (
    Option<&'a str>,
    Option<&'a str>,
    Option<&'a str>,
    Option<&'a str>,
    i64,
    i64,
    i64,
    i64,
);

fn text(value: Option<&str>) -> String {
    value.map_or_else(|| "NULL".to_string(), |v| format!("'{v}'"))
}

async fn insert_runs(registry: &DbRegistry, schema: &str, rows: &[RunRow<'_>]) {
    let conversation = Uuid::new_v4();
    let owner = Uuid::new_v4();
    let mut sql = format!(
        "INSERT INTO \"{schema}\".ai_conversations (id, owner_user_id) \
         VALUES ('{conversation}', '{owner}');"
    );
    for (provider, model, eff_provider, eff_model, tokens, prompt, completion, days_ago) in rows {
        sql.push_str(&format!(
            "INSERT INTO \"{schema}\".ai_runs (conversation_id, status, mode, provider_id, \
             model_id, effective_provider_id, effective_model_id, tokens_used, prompt_tokens, \
             completion_tokens, proposed_by_user_id, started_at) VALUES ('{conversation}', \
             'COMPLETED', 'ASK', {}, {}, {}, {}, {tokens}, {prompt}, {completion}, '{owner}', \
             NOW() - INTERVAL '{days_ago} days');",
            text(*provider),
            text(*model),
            text(*eff_provider),
            text(*eff_model),
        ));
    }
    let conn = registry.dedicated_tenant_pool_connection().await.unwrap();
    conn.execute_unprepared(&sql).await.expect("runs inserted");
}

/// Eval runs: `(provider, model, tokens, days_ago)`.
async fn insert_evals(registry: &DbRegistry, schema: &str, rows: &[(&str, &str, i64, i64)]) {
    let dataset = Uuid::new_v4();
    let entity = Uuid::new_v4();
    let mut sql = format!(
        "INSERT INTO \"{schema}\".agent_eval_datasets (dataset_id, entity_id, name, provenance, \
         fixture_hash, approved_by_kind, approved_by_id, created_by_kind, created_by_id) VALUES \
         ('{dataset}', '{entity}', 'usage-{dataset}', 'SYNTHETIC_APPROVED', 'hash', 'USER', \
         'approver', 'USER', 'creator');"
    );
    for (provider, model, tokens, days_ago) in rows {
        let run = Uuid::new_v4();
        sql.push_str(&format!(
            "INSERT INTO \"{schema}\".agent_eval_runs (run_id, entity_id, dataset_id, provider, \
             model, max_cost_micros, max_tokens, max_cases, state, tokens, created_by_kind, \
             created_by_id, created_utc) VALUES ('{run}', '{entity}', '{dataset}', '{provider}', \
             '{model}', 1000000, 1000000, 10, 'COMPLETED', {tokens}, 'USER', 'creator', \
             NOW() - INTERVAL '{days_ago} days');"
        ));
    }
    let conn = registry.dedicated_tenant_pool_connection().await.unwrap();
    conn.execute_unprepared(&sql).await.expect("eval runs inserted");
}

fn chat_row(provider: &str, model: &str, runs: i64, tokens: i64, prompt: i64, completion: i64) -> Value {
    json!({
        "provider_id": provider,
        "model_id": model,
        "runs": runs,
        "tokens": tokens,
        "prompt_tokens": prompt,
        "completion_tokens": completion,
    })
}

#[tokio::test]
async fn admin_rolls_ai_usage_up_per_workspace_with_eval_spend_apart() {
    if common::docker_tests_disabled() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return;
    }
    std::env::set_var("CORE_DEV_AUTH", "1");
    std::env::set_var(core_lib::auth::JWT_SIGNING_SECRET_ENV, SECRET);

    let name = "admin_ai_usage";
    let (_container, base_url, host, port_raw) = start_postgres().await;
    let port: u16 = port_raw.parse().unwrap();
    let catalog_db = format!("{name}_global_catalog");
    let pool_db = format!("{name}_tenant_pool");
    create_database(&base_url, &catalog_db).await;
    create_database(&base_url, &pool_db).await;
    let settings = settings_for(&host, port, &catalog_db, &pool_db);
    let registry = Arc::new(DbRegistry::from_settings(&settings).await.expect("registry"));
    assert!(core_lib::db::bootstrap(&registry).await.unwrap().success);

    let tenant_a = Uuid::new_v4();
    let tenant_b = Uuid::new_v4();
    provision(&registry, tenant_a, "Alpha Traders", "admin_usage_a").await;
    provision(&registry, tenant_b, "Beta Books", "admin_usage_b").await;
    let provisioning = Uuid::new_v4();
    add_tenant(&registry, provisioning, "Gamma", "admin_usage_c", "PROVISIONING").await;
    let failed = Uuid::new_v4();
    add_tenant(&registry, failed, "Delta", "admin_usage_d", "FAILED").await;
    // ACTIVE in the catalog, but its schema was never created.
    let broken = Uuid::new_v4();
    add_tenant(&registry, broken, "Epsilon", "admin_usage_missing", "ACTIVE").await;

    insert_runs(
        &registry,
        "admin_usage_a",
        &[
            // Effective values win over the selector.
            (None, Some("gpt-4o-mini"), Some("platform-azure"), Some("gpt-4o"), 120, 100, 20, 0),
            (None, None, Some("platform-azure"), Some("gpt-4o"), 30, 10, 20, 1),
            // A run older than the accounting columns falls back to model_id.
            (None, Some("gpt-legacy"), None, None, 50, 0, 0, 2),
            // Nothing recorded at all.
            (None, None, None, None, 5, 0, 0, 3),
            // No provider resolved: stays visible as "none".
            (None, None, Some("none"), None, 0, 0, 0, 0),
            // Outside a 7-day window, inside a 60-day one.
            (None, None, Some("platform-azure"), Some("gpt-4o"), 1_000, 900, 100, 40),
        ],
    )
    .await;
    insert_evals(
        &registry,
        "admin_usage_a",
        &[
            ("hosted", "gpt-4o", 1_000, 0),
            ("hosted", "gpt-4o", 500, 2),
            ("mock", "m", 7, 40),
        ],
    )
    .await;
    insert_runs(
        &registry,
        "admin_usage_b",
        &[(None, None, Some("mock"), Some("mock-model"), 999, 900, 99, 0)],
    )
    .await;
    insert_evals(&registry, "admin_usage_b", &[("mock", "m", 77, 0)]).await;

    let today = Utc::now().date_naive();
    let week = metrics::window_start(today, 7);

    // Tenant A over 7 days: grouped on effective values, legacy and empty
    // rows fall back, nothing of B's, nothing older than the window.
    let a = metrics::tenant_ai_usage_report(&registry, tenant_a, 7, week)
        .await
        .unwrap();
    assert_eq!(a["tenant_id"], tenant_a.to_string());
    assert_eq!(a["range_days"], 7);
    assert_eq!(a["available"], true);
    assert_eq!(a["unavailable_reason"], Value::Null);
    assert_eq!(a["runs"], 5);
    assert_eq!(a["tokens"], 205);
    assert_eq!(a["prompt_tokens"], 110);
    assert_eq!(a["completion_tokens"], 40);
    assert_eq!(
        a["by_provider_model"],
        json!([
            chat_row("platform-azure", "gpt-4o", 2, 150, 110, 40),
            chat_row("none", "unknown", 1, 0, 0, 0),
            chat_row("unknown", "gpt-legacy", 1, 50, 0, 0),
            chat_row("unknown", "unknown", 1, 5, 0, 0),
        ])
    );
    assert_eq!(
        a["eval"],
        json!({
            "runs": 2,
            "tokens": 1_500,
            "by_provider_model": [
                {"provider_id": "hosted", "model_id": "gpt-4o", "runs": 2, "tokens": 1_500}
            ],
        })
    );

    // A wider window takes in the older chat and eval rows.
    let a60 = metrics::tenant_ai_usage_report(
        &registry,
        tenant_a,
        60,
        metrics::window_start(today, 60),
    )
    .await
    .unwrap();
    assert_eq!(a60["runs"], 6);
    assert_eq!(a60["tokens"], 1_205);
    assert_eq!(a60["eval"]["runs"], 3);
    assert_eq!(a60["eval"]["tokens"], 1_507);

    // Tenant B sees only its own rows.
    let b = metrics::tenant_ai_usage_report(&registry, tenant_b, 7, week)
        .await
        .unwrap();
    assert_eq!(
        b["by_provider_model"],
        json!([chat_row("mock", "mock-model", 1, 999, 900, 99)])
    );
    assert_eq!(b["eval"]["tokens"], 77);

    // A provisioning or failed workspace answers with zeros, not an error.
    for (id, reason) in [
        (provisioning, "workspace_provisioning"),
        (failed, "workspace_failed"),
    ] {
        let body = metrics::tenant_ai_usage_report(&registry, id, 7, week)
            .await
            .unwrap();
        assert_eq!(body["available"], false);
        assert_eq!(body["unavailable_reason"], reason);
        assert_eq!(body["runs"], 0);
        assert_eq!(body["eval"]["runs"], 0);
    }

    // An unknown workspace is not found; an ACTIVE one whose schema is
    // missing is an internal error, never a fabricated zero.
    let unknown = metrics::tenant_ai_usage_report(&registry, Uuid::new_v4(), 7, week).await;
    assert!(matches!(unknown, Err(AdminError::NotFound(_))), "{unknown:?}");
    let missing = metrics::tenant_ai_usage_report(&registry, broken, 7, week).await;
    assert!(matches!(missing, Err(AdminError::Internal(_))), "{missing:?}");

    // The lower-level read returns the same series as the report.
    let usage = metrics::tenant_ai_usage(
        &registry,
        tenant_a.to_string(),
        core_lib::admin::sql::ts_param(week),
    )
    .await
    .unwrap();
    assert_eq!(usage.eval_tokens(), 1_500);
    assert_eq!(usage.tokens(), 205);
    assert_eq!(usage.prompt_tokens(), 110);

    // Through the router: the admin gate, parsing, then the report.
    let router = axum::Router::new()
        .merge(admin::router())
        .with_state(core_lib::AppState {
            schema: Arc::new(core_lib::graphql::build_schema()),
            registry: Some(registry.clone()),
            auth_verifier: None,
            media_backend: None,
            runner: None,
            local: None,
        });
    let operator = Uuid::new_v4();
    registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.platform_admins (user_id, granted_by) \
             VALUES ('{operator}', 'test')"
        ))
        .await
        .unwrap();
    let token = admin_token(operator, &["platform:admin"]);
    let uri = format!("/api/v2/admin/tenants/{tenant_a}/ai-usage?days=7");

    let (status, body) = get(&router, &uri, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    // A valid token without the scope, and a scoped token whose subject is
    // not an active platform admin, are both refused.
    let (status, _) = get(&router, &uri, Some(&admin_token(operator, &["ledger:read"]))).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = get(
        &router,
        &uri,
        Some(&admin_token(Uuid::new_v4(), &["platform:admin"])),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, body) = get(&router, &uri, Some(&token)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, a);
    let (status, body) = get(
        &router,
        &format!("/api/v2/admin/tenants/{tenant_a}/ai-usage"),
        Some(&token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["range_days"], 30);

    for bad in [
        "/api/v2/admin/tenants/not-a-uuid/ai-usage".to_string(),
        format!("/api/v2/admin/tenants/{tenant_a}/ai-usage?days=0"),
        format!("/api/v2/admin/tenants/{tenant_a}/ai-usage?days=366"),
    ] {
        let (status, body) = get(&router, &bad, Some(&token)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
        assert_eq!(body["error"]["code"], "INVALID");
    }
    let (status, body) = get(
        &router,
        &format!("/api/v2/admin/tenants/{}/ai-usage", Uuid::new_v4()),
        Some(&token),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error"]["code"], "NOT_FOUND");
    let (status, body) = get(
        &router,
        &format!("/api/v2/admin/tenants/{provisioning}/ai-usage"),
        Some(&token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["available"], false);

    // The overview: chat totals and by_model keep their shape, eval spend is
    // its own series, the ranking covers only sampled workspaces, and the
    // workspace whose schema is missing is skipped, not fatal.
    let (status, overview) = get(&router, "/api/v2/admin/metrics/overview?days=7", Some(&token)).await;
    assert_eq!(status, StatusCode::OK, "{overview}");
    let ai = &overview["ai"];
    assert_eq!(ai["runs"], 6);
    assert_eq!(ai["tokens"], 1_204);
    // Bootstrap's own workspace is sampled too (with no runs, so unranked).
    let active = registry
        .catalog
        .query_one(sea_orm::Statement::from_string(
            sea_orm::DbBackend::Postgres,
            "SELECT COUNT(*)::bigint AS n FROM global_catalog.tenants WHERE status = 'ACTIVE'",
        ))
        .await
        .unwrap()
        .unwrap()
        .try_get::<i64>("", "n")
        .unwrap();
    assert_eq!(ai["sampled_tenants"], active - 1);
    assert_eq!(ai["skipped_tenants"], 1);
    assert_eq!(ai["capped"], false);
    assert_eq!(ai["by_tenant_scope"], "sampled");
    assert_eq!(
        ai["by_model"],
        json!([
            {"model_id": "gpt-4o", "runs": 2, "tokens": 150},
            {"model_id": "unknown", "runs": 2, "tokens": 5},
            {"model_id": "gpt-legacy", "runs": 1, "tokens": 50},
            {"model_id": "mock-model", "runs": 1, "tokens": 999},
        ])
    );
    let pairs = ai["by_provider_model"].as_array().unwrap();
    assert_eq!(pairs.len(), 5);
    assert_eq!(pairs[0], chat_row("platform-azure", "gpt-4o", 2, 150, 110, 40));
    assert_eq!(
        ai["eval"],
        json!({
            "runs": 3,
            "tokens": 1_577,
            "by_provider_model": [
                {"provider_id": "hosted", "model_id": "gpt-4o", "runs": 2, "tokens": 1_500},
                {"provider_id": "mock", "model_id": "m", "runs": 1, "tokens": 77},
            ],
        })
    );
    assert_eq!(
        ai["by_tenant"],
        json!([
            {"tenant_id": tenant_a.to_string(), "name": "Alpha Traders", "runs": 5,
             "tokens": 205, "eval_runs": 2, "eval_tokens": 1_500},
            {"tenant_id": tenant_b.to_string(), "name": "Beta Books", "runs": 1,
             "tokens": 999, "eval_runs": 1, "eval_tokens": 77},
        ])
    );
}
