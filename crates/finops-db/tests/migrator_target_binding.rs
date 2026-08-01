//! Live assertions on the two migrators and their target binding.
//!
//! [`upgrade_global_catalog`] and [`upgrade_tenant_template`] are the only
//! places where a migration set meets a target, so what they must be shown to do
//! is observable only against a real PostgreSQL: the version table has to be
//! resident in the *target's* schema, the same template has to apply into
//! *several* targets of one database, and a second invocation has to change
//! nothing. This test asserts exactly that, and nothing about the ported DDL
//! itself, which `global_catalog_migration_structure` and
//! `tenant_template_migration_structure` already cover.
//!
//! Four live behaviours are asserted that no DB-free test can reach:
//!
//! * `seaql_migrations` is created inside the target schema and carries that
//!   set's versions, while `public` acquires no version table of its own
//!   (Requirement 4.7);
//! * the tenant template applies into two differently named targets of one
//!   database and each target's unqualified `uuid_generate_v4()` column defaults
//!   resolve — the database-scoped `uuid-ossp` extension is pinned to `public`
//!   once, so the revision's bare `CREATE EXTENSION IF NOT EXISTS` no-oping for
//!   the second target is harmless (Requirement 4.8);
//! * re-invoking either migrator against a target already at head changes no
//!   object and no version row, and returns success (Requirement 4.9);
//! * the transaction-scoped binding reverts: the connection that ran the
//!   upgrades is left with its original `search_path`, so a pooled connection is
//!   returned exactly as it was borrowed.
//!
//! An unsafe target name is rejected before any SQL is issued: no schema of that
//! shape appears and the injected fragment leaves no trace.
//!
//! Toolchain resilience: when neither `FINOPS_DB_MIGRATION_TEST_URL` nor a usable
//! testcontainers runtime is available the test reports the skip and returns,
//! mirroring the crate's existing DB-backed properties P1 and P2.
//!
//! **Validates: Requirements 4.6, 4.7, 4.8, 4.9**

use std::{collections::BTreeSet, env};

use finops_db::{
    PersistenceError,
    migrations::{
        GLOBAL_CATALOG_SCHEMA, m0001_create_global_catalog,
        m0001_create_tenant_template_tables::{self, TEMPLATE_TABLES},
        m0002_enforce_events_append_only,
    },
    upgrade_global_catalog, upgrade_tenant_template,
};
use sea_orm::{ConnectOptions, ConnectionTrait, Database, DatabaseConnection, Statement};
use sqlx::{PgPool, Row, postgres::PgPoolOptions};
use testcontainers::{
    ContainerAsync, GenericImage, ImageExt,
    core::{IntoContainerPort, WaitFor},
    runners::AsyncRunner,
};

const TEST_DATABASE_URL_ENV: &str = "FINOPS_DB_MIGRATION_TEST_URL";
const POSTGRES_PORT: u16 = 5432;

/// Two differently named targets of one database, standing for two pool schemas.
const FIRST_TARGET: &str = "tenant_migrator_first";
const SECOND_TARGET: &str = "tenant_migrator_second";

struct PostgresHarness {
    url: String,
    _container: Option<ContainerAsync<GenericImage>>,
}

impl PostgresHarness {
    async fn start() -> Result<Self, String> {
        if let Ok(url) = env::var(TEST_DATABASE_URL_ENV)
            && !url.trim().is_empty()
        {
            return Ok(Self {
                url,
                _container: None,
            });
        }

        let container = GenericImage::new("postgres", "16-alpine")
            .with_exposed_port(POSTGRES_PORT.tcp())
            .with_wait_for(WaitFor::message_on_stderr(
                "database system is ready to accept connections",
            ))
            .with_env_var("POSTGRES_USER", "postgres")
            .with_env_var("POSTGRES_PASSWORD", "postgres")
            .with_env_var("POSTGRES_DB", "postgres")
            .start()
            .await
            .map_err(|error| format!("testcontainers could not start PostgreSQL: {error}"))?;
        let host = container
            .get_host()
            .await
            .map_err(|error| format!("could not resolve PostgreSQL container host: {error}"))?;
        let port = container
            .get_host_port_ipv4(POSTGRES_PORT)
            .await
            .map_err(|error| format!("could not resolve PostgreSQL container port: {error}"))?;

        Ok(Self {
            url: format!("postgresql://postgres:postgres@{host}:{port}/postgres"),
            _container: Some(container),
        })
    }
}

async fn admin_pool(url: &str) -> PgPool {
    PgPoolOptions::new()
        .max_connections(2)
        .connect(url)
        .await
        .expect("the introspection pool should connect")
}

/// One SeaORM connection pinned to a single session, so that a leaked binding
/// would be visible on the very connection the upgrades ran on.
async fn migrator_connection(url: &str) -> DatabaseConnection {
    let mut options = ConnectOptions::new(url.to_owned());
    options.max_connections(1).min_connections(1);
    Database::connect(options)
        .await
        .expect("the migrator connection should open")
}

