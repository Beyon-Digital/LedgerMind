//! Live assertions on provisioning order and bootstrap idempotence.
//!
//! Provisioning has exactly one behaviour worth guarding, and it is an
//! *ordering* one: the Global Catalog write that marks a tenant provisioned is
//! the last statement, so a failure anywhere before it leaves the tenant
//! unmarked. That is unobservable without a real PostgreSQL, because it depends
//! on a migration transaction actually rolling back and on the catalog row
//! actually retaining its prior values. This test asserts exactly that, plus the
//! idempotence that makes retrying safe, and nothing about the ported DDL, which
//! `tenant_template_migration_structure` and `migrator_target_binding` cover.
//!
//! Five live behaviours are asserted that no DB-free test can reach:
//!
//! * [`bootstrap`] on an empty database brings the Global Catalog to head,
//!   inserts exactly one seed `STARTUP_POOL` row keyed by `target_schema_name`,
//!   and provisions that schema with the full template (Requirement 4.21);
//! * a second [`bootstrap`] reports success with `created == false`, returns the
//!   same `tenant_id`, and leaves exactly one row and one schema whose object
//!   snapshot is byte-identical (Requirement 4.22);
//! * re-provisioning an already-provisioned tenant is a success no-op that
//!   changes no table, constraint, or index (Requirement 4.17);
//! * when the template cannot apply, [`provision_startup_pool_tenant`] returns
//!   `success: false` rather than unwinding and the tenant's catalog row keeps
//!   its previous `target_schema_name` and `db_connection_string` — the write
//!   was never reached, and the failed target gains no template table
//!   (Requirements 4.15, 4.16, 4.20);
//! * the seed row records `db_connection_string IS NULL`, which is what keeps a
//!   startup-pool tenant routed to the shared pool (Requirement 4.15).
//!
//! An unsafe schema name is rejected before any SQL is issued: no schema of that
//! shape appears and the injected fragment leaves no trace.
//!
//! Toolchain resilience: when neither `FINOPS_DB_PROVISIONING_TEST_URL` nor a
//! usable testcontainers runtime is available the test reports the skip and
//! returns, mirroring the crate's other DB-backed tests.
//!
//! **Validates: Requirements 4.15, 4.17, 4.20, 4.21**

use std::{collections::BTreeSet, env};

use finops_db::{
    build_registry,
    migrations::{GLOBAL_CATALOG_SCHEMA, m0001_create_tenant_template_tables::TEMPLATE_TABLES},
    provisioning::{
        DEFAULT_SEED_SCHEMA, SEED_TENANT_NAME, bootstrap, provision_startup_pool_tenant,
    },
};
use sqlx::{PgPool, Row, postgres::PgPoolOptions};
use testcontainers::{
    ContainerAsync, GenericImage, ImageExt,
    core::{IntoContainerPort, WaitFor},
    runners::AsyncRunner,
};
use uuid::Uuid;

const TEST_DATABASE_URL_ENV: &str = "FINOPS_DB_PROVISIONING_TEST_URL";
const POSTGRES_PORT: u16 = 5432;

/// A schema pre-seeded with a conflicting `events` table, so the template's
/// `CREATE TABLE events` fails and the catalog write is never reached.
const BLOCKED_SCHEMA: &str = "tenant_blocked";
/// The value the blocked tenant's row must still carry after that failure.
const UNTOUCHED_SCHEMA: &str = "tenant_untouched";
const UNTOUCHED_DSN: &str = "postgresql://untouched.invalid/marker";
const UNSAFE_SCHEMA: &str = "tenant_injected; DROP SCHEMA public CASCADE";

struct PostgresHarness {
    host: String,
    port: u16,
    _container: Option<ContainerAsync<GenericImage>>,
}

