//! Live integration test for enterprise-silo provisioning: the existence
//! pre-check, the autocommit administrative connection, its immediate close, and
//! the idempotence of a second run.
//!
//! This is the Rust port of the Legacy
//! `test_silo_provisioning_idempotency_integration`, kept an **example** test
//! rather than a property because every claim below is about one concrete
//! end-to-end sequence against a real server, and none of it varies over
//! generated input. It stands up one PostgreSQL through `testcontainers`, drives
//! [`provision_enterprise_silo_tenant`] over the configured [`Registry`], and
//! asserts the four obligations of Requirements 4.18 and 4.19 that a mocked
//! connection cannot reach.
//!
//! # The four obligations, and what makes each observable
//!
//! * **The `pg_database` existence pre-check actually happens.**
//!   `CREATE DATABASE` has no `IF NOT EXISTS` clause, so a second create against
//!   an existing name is a hard `42P04` error. Two things therefore witness the
//!   check: the second run over the same DSN *succeeds*, and — the stronger
//!   witness — provisioning a silo whose database this process created
//!   **out of band**, carrying a marker table the provisioner knows nothing
//!   about, also succeeds with that marker table and the database's `oid`
//!   intact. The create was skipped, not attempted and swallowed, and the
//!   existing database was neither dropped nor recreated.
//!
//! * **The administrative connection executes in autocommit.** The test first
//!   establishes the premise on this very server: `CREATE DATABASE` inside an
//!   explicit transaction fails with `25001`. A *successful* create over the
//!   provisioner's administrative connection is then itself the evidence that no
//!   `BEGIN` was ever issued on it.
//!
//! * **That connection is closed immediately and never serves tenant traffic.**
//!   The administrative DSN carries a distinguishing `application_name`, which
//!   makes its backends countable in `pg_stat_activity`. The counter is shown to
//!   be non-vacuous first — this test opens a connection with the same DSN and
//!   watches the count go one, then zero — and is then `0` after every
//!   provisioning call, including after subsequent tenant traffic has flowed
//!   over the registry. A memoized administrative connection would still be an
//!   idle pooled backend and would be counted; the tenant traffic is visibly
//!   served by backends carrying the *silo* DSN's own `application_name` against
//!   the silo database instead.
//!
//! * **The second run is an idempotent success that changes nothing.** Same
//!   database `oid`, same table set in the silo's [`SILO_SCHEMA`], same recorded
//!   `db_connection_string`, `success: true`, and `error: None`.
//!
//! The ported fixtures are the Legacy ones: one container whose superuser holds
//! `CREATEDB` and doubles as the elevated administrative role, an
//! `admin_dsn` pointing at the maintenance database, a `silo_dsn` naming a
//! `silo_<uuid>` database that does not yet exist, a seeded `ENTERPRISE_SILO`
//! tenant row with a placeholder schema and a null `db_connection_string`, and
//! the four canonical template tables asserted inside the new database — here
//! widened to the whole ported template, of which those four are a subset.
//!
//! Toolchain resilience: when neither `FINOPS_DB_SILO_PROVISIONING_TEST_URL` nor
//! a usable testcontainers runtime is available the test reports the skip and
//! returns, mirroring the crate's other DB-backed tests.
//!
//! **Validates: Requirements 4.18, 4.19**

use std::{collections::BTreeSet, env};

use finops_db::{
    SILO_SCHEMA, build_registry, migrations::m0001_create_tenant_template_tables::TEMPLATE_TABLES,
    provisioning::provision_enterprise_silo_tenant, upgrade_global_catalog,
};
use sqlx::{Connection, PgPool, Row, postgres::PgPoolOptions};
use testcontainers::{
    ContainerAsync, GenericImage, ImageExt,
    core::{IntoContainerPort, WaitFor},
    runners::AsyncRunner,
};
use uuid::Uuid;

const TEST_DATABASE_URL_ENV: &str = "FINOPS_DB_SILO_PROVISIONING_TEST_URL";
const POSTGRES_PORT: u16 = 5432;

/// The maintenance database the administrative DSN targets, exactly as the
/// Legacy fixture used the container's default database.
const MAINTENANCE_DATABASE: &str = "postgres";

/// `application_name` markers. The administrative one makes the provisioner's
/// short-lived admin backend countable; the tenant one makes the registry's
/// memoized silo backends countable; the observer one keeps this test's own
/// introspection connections out of both counts.
const ADMIN_APP_NAME: &str = "finops_silo_admin";
const TENANT_APP_NAME: &str = "finops_silo_tenant";
const OBSERVER_APP_NAME: &str = "finops_silo_observer";

/// The four canonical `Tenant_Schema_Template` tables the Legacy test asserted;
/// the ported template is a superset, and both are checked.
const LEGACY_TEMPLATE_TABLES: [&str; 4] = [
    "events",
    "chart_of_accounts",
    "projected_ledger_entries",
    "bridge_messages",
];

