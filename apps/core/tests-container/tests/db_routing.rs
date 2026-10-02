//! Data-plane routing properties (tasks 3.5/3.6).
//!
//! * **Property 5 (cross-tenant invisibility)** — rows of tenant B are never
//!   visible through tenant A's scoped connection. Validates: Requirements 6.1, 6.4.
//! * **Property 7 (bootstrap idempotency)** — a second run is a success no-op
//!   with no duplicate seed row. Validates: Requirement 12.4.
//!
//! Silo no-fallback (Property 6) is covered at the unit level in
//! `src/db/routing.rs` via catalog-row fixtures; the container-backed suite
//! here exercises the full registry + scoped-connection path.

mod common;

use common::{create_database, settings_for, start_postgres};
use sea_orm::{ConnectionTrait, Statement};
use uuid::Uuid;

async fn exec(conn: &sea_orm::DatabaseConnection, sql: &str) {
    ConnectionTrait::execute(
        conn,
        Statement::from_string(sea_orm::DatabaseBackend::Postgres, sql.to_string()),
    )
    .await
    .expect("statement executes");
}

#[tokio::test]
async fn cross_tenant_invisibility_and_bootstrap_idempotency() {
    if std::env::var("SKIP_DOCKER_TESTS").is_ok() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return;
    }
    let (_container, base_url, host, port_raw) = start_postgres().await;
    let port: u16 = port_raw.parse().unwrap();

    create_database(&base_url, "route_global_catalog").await;
    create_database(&base_url, "route_tenant_pool").await;
    let settings = settings_for(&host, port, "route_global_catalog", "route_tenant_pool");
    let registry = core_lib::db::DbRegistry::from_settings(&settings)
        .await
        .expect("registry");

    // --- Bootstrap twice: idempotent seed (Property 7) ----------------------
    let first = core_lib::db::bootstrap(&registry)
        .await
        .expect("bootstrap #1");
    let second = core_lib::db::bootstrap(&registry)
        .await
        .expect("bootstrap #2");

    assert!(first.success);
    assert!(second.success);
    assert_eq!(first.tenant_id, second.tenant_id, "seed row reused");
    assert!(
        !second.created,
        "second run must not re-insert the seed row"
    );

    let count_rows = ConnectionTrait::query_one(
        &registry.catalog,
        Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT count(*) AS n FROM global_catalog.tenants WHERE name = 'Seed Tenant'"
                .to_string(),
        ),
    )
    .await
    .expect("count")
    .expect("row");
    let n: i64 = count_rows.try_get("", "n").expect("n");
    assert_eq!(n, 1, "exactly one seed tenant row after two runs");

    // --- Cross-tenant invisibility (Property 5) ------------------------------
    // Two pool tenants with distinct schemas.
    let tenant_a = Uuid::new_v4();
    let tenant_b = Uuid::new_v4();
    for (id, schema) in [(tenant_a, "tenant_route_a"), (tenant_b, "tenant_route_b")] {
        exec(
            &registry.catalog,
            &format!(
                "INSERT INTO global_catalog.tenants (id, name, tier, target_schema_name) \
                 VALUES ('{id}', '{schema}-name', 'STARTUP_POOL', '{schema}')"
            ),
        )
        .await;
        let provisioned = core_lib::db::provision_startup_pool_tenant(&registry, id, schema)
            .await
            .expect("provision");
        assert!(provisioned.success);
    }

    // Seed marker accounts into each tenant's own schema directly.
    exec(
        &registry.dedicated_tenant_pool_connection().await.unwrap(),
        "INSERT INTO \"tenant_route_a\".chart_of_accounts (account_number, account_name, account_type) \
         VALUES ('A-ONLY', 'Tenant A secret', 'ASSET')",
    )
    .await;
    exec(
        &registry.dedicated_tenant_pool_connection().await.unwrap(),
        "INSERT INTO \"tenant_route_b\".chart_of_accounts (account_number, account_name, account_type) \
         VALUES ('B-ONLY', 'Tenant B secret', 'ASSET')",
    )
    .await;

    let ctx_a = core_lib::auth::TenantContext {
        user_id: "user-routing".into(),
        tenant_id: tenant_a.to_string(),
        schema_name: "tenant_route_a".into(),
        scopes: vec!["ledger:read".into()],
    };

    let target = core_lib::db::routing::resolve_target(&registry, &ctx_a)
        .await
        .expect("target resolves");
    let visible = core_lib::db::with_tenant_connection(&registry, target, |tx| {
        Box::pin(async move {
            let rows = ConnectionTrait::query_all(
                tx,
                Statement::from_string(
                    sea_orm::DatabaseBackend::Postgres,
                    "SELECT account_number FROM chart_of_accounts".to_string(),
                ),
            )
            .await
            .expect("select");
            let numbers: Vec<String> = rows
                .iter()
                .map(|r| r.try_get::<String>("", "account_number").expect("col"))
                .collect();
            Ok::<Vec<String>, core_lib::errors::PersistenceError>(numbers)
        })
    })
    .await
    .expect("scoped query runs");

    assert!(
        visible.contains(&"A-ONLY".to_string()),
        "tenant A sees its own rows: {visible:?}"
    );
    assert!(
        !visible.iter().any(|n| n == "B-ONLY"),
        "tenant A must never see tenant B's rows: {visible:?}"
    );

    // --- Unknown tenant / non-UUID resolution (Requirement 6.3) --------------
    let ghost = core_lib::auth::TenantContext {
        user_id: "u".into(),
        tenant_id: Uuid::new_v4().to_string(), // valid UUID, absent from catalog
        schema_name: String::new(),
        scopes: vec![],
    };
    let err = core_lib::db::routing::resolve_target(&registry, &ghost)
        .await
        .expect_err("unknown tenant must not resolve");
    assert!(
        matches!(err, core_lib::errors::PersistenceError::TenantResolution(_)),
        "got {err:?}"
    );

    let garbage = core_lib::auth::TenantContext {
        tenant_id: "not-a-uuid".into(),
        ..ghost
    };
    let err = core_lib::db::routing::resolve_target(&registry, &garbage)
        .await
        .expect_err("non-uuid tenant must not resolve");
    assert!(matches!(
        err,
        core_lib::errors::PersistenceError::TenantResolution(_)
    ));

    // --- Silo routing errors (Requirement 6.2): null DSN never falls back ----
    let silo_broken = Uuid::new_v4();
    exec(
        &registry.catalog,
        &format!(
            "INSERT INTO global_catalog.tenants (id, name, tier, db_connection_string, target_schema_name) \
             VALUES ('{silo_broken}', 'broken-silo', 'ENTERPRISE_SILO', NULL, 'ignored')"
        ),
    )
    .await;
    let ctx_silo = core_lib::auth::TenantContext {
        user_id: "u".into(),
        tenant_id: silo_broken.to_string(),
        schema_name: String::new(),
        scopes: vec![],
    };
    let err = core_lib::db::routing::resolve_target(&registry, &ctx_silo)
        .await
        .expect_err("null-DSN silo must fail");
    assert!(
        matches!(err, core_lib::errors::PersistenceError::SiloRouting(_)),
        "got {err:?}"
    );

    registry.dispose_all().await;
}
