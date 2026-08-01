//! Live properties on migration idempotence, per-target version isolation, the
//! append-only `events` contract, and the monetary column type.
//!
//! These are the `finops-db` half of property **P10** together with the two
//! migration-level obligations the Legacy suite proved with Hypothesis against a
//! container-backed PostgreSQL. All three are driven exclusively through the
//! [`upgrade_global_catalog`] and [`upgrade_tenant_template`] entry points, the
//! only places where a migration set meets a target, so what is asserted is the
//! behaviour a release engineer actually invokes rather than the behaviour of a
//! migration called directly.
//!
//! # The three properties
//!
//! * **P10, idempotence half** — *for any* tenant schema, the object snapshot
//!   after applying the template twice equals the snapshot after one
//!   application over tables, columns, constraints, indexes, enums, and
//!   triggers; the second application records no additional version; applying
//!   into that target leaves an independent target's `seaql_migrations` table
//!   untouched; and two independent *empty databases* receive byte-identical
//!   Global Catalog schemas (Requirements 4.7, 4.10, 4.14).
//! * **Append-only** — *for any* `events` row set and *any* `UPDATE`/`DELETE`
//!   statement shape reaching an existing row, the statement is rejected with
//!   the `restrict_violation` the ported trigger raises and the table snapshot
//!   is unchanged, while the fresh `INSERT` that seeded the rows was accepted
//!   (Requirement 4.13).
//! * **Monetary columns** — *for all* monetary columns of a freshly migrated
//!   target, `information_schema` reports `numeric(28,4)`, while the advisory
//!   `match_confidence` column stays `numeric(5,4)` and is therefore shown not
//!   to have been swept into the monetary set (Requirement 4.11).
//!
//! # Ported fixtures
//!
//! This file is the Rust port of the Legacy `test_db_migration_idempotency_property`
//! and `test_db_append_only_events_property` fixtures, run through
//! `testcontainers-rs` against the same `postgres:16-alpine` image and the same
//! assertions (Requirement 12.16): the Legacy canonical-structure comparison —
//! tables, columns, enums, constraints, indexes, *and triggers* — becomes
//! [`object_snapshot`], its non-vacuity guard on the `events_append_only`
//! trigger is preserved, and its savepoint choreography (accepted `INSERT`,
//! rejected mutation inside a nested savepoint, rollback, re-read, compare)
//! is reproduced statement for statement.
//!
//! # Shape of the run
//!
//! Each property owns one container and one migrated fixture reused across every
//! generated case, so a run costs one PostgreSQL start rather than one per case.
//! Generation is a fixed-seed ChaCha `TestRunner`, matching properties P1 and P2
//! in `crate::tenant`, so a counterexample is reproducible from the seed printed
//! with the failure. The container is dropped from inside the Tokio runtime,
//! because the testcontainers teardown is asynchronous and panics when dropped
//! outside a reactor.
//!
//! Toolchain resilience: when neither `FINOPS_DB_P10_TEST_URL` nor a usable
//! testcontainers runtime is available each property reports the skip and
//! returns, mirroring the crate's existing DB-backed properties.
//!
//! **Validates: Requirements 4.7, 4.10, 4.11, 4.13, 4.14, 12.16**

use std::env;

use finops_db::{
    migrations::{
        GLOBAL_CATALOG_SCHEMA, m0001_create_tenant_template_tables,
        m0002_enforce_events_append_only,
    },
    upgrade_global_catalog, upgrade_tenant_template,
};
use m0001_create_tenant_template_tables::{
    CONFIDENCE_PRECISION, MONETARY_COLUMNS, MONETARY_PRECISION, MONETARY_SCALE,
};
use m0002_enforce_events_append_only::EVENTS_APPEND_ONLY_TRIGGER;
use proptest::{
    collection::btree_set,
    prelude::*,
    string::string_regex,
    test_runner::{Config, RngAlgorithm, RngSeed, TestRunner},
};
use sea_orm::{ConnectOptions, Database, DatabaseConnection};
use sqlx::{PgConnection, PgPool, Row, postgres::PgPoolOptions};
use testcontainers::{
    ContainerAsync, GenericImage, ImageExt,
    core::{IntoContainerPort, WaitFor},
    runners::AsyncRunner,
};
use tokio::runtime::Runtime;
use url::Url;