async fn strings(pool: &PgPool, sql: &str, bind: &str) -> Vec<String> {
    sqlx::query(sql)
        .bind(bind)
        .fetch_all(pool)
        .await
        .expect("catalog introspection should succeed")
        .into_iter()
        .map(|row| row.get::<String, _>(0))
        .collect()
}

async fn table_names(pool: &PgPool, schema: &str) -> BTreeSet<String> {
    strings(
        pool,
        "SELECT table_name FROM information_schema.tables \
         WHERE table_schema = $1 AND table_type = 'BASE TABLE'",
        schema,
    )
    .await
    .into_iter()
    .collect()
}

/// The versions recorded in `schema.seaql_migrations`, in recorded order.
async fn recorded_versions(pool: &PgPool, schema: &str) -> Vec<String> {
    sqlx::query(&format!(
        "SELECT version FROM {schema}.seaql_migrations ORDER BY applied_at, version"
    ))
    .fetch_all(pool)
    .await
    .unwrap_or_else(|error| panic!("{schema}.seaql_migrations should be readable: {error}"))
    .into_iter()
    .map(|row| row.get::<String, _>("version"))
    .collect()
}

async fn table_exists(pool: &PgPool, schema: &str, table: &str) -> bool {
    sqlx::query(
        "SELECT 1 FROM information_schema.tables \
         WHERE table_schema = $1 AND table_name = $2",
    )
    .bind(schema)
    .bind(table)
    .fetch_optional(pool)
    .await
    .expect("information_schema should be readable")
    .is_some()
}

async fn schema_exists(pool: &PgPool, schema: &str) -> bool {
    sqlx::query("SELECT 1 FROM information_schema.schemata WHERE schema_name = $1")
        .bind(schema)
        .fetch_optional(pool)
        .await
        .expect("information_schema should be readable")
        .is_some()
}

/// The one schema the database-scoped `uuid-ossp` extension resides in.
async fn uuid_ossp_schema(pool: &PgPool) -> String {
    sqlx::query(
        "SELECT n.nspname::text AS schema FROM pg_extension e \
         JOIN pg_namespace n ON n.oid = e.extnamespace WHERE e.extname = 'uuid-ossp'",
    )
    .fetch_one(pool)
    .await
    .expect("the pinned uuid-ossp extension should exist")
    .get::<String, _>("schema")
}

/// A snapshot of every object of `schema` that idempotence must preserve:
/// tables, columns with their types and defaults, constraints, and indexes.
async fn object_snapshot(pool: &PgPool, schema: &str) -> Vec<String> {
    let mut snapshot = Vec::new();
    snapshot.extend(
        strings(
            pool,
            "SELECT table_name || '|' || column_name || '|' || data_type || '|' \
             || coalesce(numeric_precision::text, '') || '|' \
             || coalesce(numeric_scale::text, '') || '|' || is_nullable || '|' \
             || coalesce(column_default, '') \
             FROM information_schema.columns WHERE table_schema = $1",
            schema,
        )
        .await,
    );
    snapshot.extend(
        strings(
            pool,
            "SELECT conname || '|' || pg_get_constraintdef(c.oid) \
             FROM pg_constraint c JOIN pg_namespace n ON n.oid = c.connamespace \
             WHERE n.nspname = $1",
            schema,
        )
        .await,
    );
    snapshot.extend(
        strings(
            pool,
            "SELECT indexdef FROM pg_indexes WHERE schemaname = $1",
            schema,
        )
        .await,
    );
    snapshot.sort();
    snapshot
}

/// Insert relying on the target's unqualified `uuid_generate_v4()` default; this
/// is what silently breaks when a later target cannot resolve the extension.
async fn insert_defaulted_account(pool: &PgPool, schema: &str, account_number: &str) {
    sqlx::query(&format!(
        "INSERT INTO {schema}.chart_of_accounts (account_number, account_name, account_type) \
         VALUES ($1, 'migrator target binding', 'ASSET')"
    ))
    .bind(account_number)
    .execute(pool)
    .await
    .unwrap_or_else(|error| {
        panic!("{schema}.chart_of_accounts must default its id from uuid_generate_v4(): {error}")
    });
}