impl PostgresHarness {
    async fn start() -> Result<Self, String> {
        if let Ok(url) = env::var(TEST_DATABASE_URL_ENV)
            && !url.trim().is_empty()
        {
            let parsed = url::Url::parse(&url)
                .map_err(|error| format!("{TEST_DATABASE_URL_ENV} is not a URL: {error}"))?;
            return Ok(Self {
                host: parsed
                    .host_str()
                    .ok_or_else(|| format!("{TEST_DATABASE_URL_ENV} names no host"))?
                    .to_owned(),
                port: parsed.port().unwrap_or(POSTGRES_PORT),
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
            .map_err(|error| format!("could not resolve PostgreSQL container host: {error}"))?
            .to_string();
        let port = container
            .get_host_port_ipv4(POSTGRES_PORT)
            .await
            .map_err(|error| format!("could not resolve PostgreSQL container port: {error}"))?;

        Ok(Self {
            host,
            port,
            _container: Some(container),
        })
    }

    fn url(&self) -> String {
        format!(
            "postgresql://postgres:postgres@{}:{}/postgres",
            self.host, self.port
        )
    }

    /// Point both configured targets at this instance, which is what
    /// [`build_registry`] reads. Provisioning is only reachable through a
    /// `Registry`, so exercising the configured construction path is the point
    /// rather than an inconvenience.
    fn export_settings(&self) {
        let port = self.port.to_string();
        for prefix in ["GLOBAL_CATALOG", "TENANT_POOL"] {
            for (suffix, value) in [
                ("HOST", self.host.as_str()),
                ("PORT", port.as_str()),
                ("DB", "postgres"),
                ("USER", "postgres"),
                ("PASSWORD", "postgres"),
            ] {
                // SAFETY: this test binary runs one test, so no other thread of
                // this process observes the environment while it is mutated.
                unsafe { env::set_var(format!("{prefix}_{suffix}"), value) };
            }
        }
    }
}

async fn admin_pool(url: &str) -> PgPool {
    PgPoolOptions::new()
        .max_connections(2)
        .connect(url)
        .await
        .expect("the introspection pool should connect")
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

async fn schema_exists(pool: &PgPool, schema: &str) -> bool {
    sqlx::query("SELECT 1 FROM information_schema.schemata WHERE schema_name = $1")
        .bind(schema)
        .fetch_optional(pool)
        .await
        .expect("information_schema should be readable")
        .is_some()
}

/// Every object of `schema` that idempotence must preserve.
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

/// The seed rows matching `schema`, as `(id, name, tier, dsn_is_null)`.
async fn seed_rows(pool: &PgPool, schema: &str) -> Vec<(Uuid, String, String, bool)> {
    // `sqlx` is configured without its `uuid` feature here, so ids cross the
    // wire as text and are parsed back in process.
    sqlx::query(
        "SELECT id::text AS id, name, tier::text AS tier, db_connection_string \
         FROM global_catalog.tenants WHERE target_schema_name = $1",
    )
    .bind(schema)
    .fetch_all(pool)
    .await
    .expect("the seeded catalog should be readable")
    .into_iter()
    .map(|row| {
        (
            row.get::<String, _>("id")
                .parse::<Uuid>()
                .expect("a stored tenant id should parse"),
            row.get::<String, _>("name"),
            row.get::<String, _>("tier"),
            row.get::<Option<String>, _>("db_connection_string")
                .is_none(),
        )
    })
    .collect()
}

/// The `(target_schema_name, db_connection_string)` pair of one tenant row.
async fn routing_columns(pool: &PgPool, tenant_id: Uuid) -> (String, Option<String>) {
    let row = sqlx::query(
        "SELECT target_schema_name, db_connection_string \
         FROM global_catalog.tenants WHERE id = $1::uuid",
    )
    .bind(tenant_id.to_string())
    .fetch_one(pool)
    .await
    .expect("the tenant row should be readable");
    (
        row.get::<String, _>("target_schema_name"),
        row.get::<Option<String>, _>("db_connection_string"),
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn provisioning_writes_the_catalog_last_and_bootstrap_is_idempotent() {
    let harness = match PostgresHarness::start().await {
        Ok(harness) => harness,
        Err(error) => {
            eprintln!(
                "provisioning/bootstrap test skipped because neither {TEST_DATABASE_URL_ENV} nor a usable testcontainers runtime is available: {error}"
            );
            return;
        }
    };
    let pool = admin_pool(&harness.url()).await;
    harness.export_settings();
    let registry = build_registry()
        .await
        .expect("the configured registry should open");

    // ---- First bootstrap: catalog at head, one seed row, one schema ---------
    let first = bootstrap(&registry, DEFAULT_SEED_SCHEMA).await;
    assert!(
        first.success,
        "bootstrap should succeed on an empty database: {first:?}"
    );
    assert!(first.created, "the first run must insert the seed row");
    assert_eq!(first.schema_name, DEFAULT_SEED_SCHEMA);
    let seed_tenant = first
        .tenant_id
        .expect("a successful bootstrap names its tenant");

    assert!(
        table_names(&pool, GLOBAL_CATALOG_SCHEMA)
            .await
            .contains("tenants"),
        "bootstrap must bring the Global Catalog to head first"
    );
    let expected_tables: BTreeSet<String> = TEMPLATE_TABLES
        .iter()
        .map(|table| (*table).to_owned())
        .chain(["seaql_migrations".to_owned()])
        .collect();
    assert_eq!(
        table_names(&pool, DEFAULT_SEED_SCHEMA).await,
        expected_tables,
        "the seed schema must hold the whole template plus its own version table"
    );
    assert_eq!(
        seed_rows(&pool, DEFAULT_SEED_SCHEMA).await,
        vec![(
            seed_tenant,
            SEED_TENANT_NAME.to_owned(),
            "STARTUP_POOL".to_owned(),
            true
        )],
        "exactly one seed row must exist, pooled and therefore with a null DSN"
    );

    // ---- Second bootstrap: no duplicate row, no duplicate schema -----------
    let before = object_snapshot(&pool, DEFAULT_SEED_SCHEMA).await;
    let second = bootstrap(&registry, DEFAULT_SEED_SCHEMA).await;
    assert!(
        second.success,
        "a second bootstrap should succeed: {second:?}"
    );
    assert!(
        !second.created,
        "a second run must recognize the row the first inserted"
    );
    assert_eq!(
        second.tenant_id,
        Some(seed_tenant),
        "the seed tenant must be identical across runs"
    );
    assert_eq!(
        seed_rows(&pool, DEFAULT_SEED_SCHEMA).await.len(),
        1,
        "a second bootstrap must create no duplicate tenant row"
    );
    assert_eq!(
        object_snapshot(&pool, DEFAULT_SEED_SCHEMA).await,
        before,
        "a second bootstrap must leave every object identical"
    );

    // ---- Re-provisioning an existing target is a success no-op -------------
    let reprovision = provision_startup_pool_tenant(
        &registry,
        &registry.global_catalog,
        seed_tenant,
        DEFAULT_SEED_SCHEMA,
    )
    .await;
    assert!(
        reprovision.success,
        "re-provisioning an existing schema must succeed: {reprovision:?}"
    );
    assert_eq!(
        reprovision.schema_name.as_deref(),
        Some(DEFAULT_SEED_SCHEMA)
    );
    assert_eq!(
        object_snapshot(&pool, DEFAULT_SEED_SCHEMA).await,
        before,
        "re-provisioning must leave the existing schema and tables unchanged"
    );
    assert_eq!(
        routing_columns(&pool, seed_tenant).await,
        (DEFAULT_SEED_SCHEMA.to_owned(), None),
        "the marking write records the schema and clears the DSN"
    );

    // ---- A failure before the write leaves the tenant unmarked -------------
    let blocked_tenant = Uuid::new_v4();
    sqlx::query(&format!("CREATE SCHEMA {BLOCKED_SCHEMA}"))
        .execute(&pool)
        .await
        .expect("the blocked schema should be creatable");
    sqlx::query(&format!(
        "CREATE TABLE {BLOCKED_SCHEMA}.events (conflicting integer NOT NULL)"
    ))
    .execute(&pool)
    .await
    .expect("the conflicting table should be creatable");
    sqlx::query(
        "INSERT INTO global_catalog.tenants \
         (id, name, tier, db_connection_string, target_schema_name) \
         VALUES ($1::uuid, 'blocked tenant', 'STARTUP_POOL', $2, $3)",
    )
    .bind(blocked_tenant.to_string())
    .bind(UNTOUCHED_DSN)
    .bind(UNTOUCHED_SCHEMA)
    .execute(&pool)
    .await
    .expect("the blocked tenant row should be insertable");

    let blocked = provision_startup_pool_tenant(
        &registry,
        &registry.global_catalog,
        blocked_tenant,
        BLOCKED_SCHEMA,
    )
    .await;
    assert!(
        !blocked.success,
        "a template that cannot apply must fail: {blocked:?}"
    );
    assert!(
        blocked
            .error
            .as_deref()
            .is_some_and(|error| error.starts_with("template application failed:")),
        "the failure must be reported as a value, not unwound: {blocked:?}"
    );
    assert_eq!(
        routing_columns(&pool, blocked_tenant).await,
        (UNTOUCHED_SCHEMA.to_owned(), Some(UNTOUCHED_DSN.to_owned())),
        "the catalog write is last, so a failure before it must leave the row unmarked"
    );
    assert!(
        !table_names(&pool, BLOCKED_SCHEMA)
            .await
            .contains("chart_of_accounts"),
        "the failed template transaction must roll back entirely"
    );

    // ---- An unsafe schema never reaches the database -----------------------
    let rejected = provision_startup_pool_tenant(
        &registry,
        &registry.global_catalog,
        seed_tenant,
        UNSAFE_SCHEMA,
    )
    .await;
    assert!(!rejected.success);
    assert!(
        rejected
            .error
            .as_deref()
            .is_some_and(|error| error.starts_with("invalid schema name:")),
        "{rejected:?}"
    );
    assert!(
        !schema_exists(&pool, UNSAFE_SCHEMA).await
            && !schema_exists(&pool, "tenant_injected").await,
        "a rejected identifier must reach no connection"
    );
    assert!(
        schema_exists(&pool, "public").await,
        "the injected fragment must never have executed"
    );
    assert_eq!(
        routing_columns(&pool, seed_tenant).await,
        (DEFAULT_SEED_SCHEMA.to_owned(), None),
        "a rejected identifier must not disturb an already-provisioned row"
    );

    registry.close_all().await;
    pool.close().await;
    drop(harness);
}
