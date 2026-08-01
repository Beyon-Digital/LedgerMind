//! Live property on provisioning order: no tenant is ever marked provisioned by
//! a run that failed before the Global Catalog write.
//!
//! This is the **ordering half of property P10**, the companion of the
//! idempotence half in `migration_idempotence_property`. It is driven entirely
//! through the public entry points a control plane actually calls —
//! [`provision_startup_pool_tenant`], [`provision_enterprise_silo_tenant`], and
//! [`bootstrap`] — against a container-backed PostgreSQL, because every claim
//! below is about what a *real* server left behind after a *real* failure and is
//! therefore invisible to a mocked connection.
//!
//! # The property
//!
//! *For any* injected failure at any provisioning step preceding the single
//! Global Catalog write:
//!
//! * the call **returns** `ProvisionResult{success: false}` with a populated
//!   `error` rather than unwinding (Requirement 4.20);
//! * the tenant's `tenants` row is **byte-identical** to its pre-attempt state
//!   over every column, so nothing was marked provisioned (Requirement 4.16);
//! * the failed target gains no template object — the migration transaction
//!   rolled back whole — and the attempt creates no schema (Requirement 4.16).
//!
//! And, in the same generated case:
//!
//! * **the catalog write is the last statement.** A real `BEFORE UPDATE` trigger
//!   on `global_catalog.tenants`, keyed on the witness tenant's name so it can
//!   reach no other row, makes the marking write — and only the marking write —
//!   fail. Provisioning into a *fresh* schema then reports
//!   `failed to mark tenant provisioned`, and at that moment the schema holds
//!   the **entire** tenant template: every step the contract puts before the
//!   write had completed, and the write itself came after all of them
//!   (Requirement 4.15).
//! * **re-provisioning an existing schema succeeds and changes nothing.** The
//!   already-provisioned reference target's object snapshot and catalog row are
//!   unchanged by a repeat call (Requirement 4.17).
//! * **for any number of bootstrap runs at least one, exactly one seed tenant
//!   row and one schema exist.** The runs start from the schema the blocked
//!   witness left behind — storage established, tenant unmarked — which is
//!   exactly the state a partial failure produces, so the runs also witness that
//!   retrying completes a partially provisioned target. The total number of
//!   schemas in the database is unchanged by the second and later runs
//!   (Requirement 4.22).
//!
//! # The injected failures are real conditions, not mocks
//!
//! Each generated case injects one failure, drawn to cover every step that
//! precedes the write:
//!
//! | variant | fails at | injected by |
//! |---------|----------|-------------|
//! | `InvalidIdentifier` | step 1, the identifier gate, before any SQL | a generated name outside the schema grammar |
//! | `ReservedSchemaName` | step 2, `CREATE SCHEMA IF NOT EXISTS` | a `pg_`-prefixed name the *server* refuses, though the grammar accepts it |
//! | `ConflictingTemplateObject` | step 3, at a generated point *inside* the template | a pre-existing table colliding with the template's 1st … 12th table |
//! | `UnreachableSiloAdmin` | the silo path's administrative step | an administrative target that refuses connections |
//!
//! `ReservedSchemaName` is worth naming: `pg_p10_…` satisfies
//! `^[a-z_][a-z0-9_]{0,62}$` and so passes the in-process gate, and PostgreSQL
//! then rejects the `CREATE SCHEMA` itself. It is the only way to fail step 2
//! specifically without mocking the connection.
//!
//! # Shape of the run
//!
//! One container and one registry are reused across all generated cases, so a
//! run costs one PostgreSQL start rather than one per case. Generation is a
//! fixed-seed ChaCha `TestRunner`, matching P1, P2, and the idempotence half, so
//! a counterexample is reproducible from the seed printed with the failure. Every
//! case names its objects from its generated suffix and drops them on entry and
//! on exit, so cases neither collide nor accumulate. The container is dropped
//! from inside the Tokio runtime, because the testcontainers teardown is
//! asynchronous and panics when dropped outside a reactor; the outcome is
//! captured, teardown runs, and only then does a failure panic.
//!
//! Toolchain resilience: when neither `FINOPS_DB_P10_ORDERING_TEST_URL` nor a
//! usable testcontainers runtime is available the property reports the skip and
//! returns, mirroring the crate's other DB-backed properties.
//!
//! **Validates: Requirements 4.15, 4.16, 4.17, 4.20, 4.22**