async fn session_search_path(conn: &DatabaseConnection) -> String {
    conn.query_one(Statement::from_string(
        sea_orm::DatabaseBackend::Postgres,
        "SHOW search_path",
    ))
    .await
    .expect("SHOW search_path should succeed")
    .expect("SHOW search_path should return a row")
    .try_get::<String>("", "search_path")
    .expect("search_path should decode")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn migrators_bind_their_target_and_stay_idempotent() {
    let harness = match PostgresHarness::start().await {
        Ok(harness) => harness,
        Err(error) => {
            eprintln!(
                "migrator target-binding test skipped because neither {TEST_DATABASE_URL_ENV} nor a usable testcontainers runtime is available: {error}"
            );
            return;
        }
    };
    let pool = admin_pool(&harness.url).await;
    let conn = migrator_connection(&harness.url).await;
    let baseline_search_path = session_search_path(&conn).await;

    // ---- Global Catalog: its own schema, its own version table -------------
    upgrade_global_catalog(&conn)
        .await
        .expect("the Global Catalog upgrade should apply to an empty database");
    assert_eq!(
        recorded_versions(&pool, GLOBAL_CATALOG_SCHEMA).await,
        vec![m0001_create_global_catalog::MIGRATION_NAME],
        "the Global Catalog version table must live in global_catalog and record its own set"
    );
    assert!(
        table_exists(&pool, GLOBAL_CATALOG_SCHEMA, "tenants").await,
        "the ported Global Catalog tables must be present"
    );
    assert!(
        !table_exists(&pool, "public", "seaql_migrations").await,
        "version tracking must be per-schema: public must acquire no version table"
    );

    // ---- Tenant template: two targets of one database ----------------------
    for target in [FIRST_TARGET, SECOND_TARGET] {
        upgrade_tenant_template(&conn, target)
            .await
            .unwrap_or_else(|error| {
                panic!("the tenant template should apply into {target}: {error}")
            });
    }
    assert_eq!(
        uuid_ossp_schema(&pool).await,
        "public",
        "the database-scoped extension must be pinned to the one schema every target keeps resolvable"
    );

    let expected_tables: BTreeSet<String> = TEMPLATE_TABLES
        .iter()
        .map(|table| (*table).to_owned())
        .chain(["seaql_migrations".to_owned()])
        .collect();
    let expected_versions = vec![
        m0001_create_tenant_template_tables::MIGRATION_NAME,
        m0002_enforce_events_append_only::MIGRATION_NAME,
    ];
    for target in [FIRST_TARGET, SECOND_TARGET] {
        assert_eq!(
            table_names(&pool, target).await,
            expected_tables,
            "{target} must hold the template tables plus its own version table"
        );
        assert_eq!(
            recorded_versions(&pool, target).await,
            expected_versions,
            "{target} must record both template versions in its own schema"
        );
        // The second target is the one that breaks when the extension's schema
        // stops being resolvable, because the revision's bare
        // `CREATE EXTENSION IF NOT EXISTS` no-ops for it.
        insert_defaulted_account(&pool, target, "acct-0001").await;
    }
    assert!(
        !table_exists(&pool, "public", "events").await,
        "the target leads the search path, so no template object may land in public"
    );

    // ---- Idempotence: a target at head changes nothing ---------------------
    let before: Vec<Vec<String>> = vec![
        object_snapshot(&pool, GLOBAL_CATALOG_SCHEMA).await,
        object_snapshot(&pool, FIRST_TARGET).await,
        object_snapshot(&pool, SECOND_TARGET).await,
    ];
    upgrade_global_catalog(&conn)
        .await
        .expect("re-running the Global Catalog upgrade at head must succeed");
    for target in [FIRST_TARGET, SECOND_TARGET] {
        upgrade_tenant_template(&conn, target)
            .await
            .unwrap_or_else(|error| {
                panic!("re-running the template at head must succeed: {error}")
            });
    }
    let after: Vec<Vec<String>> = vec![
        object_snapshot(&pool, GLOBAL_CATALOG_SCHEMA).await,
        object_snapshot(&pool, FIRST_TARGET).await,
        object_snapshot(&pool, SECOND_TARGET).await,
    ];
    assert_eq!(
        after, before,
        "a second application must leave every table, column, constraint, and index identical"
    );
    assert_eq!(
        recorded_versions(&pool, GLOBAL_CATALOG_SCHEMA).await,
        vec![m0001_create_global_catalog::MIGRATION_NAME],
        "a no-op upgrade must record no additional version"
    );
    for target in [FIRST_TARGET, SECOND_TARGET] {
        assert_eq!(
            recorded_versions(&pool, target).await,
            expected_versions,
            "a no-op upgrade must record no additional version in {target}"
        );
    }

    // ---- The binding reverts with the transaction --------------------------
    assert_eq!(
        session_search_path(&conn).await,
        baseline_search_path,
        "SET LOCAL must revert on commit, leaving the connection as it was borrowed"
    );

    // ---- An unsafe target never reaches the database -----------------------
    let unsafe_target = "tenant_injected; DROP SCHEMA public CASCADE";
    let error = upgrade_tenant_template(&conn, unsafe_target)
        .await
        .expect_err("an unsafe target must be rejected");
    assert!(matches!(
        error,
        PersistenceError::UnsafeSchemaName(ref rejected) if rejected == unsafe_target
    ));
    assert!(
        !schema_exists(&pool, unsafe_target).await
            && !schema_exists(&pool, "tenant_injected").await,
        "a rejected identifier must reach no connection"
    );
    assert!(
        schema_exists(&pool, "public").await,
        "the injected fragment must never have executed"
    );

    conn.close()
        .await
        .expect("the migrator connection should close");
    pool.close().await;
    drop(harness);
}