/// `25001`, `active_sql_transaction`: what PostgreSQL raises for a
/// `CREATE DATABASE` inside an explicit transaction block.
const ACTIVE_SQL_TRANSACTION: &str = "25001";

/// The table this test creates inside an out-of-band silo database, which
/// survives provisioning only if the existence pre-check skipped the create.
const MARKER_TABLE: &str = "pre_existing_marker";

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
            .with_env_var("POSTGRES_DB", MAINTENANCE_DATABASE)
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

    /// A DSN for `database` tagged with `application_name`, which is what makes
    /// the connections opened from it countable in `pg_stat_activity`.
    fn dsn(&self, database: &str, application_name: &str) -> String {
        format!(
            "postgresql://postgres:postgres@{}:{}/{database}?application_name={application_name}",
            self.host, self.port
        )
    }

    /// Point both configured targets at this instance, which is what
    /// [`build_registry`] reads. Provisioning is only reachable through a
    /// `Registry`, so the configured construction path is exercised rather than
    /// bypassed; the silo connection is resolved lazily from `silo_dsn`.
    fn export_settings(&self) {
        let port = self.port.to_string();
        for prefix in ["GLOBAL_CATALOG", "TENANT_POOL"] {
            for (suffix, value) in [
                ("HOST", self.host.as_str()),
                ("PORT", port.as_str()),
                ("DB", MAINTENANCE_DATABASE),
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

// ---------------------------------------------------------------------------
// Introspection helpers
// ---------------------------------------------------------------------------

async fn observer_pool(url: &str) -> PgPool {
    PgPoolOptions::new()
        .max_connections(2)
        .connect(url)
        .await
        .expect("the introspection pool should connect")
}

/// Run one statement in autocommit over `pool`.
async fn execute(pool: &PgPool, sql: &str) {
    sqlx::query(sql)
        .execute(pool)
        .await
        .unwrap_or_else(|error| panic!("admin SQL failed: {error}; sql={sql}"));
}

/// The database's `oid`, rendered as text because `sqlx` is configured here
/// without the numeric OID type. `None` when no such database exists.
async fn database_oid(pool: &PgPool, database: &str) -> Option<String> {
    sqlx::query("SELECT oid::text AS oid FROM pg_database WHERE datname = $1")
        .bind(database)
        .fetch_optional(pool)
        .await
        .expect("pg_database should be readable")
        .map(|row| row.get::<String, _>("oid"))
}

/// How many backends carry `application_name`, optionally narrowed to one
/// database.
async fn backend_count(pool: &PgPool, application_name: &str, database: Option<&str>) -> i64 {
    sqlx::query(
        "SELECT count(*) AS total FROM pg_stat_activity \
         WHERE application_name = $1 AND ($2::text IS NULL OR datname = $2)",
    )
    .bind(application_name)
    .bind(database)
    .fetch_one(pool)
    .await
    .expect("pg_stat_activity should be readable")
    .get::<i64, _>("total")
}

async fn table_names(pool: &PgPool, schema: &str) -> BTreeSet<String> {
    sqlx::query(
        "SELECT table_name FROM information_schema.tables \
         WHERE table_schema = $1 AND table_type = 'BASE TABLE'",
    )
    .bind(schema)
    .fetch_all(pool)
    .await
    .expect("information_schema should be readable")
    .into_iter()
    .map(|row| row.get::<String, _>("table_name"))
    .collect()
}

/// The `db_connection_string` recorded for one tenant, which is the value the
/// resolver routes an enterprise silo on.
async fn recorded_dsn(pool: &PgPool, tenant_id: Uuid) -> Option<String> {
    sqlx::query("SELECT db_connection_string FROM global_catalog.tenants WHERE id = $1::uuid")
        .bind(tenant_id.to_string())
        .fetch_one(pool)
        .await
        .expect("the tenant row should be readable")
        .get::<Option<String>, _>("db_connection_string")
}

/// Seed one `ENTERPRISE_SILO` tenant with a placeholder schema and a null DSN,
/// exactly as the Legacy fixture did: provisioning records the DSN only on
/// success.
async fn insert_silo_tenant(pool: &PgPool, name: &str, placeholder_schema: &str) -> Uuid {
    let tenant_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO global_catalog.tenants \
         (id, name, tier, target_schema_name, db_connection_string) \
         VALUES ($1::uuid, $2, CAST($3 AS global_catalog.tenant_tier), $4, NULL)",
    )
    .bind(tenant_id.to_string())
    .bind(name)
    .bind("ENTERPRISE_SILO")
    .bind(placeholder_schema)
    .execute(pool)
    .await
    .expect("the silo tenant row should be insertable");
    tenant_id
}

/// Every table a silo at template head must hold.
fn expected_silo_tables() -> BTreeSet<String> {
    TEMPLATE_TABLES
        .iter()
        .map(|table| (*table).to_owned())
        .chain(["seaql_migrations".to_owned()])
        .collect()
}

// ---------------------------------------------------------------------------
// The test
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn silo_provisioning_checks_existence_closes_its_admin_connection_and_is_idempotent() {
    let harness = match PostgresHarness::start().await {
        Ok(harness) => harness,
        Err(error) => {
            eprintln!(
                "silo provisioning integration test skipped because neither {TEST_DATABASE_URL_ENV} nor a usable testcontainers runtime is available: {error}"
            );
            return;
        }
    };
    let observer = observer_pool(&harness.dsn(MAINTENANCE_DATABASE, OBSERVER_APP_NAME)).await;
    harness.export_settings();
    let registry = build_registry()
        .await
        .expect("the configured registry should open");
    upgrade_global_catalog(registry.global_catalog.as_ref())
        .await
        .expect("the Global Catalog should reach head");

    let admin_dsn = harness.dsn(MAINTENANCE_DATABASE, ADMIN_APP_NAME);
    let fresh_database = format!("silo_{}", Uuid::new_v4().simple());
    let fresh_dsn = harness.dsn(&fresh_database, TENANT_APP_NAME);
    let existing_database = format!("silo_{}", Uuid::new_v4().simple());
    let existing_dsn = harness.dsn(&existing_database, TENANT_APP_NAME);

    // ---- Premise: CREATE DATABASE cannot run in a transaction block --------
    // This is what makes a *successful* create over the provisioner's admin
    // connection evidence that no BEGIN was ever issued on it.
    let mut txn = observer
        .begin()
        .await
        .expect("an explicit transaction should open");
    let in_transaction = sqlx::query(&format!("CREATE DATABASE {fresh_database}"))
        .execute(&mut *txn)
        .await
        .expect_err("CREATE DATABASE must be refused inside a transaction block");
    assert_eq!(
        in_transaction
            .as_database_error()
            .and_then(|error| error.code())
            .as_deref(),
        Some(ACTIVE_SQL_TRANSACTION),
        "the autocommit premise must hold on this server: {in_transaction}"
    );
    txn.rollback().await.expect("the probe should roll back");

    // ---- Premise: the admin backend counter is not vacuous -----------------
    // A connection opened from the very DSN the provisioner uses is visible
    // while it lives and gone once closed, so a count of zero after
    // provisioning is a real observation rather than a blind spot.
    let probe = sqlx::postgres::PgConnection::connect(&admin_dsn)
        .await
        .expect("the admin DSN should be connectable");
    assert_eq!(
        backend_count(&observer, ADMIN_APP_NAME, None).await,
        1,
        "a live connection from the admin DSN must be countable"
    );
    probe.close().await.expect("the probe should close");
    assert_eq!(
        backend_count(&observer, ADMIN_APP_NAME, None).await,
        0,
        "a closed connection from the admin DSN must stop being counted"
    );

    // ---- First run: the database is created (Requirement 4.18) -------------
    let fresh_tenant = insert_silo_tenant(
        &observer,
        &format!("enterprise-{fresh_database}"),
        "placeholder_fresh",
    )
    .await;
    assert_eq!(
        database_oid(&observer, &fresh_database).await,
        None,
        "the silo database must not exist before provisioning"
    );

    let first = provision_enterprise_silo_tenant(
        &registry,
        registry.global_catalog.as_ref(),
        fresh_tenant,
        &fresh_dsn,
        &admin_dsn,
    )
    .await;
    assert!(
        first.success,
        "the first silo provisioning must succeed: {first:?}"
    );
    assert_eq!(first.error, None);
    assert_eq!(first.tenant_id, fresh_tenant);

    // The create succeeded, which on a server that refuses CREATE DATABASE in a
    // transaction block means the admin connection was in autocommit.
    let fresh_oid = database_oid(&observer, &fresh_database)
        .await
        .expect("the silo database must exist after provisioning");

    // ---- The admin connection is closed and serves no tenant traffic -------
    assert_eq!(
        backend_count(&observer, ADMIN_APP_NAME, None).await,
        0,
        "the administrative connection must be closed immediately after use \
         (Requirement 4.18), and a memoized one would still be an idle backend"
    );
    assert!(
        backend_count(&observer, TENANT_APP_NAME, Some(&fresh_database)).await >= 1,
        "the template must have been applied over the registry's own silo \
         connection, which is a different connection from the administrative one \
         (Requirement 4.19)"
    );
    assert_eq!(
        backend_count(&observer, ADMIN_APP_NAME, Some(&fresh_database)).await,
        0,
        "the administrative connection must never reach the silo database \
         (Requirement 4.19)"
    );

    // ---- The silo holds the template and the DSN was recorded --------------
    let silo_observer = observer_pool(&harness.dsn(&fresh_database, OBSERVER_APP_NAME)).await;
    let fresh_tables = table_names(&silo_observer, SILO_SCHEMA).await;
    assert_eq!(
        fresh_tables,
        expected_silo_tables(),
        "the silo's {SILO_SCHEMA} schema must hold the whole tenant template"
    );
    for table in LEGACY_TEMPLATE_TABLES {
        assert!(
            fresh_tables.contains(table),
            "the Legacy fixture's table {table:?} must be present: {fresh_tables:?}"
        );
    }
    assert_eq!(
        recorded_dsn(&observer, fresh_tenant).await.as_deref(),
        Some(fresh_dsn.as_str()),
        "the single catalog write records the DSN the resolver routes on"
    );

    // ---- Second run: an idempotent success that changes nothing ------------
    // A second CREATE DATABASE would fail with 42P04, so success here is the
    // existence pre-check being reached before the create.
    let second = provision_enterprise_silo_tenant(
        &registry,
        registry.global_catalog.as_ref(),
        fresh_tenant,
        &fresh_dsn,
        &admin_dsn,
    )
    .await;
    assert!(
        second.success,
        "a second run must be a success no-op: {second:?}"
    );
    assert_eq!(second.error, None);
    assert_eq!(
        database_oid(&observer, &fresh_database).await.as_deref(),
        Some(fresh_oid.as_str()),
        "the existing silo database must be neither recreated nor replaced"
    );
    assert_eq!(
        table_names(&silo_observer, SILO_SCHEMA).await,
        fresh_tables,
        "a second run must leave the silo's tables unchanged"
    );
    assert_eq!(
        recorded_dsn(&observer, fresh_tenant).await.as_deref(),
        Some(fresh_dsn.as_str()),
        "a second run must record the same DSN"
    );
    assert_eq!(
        backend_count(&observer, ADMIN_APP_NAME, None).await,
        0,
        "the second run's administrative connection must also be closed immediately"
    );

    // ---- The pre-check skips the create for a database it did not create ----
    // The database and its marker table exist before provisioning runs, so a
    // surviving marker and an unchanged oid show the create was skipped rather
    // than attempted, and the existing database left alone.
    execute(&observer, &format!("CREATE DATABASE {existing_database}")).await;
    let out_of_band = observer_pool(&harness.dsn(&existing_database, OBSERVER_APP_NAME)).await;
    execute(
        &out_of_band,
        &format!("CREATE TABLE {MARKER_TABLE} (witness integer NOT NULL)"),
    )
    .await;
    let existing_oid = database_oid(&observer, &existing_database)
        .await
        .expect("the out-of-band database should exist");
    let existing_tenant = insert_silo_tenant(
        &observer,
        &format!("enterprise-{existing_database}"),
        "placeholder_existing",
    )
    .await;

    let adopted = provision_enterprise_silo_tenant(
        &registry,
        registry.global_catalog.as_ref(),
        existing_tenant,
        &existing_dsn,
        &admin_dsn,
    )
    .await;
    assert!(
        adopted.success,
        "provisioning into an existing database must succeed, which requires the \
         pg_database pre-check to precede the create: {adopted:?}"
    );
    assert_eq!(
        database_oid(&observer, &existing_database).await.as_deref(),
        Some(existing_oid.as_str()),
        "the pre-existing database must be neither dropped nor recreated"
    );
    let adopted_tables = table_names(&out_of_band, SILO_SCHEMA).await;
    assert!(
        adopted_tables.contains(MARKER_TABLE),
        "the marker table must survive, proving CREATE DATABASE was skipped: {adopted_tables:?}"
    );
    assert!(
        expected_silo_tables().is_subset(&adopted_tables),
        "the template must still have been applied into the adopted silo: {adopted_tables:?}"
    );
    assert_eq!(
        recorded_dsn(&observer, existing_tenant).await.as_deref(),
        Some(existing_dsn.as_str())
    );
    assert_eq!(
        backend_count(&observer, ADMIN_APP_NAME, None).await,
        0,
        "no administrative backend may linger after any provisioning call"
    );

    // ---- Cleanup -----------------------------------------------------------
    registry.close_all().await;
    silo_observer.close().await;
    out_of_band.close().await;
    // The registry's silo pools are closed, so nothing but a stray backend could
    // hold these databases; FORCE keeps teardown deterministic either way.
    for database in [&fresh_database, &existing_database] {
        execute(
            &observer,
            &format!("DROP DATABASE IF EXISTS {database} WITH (FORCE)"),
        )
        .await;
    }
    observer.close().await;
    drop(harness);
}