use std::{collections::BTreeSet, env};

use finops_core::is_safe_schema_name;
use finops_db::{
    Registry, build_registry,
    migrations::m0001_create_tenant_template_tables::TEMPLATE_TABLES,
    provisioning::{
        SEED_TENANT_NAME, bootstrap, provision_enterprise_silo_tenant,
        provision_startup_pool_tenant,
    },
};
use proptest::{
    prelude::*,
    string::string_regex,
    test_runner::{Config, RngAlgorithm, RngSeed, TestRunner},
};
use sea_orm::DatabaseConnection;
use sqlx::{PgPool, Row, postgres::PgPoolOptions};
use testcontainers::{
    ContainerAsync, GenericImage, ImageExt,
    core::{IntoContainerPort, WaitFor},
    runners::AsyncRunner,
};
use tokio::runtime::Runtime;
use uuid::Uuid;

const TEST_DATABASE_URL_ENV: &str = "FINOPS_DB_P10_ORDERING_TEST_URL";
const POSTGRES_PORT: u16 = 5432;

/// Requirement 12.13 floor; the property runs at least this many cases.
const PROPERTY_CASES: u32 = 100;
const ORDERING_SEED: u64 = 0x4c45_4447_5031_3044;

/// The already-provisioned target whose re-provisioning must change nothing.
const ESTABLISHED_TARGET: &str = "tenant_p10_established";

/// The `tenants.name` the injected marking-failure trigger keys on, so the
/// injection can reach no row but the witness tenant of the current case.
const WITNESS_TENANT_NAME: &str = "p10 ordering witness";

/// An administrative target that refuses connections: port 1 is reserved and
/// never listening, so the connect fails immediately rather than hanging.
const UNREACHABLE_ADMIN_DSN: &str = "postgresql://postgres:postgres@127.0.0.1:1/postgres";

/// The rendering of a null `db_connection_string` in a row snapshot.
const NULL_MARKER: &str = "<null>";

/// The trigger that makes the marking write, and only the marking write, fail.
const INSTALL_MARKING_TRIGGER_SQL: &[&str] = &[
    "CREATE OR REPLACE FUNCTION global_catalog.p10_block_marking() RETURNS trigger \
     LANGUAGE plpgsql AS $$ BEGIN \
     RAISE EXCEPTION 'p10 injected marking failure for tenant %', NEW.id; END; $$",
    "DROP TRIGGER IF EXISTS p10_block_marking ON global_catalog.tenants",
    "CREATE TRIGGER p10_block_marking BEFORE UPDATE ON global_catalog.tenants \
     FOR EACH ROW WHEN (OLD.name = 'p10 ordering witness') \
     EXECUTE FUNCTION global_catalog.p10_block_marking()",
];

/// Every table a target at template head must hold.
fn expected_template_tables() -> BTreeSet<String> {
    TEMPLATE_TABLES
        .iter()
        .map(|table| (*table).to_owned())
        .chain(["seaql_migrations".to_owned()])
        .collect()
}

// ---------------------------------------------------------------------------
// Container harness
// ---------------------------------------------------------------------------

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
    /// `Registry`, so the configured construction path is exercised rather than
    /// bypassed.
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
        max_shrink_iters: 1_024,
        rng_algorithm: RngAlgorithm::ChaCha,
        rng_seed: RngSeed::Fixed(seed),
        failure_persistence: Some(Box::new(
            proptest::test_runner::FileFailurePersistence::SourceParallel("proptest-regressions"),
        )),
        ..Config::default()
    })
}

// ---------------------------------------------------------------------------
// Introspection helpers
// ---------------------------------------------------------------------------