const TEST_DATABASE_URL_ENV: &str = "FINOPS_DB_P10_TEST_URL";
const POSTGRES_PORT: u16 = 5432;

/// Requirement 12.13 floor; every property runs at least this many cases.
const PROPERTY_CASES: u32 = 100;
const IDEMPOTENCE_SEED: u64 = 0x4c45_4447_5031_3041;
const APPEND_ONLY_SEED: u64 = 0x4c45_4447_5031_3042;
const MONETARY_SEED: u64 = 0x4c45_4447_5031_3043;

/// The independent target whose version table every generated application must
/// leave untouched.
const WITNESS_TARGET: &str = "tenant_p10_witness";
/// The one migrated target the append-only property drives its row sets through.
const APPEND_ONLY_TARGET: &str = "tenant_p10_append_only";

/// The SQLSTATE of the `restrict_violation` the ported trigger raises with.
const RESTRICT_VIOLATION_SQLSTATE: &str = "23001";

/// The versions the tenant template records in every target it reaches head in.
fn template_versions() -> Vec<String> {
    vec![
        m0001_create_tenant_template_tables::MIGRATION_NAME.to_owned(),
        m0002_enforce_events_append_only::MIGRATION_NAME.to_owned(),
    ]
}

// ---------------------------------------------------------------------------
// Container harness
// ---------------------------------------------------------------------------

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

    /// Drops the harness from inside `runtime`: the testcontainers teardown runs
    /// asynchronously in `Drop` and panics with "there is no reactor running"
    /// when the value is dropped outside a live Tokio runtime context.
    fn shutdown(self, runtime: &Runtime) {
        runtime.block_on(async move {
            drop(self);
        });
    }
}

fn property_runtime() -> Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("property runtime should build")
}

fn property_runner(seed: u64) -> TestRunner {
    TestRunner::new(Config {
        cases: PROPERTY_CASES,
        max_shrink_iters: 4_096,
        rng_algorithm: RngAlgorithm::ChaCha,
        rng_seed: RngSeed::Fixed(seed),
        failure_persistence: Some(Box::new(
            proptest::test_runner::FileFailurePersistence::SourceParallel("proptest-regressions"),
        )),
        ..Config::default()
    })
}

// ---------------------------------------------------------------------------
// Connections and introspection
// ---------------------------------------------------------------------------

async fn admin_pool(url: &str, max_connections: u32) -> PgPool {
    PgPoolOptions::new()
        .max_connections(max_connections)
        .connect(url)
        .await
        .expect("the introspection pool should connect")
}

/// One SeaORM connection pinned to a single session, so a leaked binding would
/// be visible on the very connection the upgrades ran on.
async fn migrator_connection(url: &str) -> DatabaseConnection {
    let mut options = ConnectOptions::new(url.to_owned());
    options.max_connections(1).min_connections(1);
    Database::connect(options)
        .await
        .expect("the migrator connection should open")
}

/// The same base URL pointed at another database of the same server.
fn database_url(base: &str, database: &str) -> String {
    let mut url = Url::parse(base).expect("the harness URL should parse");
    url.set_path(database);
    url.to_string()
}

async fn execute_admin(pool: &PgPool, sql: &str) -> Result<(), TestCaseError> {
    sqlx::query(sql)
        .execute(pool)
        .await
        .map(|_| ())
        .map_err(|error| TestCaseError::fail(format!("admin SQL failed: {error}; sql={sql}")))
}

/// Drops a generated database, terminating any session PostgreSQL still counts
/// as connected to it.
///
/// A closed pool releases its sockets, but the server may not yet have reaped
/// the backends when the very next statement arrives, and `DROP DATABASE` then
/// fails with "is being accessed by other users". `WITH (FORCE)` makes the drop
/// deterministic, which matters here because the database name is generated and
/// therefore reused across shrink iterations.
async fn drop_database(pool: &PgPool, database: &str) -> Result<(), TestCaseError> {
    execute_admin(
        pool,
        &format!("DROP DATABASE IF EXISTS {database} WITH (FORCE)"),
    )
    .await
}

