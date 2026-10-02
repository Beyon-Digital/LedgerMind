//! P02 — fixture proofs on real PostgreSQL.
//!
//! Proves the harness's isolated tenant/silo fixtures behave correctly:
//! provisioning, scoped round-trips through the real routing path,
//! cross-tenant isolation, broken-fixture loud failure, and repeatable
//! teardown that leaves no customer data.

mod common;
mod finance_harness;

use finance_harness::assertions::{scoped_rows, table_exists};
use finance_harness::fixtures::FinanceHarness;
use sea_orm::ConnectionTrait;

#[tokio::test]
async fn pool_and_silo_fixtures_provision_and_round_trip() {
    let Some(h) = FinanceHarness::boot("fixtures_round_trip").await else {
        return;
    };

    let pool = h.pool_tenant("pool-a").await;
    let silo = h.silo_tenant("silo-a").await;
    assert!(pool.schema.starts_with(&format!("fin_t_{}_", h.run_id)));

    // Real routing path: write a chart row into each tenant through
    // `resolve_target` + `with_tenant_connection` (pool: SET LOCAL
    // search_path; silo: dedicated DSN connection).
    for fixture in [&pool, &silo] {
        h.scoped(fixture, |tx| {
            Box::pin(async move {
                sea_orm::ConnectionTrait::execute(
                    tx,
                    sea_orm::Statement::from_string(
                        sea_orm::DatabaseBackend::Postgres,
                        "INSERT INTO chart_of_accounts \
                         (account_number, account_name, account_type) \
                         VALUES ('1000', 'Harness Cash', 'ASSET')"
                            .to_string(),
                    ),
                )
                .await
                .map_err(|e| core_lib::errors::PersistenceError::Storage(e.to_string()))?;
                Ok::<_, core_lib::errors::PersistenceError>(())
            })
        })
        .await
        .expect("scoped write commits");
    }

    // Scoped reads see each tenant's own row (and only that row).
    for fixture in [&pool, &silo] {
        let conn = match fixture.dsn.clone() {
            Some(dsn) => h.registry.silo(&dsn).await.expect("silo conn"),
            None => h.pool_conn().await,
        };
        let rows = scoped_rows(&conn, &fixture.schema, "chart_of_accounts")
            .await
            .expect("scoped rows read");
        assert!(
            rows.iter().any(|r| r.contains(",1000,")),
            "{} must see its own row: {rows:?}",
            fixture.label
        );
    }

    h.shutdown().await;
}

#[tokio::test]
async fn pool_tenants_are_isolated_and_teardown_leaves_nothing() {
    let Some(h) = FinanceHarness::boot("fixtures_isolation").await else {
        return;
    };

    let a = h.pool_tenant("iso-a").await;
    let b = h.pool_tenant("iso-b").await;
    assert_ne!(a.schema, b.schema, "fixtures must isolate schemas");

    // Distinct marker rows per tenant.
    let conn = h.pool_conn().await;
    for (fixture, marker) in [(&a, "A-MARKER"), (&b, "B-MARKER")] {
        conn.execute_unprepared(&format!(
            "INSERT INTO \"{}\".chart_of_accounts \
             (account_number, account_name, account_type) \
             VALUES ('{marker}', 'iso', 'ASSET')",
            fixture.schema
        ))
        .await
        .expect("marker insert");
    }

    // A-scoped read never observes B's rows (routing-level isolation).
    let rows = scoped_rows(&conn, &a.schema, "chart_of_accounts")
        .await
        .expect("a rows");
    assert!(rows.iter().any(|r| r.contains("A-MARKER")));
    assert!(
        !rows.iter().any(|r| r.contains("B-MARKER")),
        "tenant A must never see tenant B: {rows:?}"
    );

    // Teardown removes the catalog row AND the schema — repeatable fixtures
    // leave no customer data behind.
    h.teardown_tenant(&a).await;
    assert!(
        !table_exists(&conn, &a.schema, "chart_of_accounts")
            .await
            .expect("exists check"),
        "schema must be dropped at teardown"
    );
    let row = h
        .registry
        .catalog
        .query_one(sea_orm::Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT count(*)::bigint AS n FROM global_catalog.tenants WHERE id = $1::uuid",
            [a.tenant_id.to_string().into()],
        ))
        .await
        .expect("catalog read")
        .expect("count row");
    let n: i64 = row.try_get("", "n").expect("n");
    assert_eq!(n, 0, "catalog row must be gone after teardown");

    h.shutdown().await;
}

/// Acceptance: a deliberately broken fixture fails loudly — never a vacuous
/// pass. The catalog row resolves (valid schema name) but the schema was
/// never created, so the scoped read must surface a real engine error.
#[tokio::test]
async fn broken_fixture_fails_loudly() {
    let Some(h) = FinanceHarness::boot("fixtures_broken").await else {
        return;
    };

    let broken = h.unprovisioned_tenant("ghost").await;
    // `SET LOCAL search_path` to the missing schema succeeds (search_path is
    // lazy); the first unqualified name lookup must surface a real
    // relation-does-not-exist error.
    let result: Result<(), core_lib::errors::PersistenceError> = h
        .scoped(&broken, |tx| {
            Box::pin(async move {
                sea_orm::ConnectionTrait::query_all(
                    tx,
                    sea_orm::Statement::from_string(
                        sea_orm::DatabaseBackend::Postgres,
                        "SELECT account_number FROM chart_of_accounts".to_string(),
                    ),
                )
                .await
                .map_err(|e| core_lib::errors::PersistenceError::Storage(e.to_string()))?;
                Ok::<_, core_lib::errors::PersistenceError>(())
            })
        })
        .await;

    let err = result.expect_err("broken fixture must fail, not pass vacuously");
    let msg = err.to_string();
    assert!(
        msg.contains("does not exist") || msg.contains("relation"),
        "expected a real relation error, got: {msg}"
    );

    h.shutdown().await;
}