async fn admin_pool(url: &str, max_connections: u32) -> PgPool {
    PgPoolOptions::new()
        .max_connections(max_connections)
        .connect(url)
        .await
        .expect("the introspection pool should connect")
}

async fn execute_admin(pool: &PgPool, sql: &str) -> Result<(), TestCaseError> {
    sqlx::query(sql)
        .execute(pool)
        .await
        .map(|_| ())
        .map_err(|error| TestCaseError::fail(format!("admin SQL failed: {error}; sql={sql}")))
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

/// How many schemas the database holds, so "no schema was created" and "no
/// duplicate schema" are checked against the whole database rather than a name.
async fn schema_count(pool: &PgPool) -> i64 {
    sqlx::query("SELECT count(*) AS total FROM information_schema.schemata")
        .fetch_one(pool)
        .await
        .expect("information_schema should be readable")
        .get::<i64, _>("total")
}

/// Every object of `schema` that idempotence must preserve.
async fn object_snapshot(pool: &PgPool, schema: &str) -> Vec<String> {
    let mut snapshot = Vec::new();
    snapshot.extend(
        strings(
            pool,
            "SELECT 'column|' || table_name || '|' || column_name || '|' || data_type || '|' \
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
            "SELECT 'constraint|' || conname || '|' || pg_get_constraintdef(c.oid) \
             FROM pg_constraint c JOIN pg_namespace n ON n.oid = c.connamespace \
             WHERE n.nspname = $1",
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
            "SELECT 'trigger|' || c.relname || '|' || t.tgname \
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

/// Every column of one `tenants` row, rendered so a single changed byte — in
/// particular a marking write that should never have happened — is visible.
async fn tenant_row(pool: &PgPool, tenant_id: Uuid) -> Result<String, TestCaseError> {
    sqlx::query(
        "SELECT id::text || '|' || name || '|' || tier::text || '|' \
         || coalesce(db_connection_string, '<null>') || '|' || target_schema_name || '|' \
         || region || '|' || created_at::text AS rendered \
         FROM global_catalog.tenants WHERE id = $1::uuid",
    )
    .bind(tenant_id.to_string())
    .fetch_one(pool)
    .await
    .map(|row| row.get::<String, _>("rendered"))
    .map_err(|error| TestCaseError::fail(format!("the tenant row should be readable: {error}")))
}

/// The rows routed to `schema`, as `(name, dsn_is_null)`.
async fn rows_for_schema(pool: &PgPool, schema: &str) -> Vec<(String, bool)> {
    sqlx::query(
        "SELECT name, db_connection_string FROM global_catalog.tenants \
         WHERE target_schema_name = $1 ORDER BY name",
    )
    .bind(schema)
    .fetch_all(pool)
    .await
    .expect("the catalog should be readable")
    .into_iter()
    .map(|row| {
        (
            row.get::<String, _>("name"),
            row.get::<Option<String>, _>("db_connection_string")
                .is_none(),
        )
    })
    .collect()
}

/// Insert one `tenants` row with known prior routing values, returning its id.
async fn insert_tenant(
    pool: &PgPool,
    name: &str,
    tier: &str,
    prior_schema: &str,
    prior_dsn: Option<&str>,
) -> Result<Uuid, TestCaseError> {
    let tenant_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO global_catalog.tenants \
         (id, name, tier, db_connection_string, target_schema_name) \
         VALUES ($1::uuid, $2, CAST($3 AS global_catalog.tenant_tier), $4, $5)",
    )
    .bind(tenant_id.to_string())
    .bind(name)
    .bind(tier)
    .bind(prior_dsn)
    .bind(prior_schema)
    .execute(pool)
    .await
    .map_err(|error| {
        TestCaseError::fail(format!("the tenant row should be insertable: {error}"))
    })?;
    Ok(tenant_id)
}

// ---------------------------------------------------------------------------
// Generation
// ---------------------------------------------------------------------------

/// One injected failure, each at a step that precedes the Global Catalog write.
#[derive(Clone, Debug)]
enum InjectedFailure {
    /// Step 1: a name outside the schema grammar, rejected before any SQL.
    InvalidIdentifier(String),
    /// Step 2: a grammar-legal name the server refuses to create a schema for.
    ReservedSchemaName,
    /// Step 3: a pre-existing table colliding with the template's `n`th table.
    ConflictingTemplateObject(usize),
    /// The silo path's administrative step, against a refused target.
    UnreachableSiloAdmin,
}

/// The suffix every generated object name of a case is built from: short, so the
/// `pg_p10_` and `ord_` prefixes stay inside PostgreSQL's 63-byte identifier
/// limit, and drawn from the schema grammar's own alphabet so every prefixed
/// name is one the identifier gate accepts.
fn suffixes() -> impl Strategy<Value = String> {
    string_regex("[a-z0-9_]{0,12}").expect("safe suffix regex")
}

/// Names the identifier gate must reject: injection attempts, quoting, case,
/// leading digits, separators, whitespace, emptiness, and over-length. The
/// filter is a guard rather than a generator constraint — it makes the variant's
/// premise (that step 1 fails) true by construction.
fn invalid_identifiers() -> impl Strategy<Value = String> {
    prop_oneof![
        Just(String::new()),
        Just("a".repeat(64)),
        string_regex("[a-z_]{1,8}; *DROP SCHEMA public CASCADE").expect("injection regex"),
        string_regex("[a-z_]{1,8}\"[a-z]{1,4}").expect("double-quote regex"),
        string_regex("[a-z_]{1,8}'[a-z]{1,4}").expect("single-quote regex"),
        string_regex("[A-Z][a-z0-9_]{0,8}").expect("uppercase regex"),
        string_regex("[0-9][a-z0-9_]{0,8}").expect("leading-digit regex"),
        string_regex("[a-z_]{1,8}[ \t]+[a-z]{1,4}").expect("whitespace regex"),
        string_regex("[a-z_]{1,8}[.\\-$%][a-z]{1,4}").expect("separator regex"),
    ]
    .prop_filter(
        "the variant's premise is that the gate rejects the name",
        |name| !is_safe_schema_name(name),
    )
}

fn injected_failures() -> impl Strategy<Value = InjectedFailure> {
    prop_oneof![
        3 => invalid_identifiers().prop_map(InjectedFailure::InvalidIdentifier),
        2 => Just(InjectedFailure::ReservedSchemaName),
        4 => (0..TEMPLATE_TABLES.len()).prop_map(InjectedFailure::ConflictingTemplateObject),
        2 => Just(InjectedFailure::UnreachableSiloAdmin),
    ]
}

#[derive(Clone, Debug)]
struct OrderingCase {
    /// Names every generated object of the case, so it is reproducible from the
    /// printed counterexample and can clean up after itself.
    suffix: String,
    injected: InjectedFailure,
    /// Whether the subject tenant carries a DSN before the failed attempt; with
    /// it null, a stray marking write is visible in `target_schema_name`, and
    /// with it populated, also in `db_connection_string`.
    subject_has_dsn: bool,
    /// How many times `bootstrap` runs — at least one.
    bootstrap_runs: usize,
}

impl OrderingCase {
    /// The subject tenant's pre-attempt schema, never equal to the schema the
    /// attempt targets, so a marking write could not be mistaken for a no-op.
    fn prior_schema(&self) -> String {
        format!("prior_{}", self.suffix)
    }

    fn prior_dsn(&self) -> Option<String> {
        self.subject_has_dsn
            .then(|| format!("postgresql://untouched.invalid/{}", self.suffix))
    }

    fn subject_name(&self) -> String {
        format!("p10 subject {}", self.suffix)
    }

    /// The fresh schema the ordering witness and the bootstrap runs share.
    fn ordering_schema(&self) -> String {
        format!("ord_{}", self.suffix)
    }

    /// The pool schema the failed attempt targets, or `None` for the silo
    /// variant, which targets a database instead.
    fn attempted_schema(&self) -> Option<String> {
        match &self.injected {
            InjectedFailure::InvalidIdentifier(name) => Some(name.clone()),
            InjectedFailure::ReservedSchemaName => Some(format!("pg_p10_{}", self.suffix)),
            InjectedFailure::ConflictingTemplateObject(_) => Some(format!("blk_{}", self.suffix)),
            InjectedFailure::UnreachableSiloAdmin => None,
        }
    }

    fn silo_dsn(&self) -> String {
        format!(
            "postgresql://postgres:postgres@127.0.0.1:1/silo_{}",
            self.suffix
        )
    }

    fn subject_tier(&self) -> &'static str {
        match self.injected {
            InjectedFailure::UnreachableSiloAdmin => "ENTERPRISE_SILO",
            _ => "STARTUP_POOL",
        }
    }

    /// The prefix the injected failure must be reported with, which is also what
    /// pins the failure to the intended *step*.
    fn expected_error_prefix(&self) -> &'static str {
        match self.injected {
            InjectedFailure::InvalidIdentifier(_) => "invalid schema name:",
            InjectedFailure::ReservedSchemaName | InjectedFailure::ConflictingTemplateObject(_) => {
                "template application failed:"
            }
            InjectedFailure::UnreachableSiloAdmin => "failed to create silo database",
        }
    }

    /// Every generated schema name safe to interpolate into a `DROP SCHEMA`. The
    /// `InvalidIdentifier` name is deliberately absent: it never reaches the
    /// database, and interpolating it here would be the very injection the gate
    /// exists to prevent.
    fn droppable_schemas(&self) -> Vec<String> {
        let mut schemas = vec![self.ordering_schema()];
        if let Some(schema) = self.attempted_schema()
            && is_safe_schema_name(&schema)
        {
            schemas.push(schema);
        }
        schemas
    }
}

fn ordering_cases() -> impl Strategy<Value = OrderingCase> {
    (suffixes(), injected_failures(), any::<bool>(), 1_usize..=3).prop_map(
        |(suffix, injected, subject_has_dsn, bootstrap_runs)| OrderingCase {
            suffix,
            injected,
            subject_has_dsn,
            bootstrap_runs,
        },
    )
}

// ---------------------------------------------------------------------------
// Environment
// ---------------------------------------------------------------------------

struct OrderingEnvironment {
    admin: PgPool,
    registry: Registry,
    /// The already-provisioned reference tenant of Requirement 4.17.
    established_tenant: Uuid,
    established_row: String,
    established_snapshot: Vec<String>,
}

impl OrderingEnvironment {
    /// Brings the Global Catalog to head through the same `bootstrap` the
    /// property exercises, then installs the marking-failure trigger.
    async fn prepare(url: &str) -> Self {
        let admin = admin_pool(url, 4).await;
        let registry = build_registry()
            .await
            .expect("the configured registry should open");

        let established = bootstrap(&registry, ESTABLISHED_TARGET).await;
        assert!(
            established.success,
            "the reference target should bootstrap: {established:?}"
        );
        let established_tenant = established
            .tenant_id
            .expect("a successful bootstrap names its tenant");

        for statement in INSTALL_MARKING_TRIGGER_SQL {
            sqlx::query(statement)
                .execute(&admin)
                .await
                .expect("the injected marking trigger should install");
        }

        let established_row = tenant_row(&admin, established_tenant)
            .await
            .expect("the reference tenant row should be readable");
        let established_snapshot = object_snapshot(&admin, ESTABLISHED_TARGET).await;
        assert!(
            !established_snapshot.is_empty(),
            "the reference snapshot must not be vacuous"
        );

        Self {
            admin,
            registry,
            established_tenant,
            established_row,
            established_snapshot,
        }
    }

    fn catalog(&self) -> &DatabaseConnection {
        self.registry.global_catalog.as_ref()
    }
}

/// Remove every object a case names, so a case neither inherits state from a
/// repeated suffix nor leaves any behind.
async fn reset_case(env: &OrderingEnvironment, case: &OrderingCase) -> Result<(), TestCaseError> {
    for schema in case.droppable_schemas() {
        execute_admin(
            &env.admin,
            &format!("DROP SCHEMA IF EXISTS {schema} CASCADE"),
        )
        .await?;
    }
    sqlx::query(
        "DELETE FROM global_catalog.tenants \
         WHERE name = $1 OR name = $2 OR target_schema_name = $3",
    )
    .bind(case.subject_name())
    .bind(WITNESS_TENANT_NAME)
    .bind(case.ordering_schema())
    .execute(&env.admin)
    .await
    .map(|_| ())
    .map_err(|error| TestCaseError::fail(format!("case cleanup failed: {error}")))
}

// ---------------------------------------------------------------------------
// The three obligations of one case
// ---------------------------------------------------------------------------

/// A failure at any step before the write reports failure and marks nothing.
async fn assert_failure_marks_nothing(
    env: &OrderingEnvironment,
    case: &OrderingCase,
) -> Result<(), TestCaseError> {
    let subject = insert_tenant(
        &env.admin,
        &case.subject_name(),
        case.subject_tier(),
        &case.prior_schema(),
        case.prior_dsn().as_deref(),
    )
    .await?;
    let before = tenant_row(&env.admin, subject).await?;

    // The pre-existing conflicting object, the only variant needing setup.
    if let InjectedFailure::ConflictingTemplateObject(position) = case.injected {
        let schema = case
            .attempted_schema()
            .expect("the conflicting variant targets a schema");
        let table = TEMPLATE_TABLES[position];
        execute_admin(&env.admin, &format!("CREATE SCHEMA {schema}")).await?;
        execute_admin(
            &env.admin,
            &format!("CREATE TABLE {schema}.{table} (p10_conflicting integer NOT NULL)"),
        )
        .await?;
    }

    let schemas_before = schema_count(&env.admin).await;
    let result = match &case.injected {
        InjectedFailure::UnreachableSiloAdmin => {
            provision_enterprise_silo_tenant(
                &env.registry,
                env.catalog(),
                subject,
                &case.silo_dsn(),
                UNREACHABLE_ADMIN_DSN,
            )
            .await
        }
        _ => {
            let schema = case
                .attempted_schema()
                .expect("every pool variant targets a schema");
            provision_startup_pool_tenant(&env.registry, env.catalog(), subject, &schema).await
        }
    };

    // Requirement 4.20: the outcome is a returned value, not an unwind.
    prop_assert!(
        !result.success,
        "the injected failure must be reported as a failure: {:?}",
        result
    );
    prop_assert_eq!(
        result.tenant_id,
        subject,
        "the outcome must concern the attempted tenant"
    );
    let error = result.error.clone().unwrap_or_default();
    prop_assert!(
        error.starts_with(case.expected_error_prefix()),
        "the failure must be reported from the injected step; expected prefix {:?}, got {:?}",
        case.expected_error_prefix(),
        result
    );

    // Requirement 4.16: the row is untouched, byte for byte.
    prop_assert_eq!(
        tenant_row(&env.admin, subject).await?,
        before,
        "a failure before the catalog write must leave the tenant row unchanged"
    );
    prop_assert_eq!(
        schema_count(&env.admin).await,
        schemas_before,
        "a failed attempt must create no schema"
    );

    match &case.injected {
        InjectedFailure::InvalidIdentifier(name) => {
            prop_assert!(
                !schema_exists(&env.admin, name).await,
                "a rejected identifier must reach no connection"
            );
            prop_assert!(
                schema_exists(&env.admin, "public").await,
                "the injected fragment must never have executed"
            );
        }
        InjectedFailure::ReservedSchemaName => {
            let schema = case.attempted_schema().expect("a schema is targeted");
            prop_assert!(
                !schema_exists(&env.admin, &schema).await,
                "the server must have refused the reserved schema {}",
                schema
            );
        }
        InjectedFailure::ConflictingTemplateObject(position) => {
            let schema = case.attempted_schema().expect("a schema is targeted");
            let only_the_conflict: BTreeSet<String> =
                [TEMPLATE_TABLES[*position].to_owned()].into();
            prop_assert_eq!(
                table_names(&env.admin, &schema).await,
                only_the_conflict,
                "the failed template transaction must roll back whole, leaving only the \
                 pre-existing conflicting table in {}",
                schema
            );
        }
        InjectedFailure::UnreachableSiloAdmin => {
            prop_assert!(
                !schema_exists(&env.admin, &format!("silo_{}", case.suffix)).await,
                "an unreachable administrative target must create nothing"
            );
        }
    }
    Ok(())
}

/// The catalog write is the last statement: with only that write failing, the
/// whole template is already in place and the row is still unmarked.
async fn assert_the_catalog_write_is_last(
    env: &OrderingEnvironment,
    case: &OrderingCase,
) -> Result<(), TestCaseError> {
    let schema = case.ordering_schema();
    let witness = insert_tenant(
        &env.admin,
        WITNESS_TENANT_NAME,
        "STARTUP_POOL",
        &case.prior_schema(),
        case.prior_dsn().as_deref(),
    )
    .await?;
    let before = tenant_row(&env.admin, witness).await?;

    let blocked =
        provision_startup_pool_tenant(&env.registry, env.catalog(), witness, &schema).await;

    prop_assert!(
        !blocked.success,
        "the injected marking failure must be reported: {:?}",
        blocked
    );
    prop_assert!(
        blocked
            .error
            .as_deref()
            .is_some_and(|error| error.starts_with("failed to mark tenant provisioned:")),
        "the failure must come from the marking write itself: {:?}",
        blocked
    );
    prop_assert_eq!(
        tenant_row(&env.admin, witness).await?,
        before,
        "a failed marking write must leave the tenant row unchanged"
    );
    prop_assert_eq!(
        table_names(&env.admin, &schema).await,
        expected_template_tables(),
        "the whole template must already be in place when the marking write runs, which is \
         what makes that write the last statement of {}",
        schema
    );
    Ok(())
}

/// For any number of bootstrap runs at least one, exactly one seed row and one
/// schema exist — starting from the unmarked-but-provisioned state the blocked
/// witness left behind, which is exactly what a partial failure produces.
async fn assert_bootstrap_converges(
    env: &OrderingEnvironment,
    case: &OrderingCase,
) -> Result<(), TestCaseError> {
    let schema = case.ordering_schema();
    // What the first run established: its object snapshot, its seed tenant, and
    // how many schemas the database then held.
    let mut baseline: Option<(Vec<String>, Uuid, i64)> = None;

    for run in 1..=case.bootstrap_runs {
        let result = bootstrap(&env.registry, &schema).await;
        prop_assert!(
            result.success,
            "bootstrap run {} of {} must succeed: {:?}",
            run,
            case.bootstrap_runs,
            result
        );
        prop_assert_eq!(&result.schema_name, &schema);
        let tenant = result
            .tenant_id
            .expect("a successful bootstrap names its tenant");
        prop_assert_eq!(
            result.created,
            run == 1,
            "only the first run may insert the seed row (run {})",
            run
        );

        let snapshot = object_snapshot(&env.admin, &schema).await;
        let schemas = schema_count(&env.admin).await;
        if let Some((expected_snapshot, first_tenant, first_schemas)) = &baseline {
            prop_assert_eq!(
                &snapshot,
                expected_snapshot,
                "bootstrap run {} must leave every object of {} identical",
                run,
                schema
            );
            prop_assert_eq!(
                tenant,
                *first_tenant,
                "every run must recognize the seed row the first inserted"
            );
            prop_assert_eq!(
                schemas,
                *first_schemas,
                "bootstrap run {} must create no duplicate schema",
                run
            );
        } else {
            prop_assert!(!snapshot.is_empty(), "the seed schema must hold objects");
            baseline = Some((snapshot, tenant, schemas));
        }

        // Requirement 4.22, after every run rather than only the last.
        prop_assert_eq!(
            rows_for_schema(&env.admin, &schema).await,
            vec![(SEED_TENANT_NAME.to_owned(), true)],
            "exactly one seed row, pooled and therefore with a null DSN, may be routed to {} \
             after run {}",
            schema,
            run
        );
    }

    prop_assert_eq!(
        table_names(&env.admin, &schema).await,
        expected_template_tables(),
        "{} must hold the whole template after bootstrapping",
        schema
    );
    Ok(())
}

/// Re-provisioning an existing, already-provisioned target succeeds and changes
/// nothing.
async fn assert_reprovisioning_changes_nothing(
    env: &OrderingEnvironment,
) -> Result<(), TestCaseError> {
    let result = provision_startup_pool_tenant(
        &env.registry,
        env.catalog(),
        env.established_tenant,
        ESTABLISHED_TARGET,
    )
    .await;

    prop_assert!(
        result.success,
        "re-provisioning an existing schema must succeed: {:?}",
        result
    );
    prop_assert_eq!(result.schema_name.as_deref(), Some(ESTABLISHED_TARGET));
    prop_assert_eq!(
        object_snapshot(&env.admin, ESTABLISHED_TARGET).await,
        env.established_snapshot.clone(),
        "re-provisioning must leave the existing schema and tables unchanged"
    );
    prop_assert_eq!(
        tenant_row(&env.admin, env.established_tenant).await?,
        env.established_row.clone(),
        "re-provisioning must rewrite the same routing values"
    );
    prop_assert!(
        env.established_row.contains(&format!("|{NULL_MARKER}|")),
        "the reference row must stay pooled: {}",
        env.established_row
    );
    Ok(())
}

async fn run_ordering_case(
    env: &OrderingEnvironment,
    case: &OrderingCase,
) -> Result<(), TestCaseError> {
    reset_case(env, case).await?;
    let outcome = ordering_case_body(env, case).await;
    // Cleanup runs whether or not the body held, so a shrink iteration starts
    // from the same state as the case it is shrinking.
    reset_case(env, case).await?;
    outcome
}

async fn ordering_case_body(
    env: &OrderingEnvironment,
    case: &OrderingCase,
) -> Result<(), TestCaseError> {
    assert_failure_marks_nothing(env, case).await?;
    assert_the_catalog_write_is_last(env, case).await?;
    assert_bootstrap_converges(env, case).await?;
    assert_reprovisioning_changes_nothing(env).await
}

/// Feature: unified-rust-backend, Property P10 (ordering half): no tenant is
/// marked provisioned by a run that failed before the Global Catalog write.
///
/// Each fixed-seed generated case injects one real failure at one step preceding
/// the write — a rejected identifier, a schema the server refuses, a template
/// collision at a generated position, or an unreachable administrative target —
/// and asserts the call returns a failure and leaves the tenant row and the
/// database untouched; then blocks the marking write alone with a trigger to
/// show the write is last, bootstraps the resulting unmarked target one to three
/// times to show exactly one seed row and one schema result, and re-provisions
/// the established reference target to show it is an unchanged no-op.
///
/// **Validates: Requirements 4.15, 4.16, 4.17, 4.20, 4.22**
#[test]
fn no_tenant_is_marked_provisioned_by_a_run_that_failed_before_the_catalog_write() {
    let runtime = property_runtime();
    let harness = match runtime.block_on(PostgresHarness::start()) {
        Ok(harness) => harness,
        Err(error) => {
            eprintln!(
                "P10 ordering property skipped because neither {TEST_DATABASE_URL_ENV} nor a usable testcontainers runtime is available: {error}"
            );
            return;
        }
    };
    harness.export_settings();
    let env = runtime.block_on(OrderingEnvironment::prepare(&harness.url()));
    let mut runner = property_runner(ORDERING_SEED);

    let outcome = runner.run(&ordering_cases(), |case| {
        runtime.block_on(run_ordering_case(&env, &case))
    });

    // Tear down before reporting: the container must be dropped from inside the
    // runtime, which unwinding past this point would prevent.
    runtime.block_on(async {
        env.registry.close_all().await;
        env.admin.close().await;
    });
    harness.shutdown(&runtime);
    if let Err(error) = outcome {
        panic!(
            "Property P10 (ordering half) failed; fixed seed=0x{ORDERING_SEED:016x}; shrunk counterexample: {error}"
        );
    }
}