/// The same, on one held session, for the statements whose effect is scoped to
/// that session: `BEGIN`, `SAVEPOINT`, and the two rollbacks.
async fn execute_on(conn: &mut PgConnection, sql: &str) -> Result<(), TestCaseError> {
    sqlx::query(sql)
        .execute(conn)
        .await
        .map(|_| ())
        .map_err(|error| TestCaseError::fail(format!("session SQL failed: {error}; sql={sql}")))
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

/// A snapshot of every object of `schema` that idempotence must preserve.
///
/// This is the Legacy canonical structure: tables and their columns with types,
/// precision, nullability, and defaults; enum labels in defined order;
/// constraints with their definitions; indexes; and triggers, the component the
/// Legacy fixture added so the `events_append_only` trigger is covered.
/// Implicit `NOT NULL` check constraints carry per-database names and are
/// therefore excluded — nullability is already captured per column.
async fn object_snapshot(pool: &PgPool, schema: &str) -> Vec<String> {
    let mut snapshot = Vec::new();
    snapshot.extend(
        strings(
            pool,
            "SELECT 'column|' || table_name || '|' || column_name || '|' || data_type || '|' \
             || coalesce(character_maximum_length::text, '') || '|' \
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
            "SELECT 'enum|' || t.typname || '|' || e.enumsortorder::text || '|' || e.enumlabel \
             FROM pg_type t JOIN pg_enum e ON e.enumtypid = t.oid \
             JOIN pg_namespace n ON n.oid = t.typnamespace WHERE n.nspname = $1",
            schema,
        )
        .await,
    );
    snapshot.extend(
        strings(
            pool,
            "SELECT 'constraint|' || conname || '|' || pg_get_constraintdef(c.oid) \
             FROM pg_constraint c JOIN pg_namespace n ON n.oid = c.connamespace \
             WHERE n.nspname = $1 AND c.contype <> 'c'",
            schema,
        )
        .await,
    );
    snapshot.extend(
        strings(
            pool,
            "SELECT 'index|' || indexdef FROM pg_indexes WHERE schemaname = $1",
            schema,
        )
        .await,
    );
    snapshot.extend(
        strings(
            pool,
            "SELECT 'trigger|' || c.relname || '|' || t.tgname || '|' \
             || pg_get_triggerdef(t.oid) \
             FROM pg_trigger t JOIN pg_class c ON c.oid = t.tgrelid \
             JOIN pg_namespace n ON n.oid = c.relnamespace \
             WHERE n.nspname = $1 AND NOT t.tgisinternal",
            schema,
        )
        .await,
    );
    snapshot.sort();
    snapshot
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

/// `information_schema`'s rendering of one column's numeric type, as
/// `type|precision|scale`.
async fn numeric_type(pool: &PgPool, schema: &str, table: &str, column: &str) -> Option<String> {
    sqlx::query(
        "SELECT data_type || '|' || coalesce(numeric_precision::text, '') || '|' \
         || coalesce(numeric_scale::text, '') AS rendered \
         FROM information_schema.columns \
         WHERE table_schema = $1 AND table_name = $2 AND column_name = $3",
    )
    .bind(schema)
    .bind(table)
    .bind(column)
    .fetch_optional(pool)
    .await
    .expect("information_schema should be readable")
    .map(|row| row.get::<String, _>("rendered"))
}

// ---------------------------------------------------------------------------
// Property: migration idempotence (P10, idempotence half)
// ---------------------------------------------------------------------------

/// A schema-name suffix from the identifier grammar, always used behind a
/// two-character prefix so the resulting name matches `^[a-z_][a-z0-9_]{0,62}$`,
/// stays well under 63 bytes, and can never collide with `public`, `pg_*`, or
/// `information_schema`.
fn schema_suffixes() -> impl Strategy<Value = String> {
    string_regex("[a-z0-9_]{0,20}").expect("safe schema suffix regex")
}

struct IdempotenceEnvironment {
    url: String,
    admin: PgPool,
    conn: DatabaseConnection,
    witness_versions: Vec<String>,
    witness_snapshot: Vec<String>,
}

impl IdempotenceEnvironment {
    async fn prepare(url: &str) -> Self {
        let admin = admin_pool(url, 4).await;
        let conn = migrator_connection(url).await;
        upgrade_tenant_template(&conn, WITNESS_TARGET)
            .await
            .expect("the witness target should reach head");
        let witness_versions = recorded_versions(&admin, WITNESS_TARGET).await;
        let witness_snapshot = object_snapshot(&admin, WITNESS_TARGET).await;
        Self {
            url: url.to_owned(),
            admin,
            conn,
            witness_versions,
            witness_snapshot,
        }
    }
}

async fn run_idempotence_case(
    env: &IdempotenceEnvironment,
    suffix: &str,
) -> Result<(), TestCaseError> {
    let schema = format!("t_{suffix}");
    // Each case starts from a target that is *not* at head, so the first
    // application below genuinely creates the objects the second must preserve.
    execute_admin(
        &env.admin,
        &format!("DROP SCHEMA IF EXISTS {schema} CASCADE"),
    )
    .await?;

    upgrade_tenant_template(&env.conn, &schema)
        .await
        .map_err(|error| {
            TestCaseError::fail(format!(
                "the first template application into {schema} failed: {error}"
            ))
        })?;
    let first_snapshot = object_snapshot(&env.admin, &schema).await;
    let first_versions = recorded_versions(&env.admin, &schema).await;
    prop_assert_eq!(
        &first_versions,
        &template_versions(),
        "the first application must record both template versions in {}",
        schema
    );
    // Non-vacuity: the trigger must be in the snapshot, or the comparison below
    // would pass without ever having covered the append-only objects.
    prop_assert!(
        first_snapshot
            .iter()
            .any(|entry| entry.starts_with("trigger|events|")
                && entry.contains(EVENTS_APPEND_ONLY_TRIGGER)),
        "{} must carry the {} trigger; snapshot={:?}",
        schema,
        EVENTS_APPEND_ONLY_TRIGGER,
        first_snapshot
    );

    upgrade_tenant_template(&env.conn, &schema)
        .await
        .map_err(|error| {
            TestCaseError::fail(format!(
                "the second template application into {schema} must succeed at head: {error}"
            ))
        })?;
    let second_snapshot = object_snapshot(&env.admin, &schema).await;
    prop_assert_eq!(
        &second_snapshot,
        &first_snapshot,
        "a second application must leave every table, column, enum, constraint, index, \
         and trigger of {} identical",
        schema
    );
    prop_assert_eq!(
        recorded_versions(&env.admin, &schema).await,
        first_versions,
        "a no-op application must record no additional version in {}",
        schema
    );

    // Per-schema version tracking: an independent target is untouched by both
    // applications, its version table living in its own schema.
    prop_assert_eq!(
        recorded_versions(&env.admin, WITNESS_TARGET).await,
        env.witness_versions.clone(),
        "applying into {} must leave {}'s version table untouched",
        schema,
        WITNESS_TARGET
    );
    prop_assert_eq!(
        object_snapshot(&env.admin, WITNESS_TARGET).await,
        env.witness_snapshot.clone(),
        "applying into {} must leave {} structurally untouched",
        schema,
        WITNESS_TARGET
    );

    // Two independent empty databases receive identical Global Catalog schemas.
    let mut catalog_snapshots: Vec<Vec<String>> = Vec::with_capacity(2);
    for database in [format!("gc_a_{suffix}"), format!("gc_b_{suffix}")] {
        drop_database(&env.admin, &database).await?;
        execute_admin(&env.admin, &format!("CREATE DATABASE {database}")).await?;
        let fresh_url = database_url(&env.url, &database);
        let fresh_conn = migrator_connection(&fresh_url).await;
        let fresh_admin = admin_pool(&fresh_url, 1).await;
        let upgraded = upgrade_global_catalog(&fresh_conn).await;
        let snapshot = object_snapshot(&fresh_admin, GLOBAL_CATALOG_SCHEMA).await;
        let has_tenants = table_exists(&fresh_admin, GLOBAL_CATALOG_SCHEMA, "tenants").await;
        let versions = recorded_versions(&fresh_admin, GLOBAL_CATALOG_SCHEMA).await;
        fresh_admin.close().await;
        let closed = fresh_conn.close().await;
        drop_database(&env.admin, &database).await?;

        upgraded.map_err(|error| {
            TestCaseError::fail(format!(
                "the Global Catalog upgrade of the empty database {database} failed: {error}"
            ))
        })?;
        closed.map_err(|error| {
            TestCaseError::fail(format!("the {database} connection should close: {error}"))
        })?;
        prop_assert!(
            has_tenants && !versions.is_empty(),
            "the Global Catalog of {} must be materialized and versioned",
            database
        );
        catalog_snapshots.push(snapshot);
    }
    prop_assert_eq!(
        &catalog_snapshots[0],
        &catalog_snapshots[1],
        "two independent empty databases must receive identical Global Catalog schemas"
    );
    prop_assert!(
        !catalog_snapshots[0].is_empty(),
        "the compared Global Catalog snapshot must not be empty"
    );

    execute_admin(
        &env.admin,
        &format!("DROP SCHEMA IF EXISTS {schema} CASCADE"),
    )
    .await?;
    Ok(())
}

/// Feature: unified-rust-backend, Property P10 (idempotence half): applying a
/// migration set twice changes nothing, version tracking is per-schema, and an
/// empty database is brought to a deterministic Global Catalog schema.
///
/// Each fixed-seed generated target is dropped, brought to head, snapshotted,
/// re-applied at head, and snapshotted again over tables, columns, enums,
/// constraints, indexes, and triggers; the independent witness target is
/// re-checked after both applications; and a fresh pair of empty databases is
/// created, upgraded, compared, and dropped.
///
/// **Validates: Requirements 4.7, 4.10, 4.14**
#[test]
fn migration_and_template_application_are_idempotent() {
    let runtime = property_runtime();
    let harness = match runtime.block_on(PostgresHarness::start()) {
        Ok(harness) => harness,
        Err(error) => {
            eprintln!(
                "P10 idempotence property skipped because neither {TEST_DATABASE_URL_ENV} nor a usable testcontainers runtime is available: {error}"
            );
            return;
        }
    };
    let env = runtime.block_on(IdempotenceEnvironment::prepare(&harness.url));
    let mut runner = property_runner(IDEMPOTENCE_SEED);

    let outcome = runner.run(&schema_suffixes(), |suffix| {
        runtime.block_on(run_idempotence_case(&env, &suffix))
    });

    // Tear down before reporting: the container must be dropped from inside the
    // runtime, which unwinding past this point would prevent.
    runtime.block_on(async {
        env.admin.close().await;
        env.conn.close().await.expect("connection should close");
    });
    harness.shutdown(&runtime);
    if let Err(error) = outcome {
        panic!(
            "Property P10 (idempotence half) failed; fixed seed=0x{IDEMPOTENCE_SEED:016x}; shrunk counterexample: {error}"
        );
    }
}

// ---------------------------------------------------------------------------
// Property: the events log is append-only
// ---------------------------------------------------------------------------

/// One `UPDATE`/`DELETE` statement shape, each reaching at least one existing
/// row so the `FOR EACH ROW` trigger is certain to fire.
#[derive(Clone, Copy, Debug)]
enum MutationShape {
    UpdateVersionOfOneRow,
    UpdateTypeOfOneRow,
    UpdateEveryRow,
    DeleteOneRowByEventId,
    DeleteEveryRowOfOneAggregate,
    DeleteEveryRow,
}

const MUTATION_SHAPES: [MutationShape; 6] = [
    MutationShape::UpdateVersionOfOneRow,
    MutationShape::UpdateTypeOfOneRow,
    MutationShape::UpdateEveryRow,
    MutationShape::DeleteOneRowByEventId,
    MutationShape::DeleteEveryRowOfOneAggregate,
    MutationShape::DeleteEveryRow,
];

#[derive(Clone, Debug)]
struct AppendOnlyCase {
    /// Unique `(aggregate, version)` pairs, so every seeding insert is accepted
    /// by the `unique_aggregate_version` constraint.
    rows: Vec<(u8, i32)>,
    shape: MutationShape,
    target: usize,
    replacement_version: i32,
    replacement_type: String,
}

fn append_only_cases() -> impl Strategy<Value = AppendOnlyCase> {
    (
        btree_set((0_u8..4, 0_i32..2_000_000_000), 1..=5),
        0_usize..MUTATION_SHAPES.len(),
        0_usize..5,
        0_i32..2_000_000_000,
        string_regex("[A-Za-z]{1,16}").expect("event type regex"),
    )
        .prop_map(
            |(rows, shape, target, replacement_version, replacement_type)| AppendOnlyCase {
                rows: rows.into_iter().collect(),
                shape: MUTATION_SHAPES[shape],
                target,
                replacement_version,
                replacement_type,
            },
        )
}

struct AppendOnlyEnvironment {
    /// A single-connection pool, so every case runs on one physical session.
    pool: PgPool,
}

impl AppendOnlyEnvironment {
    async fn prepare(url: &str) -> Self {
        let conn = migrator_connection(url).await;
        upgrade_tenant_template(&conn, APPEND_ONLY_TARGET)
            .await
            .expect("the append-only target should reach head");
        conn.close()
            .await
            .expect("the setup connection should close");
        Self {
            pool: admin_pool(url, 1).await,
        }
    }
}

/// A UUID built from one generated aggregate discriminator.
fn aggregate_uuid(aggregate: u8) -> String {
    format!("00000000-0000-0000-0000-0000000000{aggregate:02x}")
}

/// Every column of every row, rendered so a single changed byte is visible.
async fn events_snapshot(conn: &mut PgConnection) -> Result<Vec<String>, TestCaseError> {
    sqlx::query(&format!(
        "SELECT id::text || '|' || event_id::text || '|' || aggregate_type || '|' \
         || aggregate_id::text || '|' || version::text || '|' || event_type || '|' \
         || data::text || '|' || metadata::text || '|' || created_at::text AS rendered \
         FROM {APPEND_ONLY_TARGET}.events ORDER BY id"
    ))
    .fetch_all(conn)
    .await
    .map(|rows| {
        rows.into_iter()
            .map(|row| row.get::<String, _>("rendered"))
            .collect()
    })
    .map_err(|error| {
        TestCaseError::fail(format!("the events snapshot should be readable: {error}"))
    })
}

/// The generated statement, with its binds already applied.
fn mutation_statement(
    case: &AppendOnlyCase,
    event_id: &str,
    aggregate: u8,
) -> (String, Vec<String>) {
    let table = format!("{APPEND_ONLY_TARGET}.events");
    match case.shape {
        MutationShape::UpdateVersionOfOneRow => (
            format!("UPDATE {table} SET version = $1::integer WHERE event_id = $2::uuid"),
            vec![case.replacement_version.to_string(), event_id.to_owned()],
        ),
        MutationShape::UpdateTypeOfOneRow => (
            format!("UPDATE {table} SET event_type = $1 WHERE event_id = $2::uuid"),
            vec![case.replacement_type.clone(), event_id.to_owned()],
        ),
        MutationShape::UpdateEveryRow => (
            format!("UPDATE {table} SET event_type = $1"),
            vec![case.replacement_type.clone()],
        ),
        MutationShape::DeleteOneRowByEventId => (
            format!("DELETE FROM {table} WHERE event_id = $1::uuid"),
            vec![event_id.to_owned()],
        ),
        MutationShape::DeleteEveryRowOfOneAggregate => (
            format!("DELETE FROM {table} WHERE aggregate_id = $1::uuid"),
            vec![aggregate_uuid(aggregate)],
        ),
        MutationShape::DeleteEveryRow => (format!("DELETE FROM {table}"), Vec::new()),
    }
}

async fn run_append_only_case(
    env: &AppendOnlyEnvironment,
    case: &AppendOnlyCase,
) -> Result<(), TestCaseError> {
    // One held connection carries the whole case, so the savepoint choreography
    // below is guaranteed to run on a single session.
    let mut connection = env.pool.acquire().await.map_err(|error| {
        TestCaseError::fail(format!("the case connection should be acquired: {error}"))
    })?;
    // Every case is enclosed in a transaction that is rolled back, so the
    // accepted inserts never accumulate across cases.
    execute_on(&mut connection, "BEGIN").await?;
    let outcome = append_only_case_body(&mut connection, case).await;
    execute_on(&mut connection, "ROLLBACK").await?;
    outcome
}

async fn append_only_case_body(
    conn: &mut PgConnection,
    case: &AppendOnlyCase,
) -> Result<(), TestCaseError> {
    // A fresh (aggregate_id, version) insert is accepted.
    let mut event_ids: Vec<String> = Vec::with_capacity(case.rows.len());
    for (aggregate, version) in &case.rows {
        let inserted = sqlx::query(&format!(
            "INSERT INTO {APPEND_ONLY_TARGET}.events \
             (aggregate_type, aggregate_id, version, event_type, data, metadata) \
             VALUES ('Account', $1::uuid, $2::integer, $3, '{{}}'::jsonb, '{{}}'::jsonb) \
             RETURNING event_id::text AS event_id"
        ))
        .bind(aggregate_uuid(*aggregate))
        .bind(version)
        .bind(&case.replacement_type)
        .fetch_one(&mut *conn)
        .await
        .map_err(|error| {
            TestCaseError::fail(format!("a fresh events insert must be accepted: {error}"))
        })?;
        event_ids.push(inserted.get::<String, _>("event_id"));
    }

    let baseline = events_snapshot(&mut *conn).await?;
    prop_assert_eq!(
        baseline.len(),
        case.rows.len(),
        "every generated row must have been inserted"
    );

    let target = case.target % case.rows.len();
    let (statement, binds) = mutation_statement(case, &event_ids[target], case.rows[target].0);

    // The rejected statement aborts to this savepoint only, so the accepted
    // inserts survive for the re-read below.
    execute_on(&mut *conn, "SAVEPOINT before_mutation").await?;
    let mut query = sqlx::query(&statement);
    for bind in &binds {
        query = query.bind(bind);
    }
    let rejected = query.execute(&mut *conn).await;
    let error = match rejected {
        Ok(result) => {
            return Err(TestCaseError::fail(format!(
                "the append-only trigger must reject {statement}, but it affected {} rows",
                result.rows_affected()
            )));
        }
        Err(error) => error,
    };
    let sqlstate = error
        .as_database_error()
        .and_then(|database_error| database_error.code())
        .map(|code| code.to_string());
    execute_on(&mut *conn, "ROLLBACK TO SAVEPOINT before_mutation").await?;

    prop_assert_eq!(
        sqlstate.as_deref(),
        Some(RESTRICT_VIOLATION_SQLSTATE),
        "{} must be rejected with a restrict violation, got {:?}",
        statement,
        error
    );

    let after = events_snapshot(&mut *conn).await?;
    prop_assert_eq!(
        &after,
        &baseline,
        "the rejected statement {} must leave the events table unchanged",
        statement
    );
    Ok(())
}

/// Feature: unified-rust-backend, Property: the `events` log is append-only.
///
/// Every fixed-seed generated row set is inserted — which must be accepted —
/// then one of all six `UPDATE`/`DELETE` statement shapes is attempted against
/// an existing row inside a savepoint. The statement must be rejected with
/// SQLSTATE 23001, the `restrict_violation` the ported `reject_event_mutation`
/// function raises, and after the rollback to the savepoint the table must read
/// back byte-identically.
///
/// **Validates: Requirements 4.13**
#[test]
fn every_update_and_delete_on_events_is_rejected_and_changes_nothing() {
    let runtime = property_runtime();
    let harness = match runtime.block_on(PostgresHarness::start()) {
        Ok(harness) => harness,
        Err(error) => {
            eprintln!(
                "append-only property skipped because neither {TEST_DATABASE_URL_ENV} nor a usable testcontainers runtime is available: {error}"
            );
            return;
        }
    };
    let env = runtime.block_on(AppendOnlyEnvironment::prepare(&harness.url));
    let mut runner = property_runner(APPEND_ONLY_SEED);

    let outcome = runner.run(&append_only_cases(), |case| {
        runtime.block_on(run_append_only_case(&env, &case))
    });

    runtime.block_on(env.pool.close());
    harness.shutdown(&runtime);
    if let Err(error) = outcome {
        panic!(
            "the append-only property failed; fixed seed=0x{APPEND_ONLY_SEED:016x}; shrunk counterexample: {error}"
        );
    }
}

// ---------------------------------------------------------------------------
// Property: every monetary column is numeric(28,4)
// ---------------------------------------------------------------------------

struct MonetaryEnvironment {
    admin: PgPool,
    conn: DatabaseConnection,
}

impl MonetaryEnvironment {
    async fn prepare(url: &str) -> Self {
        Self {
            admin: admin_pool(url, 2).await,
            conn: migrator_connection(url).await,
        }
    }
}

async fn run_monetary_case(env: &MonetaryEnvironment, suffix: &str) -> Result<(), TestCaseError> {
    let schema = format!("m_{suffix}");
    execute_admin(
        &env.admin,
        &format!("DROP SCHEMA IF EXISTS {schema} CASCADE"),
    )
    .await?;
    upgrade_tenant_template(&env.conn, &schema)
        .await
        .map_err(|error| {
            TestCaseError::fail(format!("the template should apply into {schema}: {error}"))
        })?;

    let expected_money = format!("numeric|{MONETARY_PRECISION}|{MONETARY_SCALE}");
    for (table, column) in MONETARY_COLUMNS {
        let rendered = numeric_type(&env.admin, &schema, table, column).await;
        prop_assert_eq!(
            rendered.as_deref(),
            Some(expected_money.as_str()),
            "{}.{}.{} must be reported as numeric({},{})",
            schema,
            table,
            column,
            MONETARY_PRECISION,
            MONETARY_SCALE
        );
    }

    // The advisory confidence score is deliberately not monetary; asserting its
    // own precision keeps the monetary set from silently absorbing it.
    let (confidence_precision, confidence_scale) = CONFIDENCE_PRECISION;
    let expected_confidence = format!("numeric|{confidence_precision}|{confidence_scale}");
    let rendered_confidence = numeric_type(
        &env.admin,
        &schema,
        "ai_reconciliation_proposals",
        "match_confidence",
    )
    .await;
    prop_assert_eq!(
        rendered_confidence.as_deref(),
        Some(expected_confidence.as_str()),
        "the advisory confidence column of {} must stay numeric({},{})",
        schema,
        confidence_precision,
        confidence_scale
    );

    execute_admin(
        &env.admin,
        &format!("DROP SCHEMA IF EXISTS {schema} CASCADE"),
    )
    .await?;
    Ok(())
}

/// Feature: unified-rust-backend, Property: every monetary column of a migrated
/// target is `numeric(28,4)`.
///
/// Each fixed-seed generated target is migrated from scratch and every
/// `(table, column)` pair the template declares monetary is read back out of
/// `information_schema`, together with the advisory confidence column that must
/// remain `numeric(5,4)`.
///
/// **Validates: Requirements 4.11**
#[test]
fn every_monetary_column_is_reported_as_numeric_28_4() {
    let runtime = property_runtime();
    let harness = match runtime.block_on(PostgresHarness::start()) {
        Ok(harness) => harness,
        Err(error) => {
            eprintln!(
                "monetary column property skipped because neither {TEST_DATABASE_URL_ENV} nor a usable testcontainers runtime is available: {error}"
            );
            return;
        }
    };
    let env = runtime.block_on(MonetaryEnvironment::prepare(&harness.url));
    let mut runner = property_runner(MONETARY_SEED);

    let outcome = runner.run(&schema_suffixes(), |suffix| {
        runtime.block_on(run_monetary_case(&env, &suffix))
    });

    runtime.block_on(async {
        env.admin.close().await;
        env.conn.close().await.expect("connection should close");
    });
    harness.shutdown(&runtime);
    if let Err(error) = outcome {
        panic!(
            "the monetary column property failed; fixed seed=0x{MONETARY_SEED:016x}; shrunk counterexample: {error}"
        );
    }
}
