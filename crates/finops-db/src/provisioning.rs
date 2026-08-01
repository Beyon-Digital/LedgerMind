//! Tenant storage provisioning and the one bootstrap entry point.
//!
//! This module is the control plane that *creates* tenant storage, whereas
//! [`crate::tenant`] only *routes* to storage that already exists. Two paths are
//! keyed by the tenant's tier: a `STARTUP_POOL` tenant receives a named schema
//! inside the shared tenant pool, and an `ENTERPRISE_SILO` tenant receives a
//! dedicated database whose tenant tables live in its own `public` schema
//! ([`crate::SILO_SCHEMA`]).
//!
//! # Ordering is the contract, not an implementation detail
//!
//! Both paths establish storage *fully* before the single Global Catalog write
//! that marks the tenant provisioned, and that write is the **last** statement
//! either function issues (Requirement 4.15):
//!
//! 1. **validate** the identifier through [`assert_safe_schema_name`] — before
//!    any SQL reaches any connection, so a rejected name opens no transaction
//!    and creates no object;
//! 2. **create the storage location** — `CREATE SCHEMA IF NOT EXISTS` on the
//!    tenant pool, or `CREATE DATABASE` over a dedicated admin connection;
//! 3. **apply the tenant template** through [`upgrade_tenant_template`], which
//!    is a no-op once the target is at head;
//! 4. **only then**, one `UPDATE global_catalog.tenants` marking the tenant
//!    provisioned.
//!
//! The consequence of that order is what the persistence phase is gated on: a
//! failure at any step before the write returns
//! [`ProvisionResult`]`{success: false}` carrying the error and leaves the
//! tenant *unmarked*, because the marking statement was never reached
//! (Requirement 4.16). Nothing needs to be unwound, so nothing is: the whole
//! sequence is idempotent — `CREATE SCHEMA IF NOT EXISTS`, an existence-checked
//! `CREATE DATABASE`, a migrator that applies only pending revisions, and an
//! `UPDATE` that writes the same values every time — and a partially provisioned
//! tenant is completed by simply calling again. Re-invoking a fully provisioned
//! target is therefore a success no-op that leaves the existing schema and
//! tables unchanged (Requirement 4.17).
//!
//! # Why failure is a return value rather than an error
//!
//! Every provisioning function returns a total description of what happened and
//! signals failure through `success: false` with a populated `error` rather than
//! by unwinding (Requirement 4.20). Provisioning is a control-plane operation
//! whose caller — an operator command, the bootstrap routine, a future admin
//! mutation — always needs the *outcome*, including which schema was involved,
//! and never needs to distinguish "returned a failure" from "raised".
//! [`PersistenceError`] values raised underneath are rendered into `error`.
//!
//! # Why `CREATE DATABASE` needs its own connection
//!
//! `CREATE DATABASE` cannot run inside a transaction block and has no
//! `IF NOT EXISTS` clause. So the silo path opens a **dedicated administrative
//! connection** — a single `sqlx` connection, which executes in autocommit
//! because no `BEGIN` is ever issued on it — checks
//! `SELECT 1 FROM pg_database WHERE datname = $1` to stay idempotent, issues the
//! create only when absent, and closes that connection immediately, on the
//! success path and on the failure path alike (Requirement 4.18). It is never
//! registered anywhere, never memoized, and never handed to a caller, so it
//! serves no tenant traffic (Requirement 4.19); the silo's *tenant* connection
//! is the registry's memoized per-DSN connection, obtained separately.

use finops_core::assert_safe_schema_name;
use sea_orm::{
    ColumnTrait, ConnectionTrait, DatabaseBackend, DatabaseConnection, EntityTrait, QueryFilter,
    QuerySelect, Statement, TransactionTrait,
    prelude::{Expr, Uuid},
};
use sqlx::{Connection, Executor, postgres::PgConnection};
use url::Url;

use crate::{
    PersistenceError, Registry, SILO_SCHEMA, STARTUP_POOL, entities::tenant,
    upgrade_global_catalog, upgrade_tenant_template,
};

/// The `tenants.name` recorded for the seed tenant, stable across runs so a
/// re-bootstrap recognizes the row a prior run created.
pub const SEED_TENANT_NAME: &str = "Seed Tenant";

/// The seed tenant's pool schema when a caller expresses no preference.
pub const DEFAULT_SEED_SCHEMA: &str = "tenant_seed";

/// The existence pre-check that stands in for the `IF NOT EXISTS` clause
/// `CREATE DATABASE` does not have.
const PG_DATABASE_EXISTS_SQL: &str = "SELECT 1 FROM pg_database WHERE datname = $1";

/// The seed insert, with the `tenant_tier` cast schema-qualified; see
/// [`insert_seed_tenant`].
const INSERT_SEED_TENANT_SQL: &str = "INSERT INTO global_catalog.tenants \
     (id, name, tier, target_schema_name, db_connection_string) \
     VALUES ($1, $2, CAST($3 AS global_catalog.tenant_tier), $4, NULL)";

/// The total outcome of one provisioning attempt.
///
/// `success` is `true` only when the storage location exists, the tenant
/// template is at head inside it, **and** the Global Catalog write completed.
/// When it is `false`, `error` is populated and no provisioned-marking occurred.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProvisionResult {
    /// Whether storage was fully established *and* the catalog write completed.
    pub success: bool,
    /// The tenant this outcome concerns.
    pub tenant_id: Uuid,
    /// The pool schema for a startup-pool tenant; `None` for paths that target
    /// no named schema.
    pub schema_name: Option<String>,
    /// A description of the successful outcome.
    pub detail: Option<String>,
    /// A description of the failure, or `None` on success.
    pub error: Option<String>,
}

impl ProvisionResult {
    fn failed(tenant_id: Uuid, schema_name: Option<String>, error: String) -> Self {
        Self {
            success: false,
            tenant_id,
            schema_name,
            detail: None,
            error: Some(error),
        }
    }

    fn succeeded(tenant_id: Uuid, schema_name: Option<String>, detail: String) -> Self {
        Self {
            success: true,
            tenant_id,
            schema_name,
            detail: Some(detail),
            error: None,
        }
    }
}

/// Provision a `STARTUP_POOL` tenant into a named schema of the shared pool.
///
/// Runs the mandated order — validate, `CREATE SCHEMA IF NOT EXISTS`, apply the
/// tenant template, and only then the single Global Catalog write recording
/// `target_schema_name` and clearing `db_connection_string` so the resolver
/// keeps routing the tenant to the shared pool (Requirement 4.15).
///
/// Idempotent: an already-provisioned tenant is a success no-op whose schema and
/// tables are left unchanged (Requirement 4.17). Any failure before the catalog
/// write returns `success: false` and leaves the tenant unmarked
/// (Requirement 4.16); nothing is unwound, because nothing that would need
/// unwinding was written.
///
/// The tenant's `tenants` row is created by the caller — [`bootstrap`] inserts
/// the seed row before provisioning — so the catalog write here is an `UPDATE`
/// that touches no row for an unknown tenant.
pub async fn provision_startup_pool_tenant(
    reg: &Registry,
    cat: &DatabaseConnection,
    tenant_id: Uuid,
    schema_name: &str,
) -> ProvisionResult {
    // STEP 1 — the single injection gate, before any SQL reaches any connection.
    let safe_schema = match assert_safe_schema_name(schema_name) {
        Ok(safe_schema) => safe_schema.to_owned(),
        Err(error) => {
            return ProvisionResult::failed(
                tenant_id,
                Some(schema_name.to_owned()),
                format!("invalid schema name: {error}"),
            );
        }
    };

    // STEP 2 — establish storage. Both statements are idempotent, so a retry
    // after a partial failure completes the schema rather than conflicting.
    if let Err(error) = create_pool_schema(&reg.tenant_pool, &safe_schema).await {
        return ProvisionResult::failed(
            tenant_id,
            Some(safe_schema),
            format!("template application failed: {error}"),
        );
    }
    if let Err(error) = upgrade_tenant_template(&reg.tenant_pool, &safe_schema).await {
        return ProvisionResult::failed(
            tenant_id,
            Some(safe_schema),
            format!("template application failed: {error}"),
        );
    }

    // STEP 3 — only now, with the template fully applied, mark provisioned.
    if let Err(error) = mark_startup_pool_provisioned(cat, tenant_id, &safe_schema).await {
        return ProvisionResult::failed(
            tenant_id,
            Some(safe_schema),
            format!("failed to mark tenant provisioned: {error}"),
        );
    }

    ProvisionResult::succeeded(
        tenant_id,
        Some(safe_schema.clone()),
        format!("startup-pool tenant provisioned into schema {safe_schema:?}"),
    )
}

/// Provision an `ENTERPRISE_SILO` tenant into a dedicated database.
///
/// Runs the same order as the pool path with the storage step replaced by an
/// existence-checked `CREATE DATABASE` over a dedicated autocommit
/// administrative connection that is closed immediately and never serves tenant
/// traffic (Requirements 4.18, 4.19). The database name is taken from
/// `silo_dsn` and passes the same identifier gate before it is interpolated.
///
/// The template is applied into the silo's [`SILO_SCHEMA`] over the registry's
/// memoized connection for `silo_dsn`, and the single catalog write recording
/// `db_connection_string = silo_dsn` — the value that makes the resolver route
/// the tenant to its silo — happens last, so a half-built silo is never routed
/// to (Requirement 4.15's ordering, applied to the silo path).
pub async fn provision_enterprise_silo_tenant(
    reg: &Registry,
    cat: &DatabaseConnection,
    tenant_id: Uuid,
    silo_dsn: &str,
    admin_dsn: &str,
) -> ProvisionResult {
    // STEP 1a — derive the target database name and pass it through the gate
    // before any SQL, and before the admin connection is even opened.
    let database = match silo_database_name(silo_dsn) {
        Ok(database) => database,
        Err(error) => return ProvisionResult::failed(tenant_id, None, error),
    };
    let safe_database = match assert_safe_schema_name(&database) {
        Ok(safe_database) => safe_database.to_owned(),
        Err(error) => {
            return ProvisionResult::failed(
                tenant_id,
                None,
                format!("invalid silo database name: {error}"),
            );
        }
    };

    // STEP 1b — the dedicated autocommit admin connection, closed immediately.
    if let Err(error) = create_silo_database_if_absent(admin_dsn, &safe_database).await {
        return ProvisionResult::failed(
            tenant_id,
            None,
            format!("failed to create silo database {safe_database:?}: {error}"),
        );
    }

    // STEP 2 — apply the template into the silo's own schema over the tenant
    // connection, which is a different connection from the admin one above.
    let silo = match reg.silo(silo_dsn).await {
        Ok(silo) => silo,
        Err(error) => {
            return ProvisionResult::failed(
                tenant_id,
                None,
                format!("template application failed: {error}"),
            );
        }
    };
    if let Err(error) = upgrade_tenant_template(&silo, SILO_SCHEMA).await {
        return ProvisionResult::failed(
            tenant_id,
            None,
            format!("template application failed: {error}"),
        );
    }

    // STEP 3 — only now record the DSN the resolver routes on.
    if let Err(error) = record_silo_connection_string(cat, tenant_id, silo_dsn).await {
        return ProvisionResult::failed(
            tenant_id,
            None,
            format!("failed to record silo connection string: {error}"),
        );
    }

    ProvisionResult::succeeded(
        tenant_id,
        None,
        format!("enterprise-silo tenant provisioned into database {safe_database:?}"),
    )
}

/// The total outcome of one [`bootstrap`] run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BootstrapResult {
    /// Whether the catalog is at head, the seed row exists, and its schema and
    /// template were fully provisioned.
    pub success: bool,
    /// The seed tenant's id, absent only when the run failed before the row was
    /// known.
    pub tenant_id: Option<Uuid>,
    /// The seed schema, equal to the seed tenant's `target_schema_name`.
    pub schema_name: String,
    /// Whether *this* run inserted the seed row.
    pub created: bool,
    /// A description of the successful outcome.
    pub detail: Option<String>,
    /// A description of the failure, or `None` on success.
    pub error: Option<String>,
}

impl BootstrapResult {
    fn failed(tenant_id: Option<Uuid>, schema_name: String, created: bool, error: String) -> Self {
        Self {
            success: false,
            tenant_id,
            schema_name,
            created,
            detail: None,
            error: Some(error),
        }
    }
}

/// Bring an empty environment to a working, resolvable seed state.
///
/// Executes the mandated order (Requirement 4.21):
///
/// 1. upgrade the Global Catalog, a no-op when already at head;
/// 2. look the seed tenant up **by `target_schema_name`**, the stable key that
///    lets a later run recognize the row an earlier run inserted;
/// 3. insert the seed `STARTUP_POOL` row only when that lookup found nothing;
/// 4. provision that tenant through [`provision_startup_pool_tenant`].
///
/// The row is inserted *before* provisioning precisely because the provisioner's
/// catalog write is an `UPDATE`: the row must already exist for the marking
/// write to land on it. Running a second time therefore finds the row, skips the
/// insert, and provisions as a no-op, so no duplicate tenant row and no
/// duplicate schema is ever created (Requirement 4.22).
pub async fn bootstrap(reg: &Registry, seed_schema: &str) -> BootstrapResult {
    // Validate at the gate before any DDL or DML interpolates or routes it.
    let safe_schema = match assert_safe_schema_name(seed_schema) {
        Ok(safe_schema) => safe_schema.to_owned(),
        Err(error) => {
            return BootstrapResult::failed(
                None,
                seed_schema.to_owned(),
                false,
                format!("invalid seed schema name: {error}"),
            );
        }
    };
    let cat = reg.global_catalog.as_ref();

    // STEP 1 — bring the catalog to head.
    if let Err(error) = upgrade_global_catalog(cat).await {
        return BootstrapResult::failed(
            None,
            safe_schema,
            false,
            format!("global_catalog migration failed: {error}"),
        );
    }

    // STEP 2 and 3 — look up by the stable schema key, then insert only when
    // absent, so exactly one seed row exists however often this runs.
    let (tenant_id, created) = match find_seed_tenant_id(cat, &safe_schema).await {
        Ok(Some(tenant_id)) => (tenant_id, false),
        Ok(None) => match insert_seed_tenant(cat, &safe_schema).await {
            Ok(tenant_id) => (tenant_id, true),
            Err(error) => {
                return BootstrapResult::failed(
                    None,
                    safe_schema,
                    false,
                    format!("seed tenant row creation failed: {error}"),
                );
            }
        },
        Err(error) => {
            return BootstrapResult::failed(
                None,
                safe_schema,
                false,
                format!("seed tenant row creation failed: {error}"),
            );
        }
    };

    // STEP 4 — provision the seed schema and template; a no-op on later runs.
    let provision = provision_startup_pool_tenant(reg, cat, tenant_id, &safe_schema).await;
    if !provision.success {
        let error = provision
            .error
            .unwrap_or_else(|| "unknown provisioning failure".to_owned());
        return BootstrapResult::failed(
            Some(tenant_id),
            safe_schema,
            created,
            format!("seed tenant provisioning failed: {error}"),
        );
    }

    BootstrapResult {
        success: true,
        tenant_id: Some(tenant_id),
        schema_name: safe_schema.clone(),
        created,
        detail: Some(format!(
            "bootstrapped seed tenant {tenant_id} into schema {safe_schema:?} (created={created})"
        )),
        error: None,
    }
}

/// Create the pool schema if it is absent.
///
/// The migrator repeats this statement inside its own transaction, where it must
/// live so the target exists before the transaction-scoped `search_path` binds
/// it. Issuing it here as well is what makes `CREATE SCHEMA IF NOT EXISTS` an
/// observable provisioning step in its mandated position (Requirement 4.15);
/// being idempotent, the repetition costs nothing.
async fn create_pool_schema(
    pool: &DatabaseConnection,
    safe_schema: &str,
) -> Result<(), PersistenceError> {
    // The identifier reached this interpolation only through the STEP 1 gate.
    let txn = pool.begin().await?;
    txn.execute_unprepared(&format!("CREATE SCHEMA IF NOT EXISTS {safe_schema}"))
        .await?;
    txn.commit().await?;
    Ok(())
}

/// The single Global Catalog write of the startup-pool path.
///
/// One `UPDATE` records `target_schema_name` and clears `db_connection_string`,
/// which is what routes the tenant to the shared pool. Writing the same values
/// on every run keeps re-provisioning a no-op.
async fn mark_startup_pool_provisioned(
    cat: &DatabaseConnection,
    tenant_id: Uuid,
    safe_schema: &str,
) -> Result<(), PersistenceError> {
    tenant::Entity::update_many()
        .col_expr(
            tenant::Column::TargetSchemaName,
            Expr::value(safe_schema.to_owned()),
        )
        .col_expr(
            tenant::Column::DbConnectionString,
            Expr::value(Option::<String>::None),
        )
        .filter(tenant::Column::Id.eq(tenant_id))
        .exec(cat)
        .await?;
    Ok(())
}

/// The single Global Catalog write of the silo path.
async fn record_silo_connection_string(
    cat: &DatabaseConnection,
    tenant_id: Uuid,
    silo_dsn: &str,
) -> Result<(), PersistenceError> {
    tenant::Entity::update_many()
        .col_expr(
            tenant::Column::DbConnectionString,
            Expr::value(silo_dsn.to_owned()),
        )
        .filter(tenant::Column::Id.eq(tenant_id))
        .exec(cat)
        .await?;
    Ok(())
}

/// Find the seed tenant by its stable `target_schema_name` key.
///
/// Only the id is selected, which is all the caller needs and which keeps the
/// lookup independent of how the schema-qualified `tenant_tier` enum decodes.
async fn find_seed_tenant_id(
    cat: &DatabaseConnection,
    safe_schema: &str,
) -> Result<Option<Uuid>, PersistenceError> {
    Ok(tenant::Entity::find()
        .filter(tenant::Column::TargetSchemaName.eq(safe_schema))
        .select_only()
        .column(tenant::Column::Id)
        .into_tuple::<Uuid>()
        .one(cat)
        .await?)
}

/// Insert the seed `STARTUP_POOL` row, leaving `db_connection_string` null.
///
/// The id is generated in process so the inserted row's identity is known
/// without a round trip, and `region` and `created_at` are omitted so the ported
/// column defaults apply.
///
/// The statement is written out rather than built from
/// [`tenant::ActiveModel`] for one reason: the ported Legacy `tenant_tier` enum
/// is a **schema-qualified** type, `global_catalog.tenant_tier`, while SeaORM's
/// active enum renders its insert cast from the bare `enum_name` — which no
/// target's search path resolves, because the Global Catalog connection keeps
/// the ambient `"$user", public` and the tenant pool keeps an empty search path
/// (`crate::registry`). Qualifying the cast here keeps the enum out of the
/// search path entirely. Every value is still bound, never interpolated.
async fn insert_seed_tenant(
    cat: &DatabaseConnection,
    safe_schema: &str,
) -> Result<Uuid, PersistenceError> {
    let tenant_id = Uuid::new_v4();
    cat.execute(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        INSERT_SEED_TENANT_SQL,
        [
            tenant_id.into(),
            SEED_TENANT_NAME.into(),
            STARTUP_POOL.into(),
            safe_schema.into(),
        ],
    ))
    .await?;
    Ok(tenant_id)
}

/// The database component of a silo DSN.
fn silo_database_name(silo_dsn: &str) -> Result<String, String> {
    let url = Url::parse(silo_dsn).map_err(|error| format!("invalid silo_dsn: {error}"))?;
    let database = url.path().trim_start_matches('/');
    if database.is_empty() {
        return Err("silo_dsn does not name a target database".to_owned());
    }
    Ok(database.to_owned())
}

/// Create the silo database over a dedicated autocommit admin connection.
///
/// Returns whether the database was created. The connection is closed
/// immediately after the statement, on the success and failure paths alike, and
/// is never returned, memoized, or otherwise reachable, so it can serve no
/// tenant traffic.
async fn create_silo_database_if_absent(
    admin_dsn: &str,
    safe_database: &str,
) -> Result<bool, sqlx::Error> {
    let mut admin = PgConnection::connect(admin_dsn).await?;
    let outcome = create_database_if_absent(&mut admin, safe_database).await;
    let closed = admin.close().await;
    match outcome {
        Ok(created) => closed.map(|()| created),
        Err(error) => Err(error),
    }
}

/// The existence check and the create, in that order, on an admin connection.
///
/// No `BEGIN` is ever issued on this connection, so the statements execute in
/// autocommit, which `CREATE DATABASE` requires.
async fn create_database_if_absent(
    admin: &mut PgConnection,
    safe_database: &str,
) -> Result<bool, sqlx::Error> {
    let existing: Option<i32> = sqlx::query_scalar(PG_DATABASE_EXISTS_SQL)
        .bind(safe_database)
        .fetch_optional(&mut *admin)
        .await?;
    if existing.is_some() {
        return Ok(false);
    }

    // The identifier reached this interpolation only through the STEP 1a gate,
    // and the check above stands in for the absent `IF NOT EXISTS`.
    admin
        .execute(format!("CREATE DATABASE {safe_database}").as_str())
        .await?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use sea_orm::{DatabaseBackend, DbErr, MockDatabase, MockExecResult};

    use super::*;

    const TENANT_ID: u128 = 0x2_14;
    const UNSAFE_SCHEMA: &str = "tenant_ok; DROP SCHEMA public CASCADE";

    fn tenant_id() -> Uuid {
        Uuid::from_u128(TENANT_ID)
    }

    fn empty_mock() -> DatabaseConnection {
        MockDatabase::new(DatabaseBackend::Postgres).into_connection()
    }

    fn mock_with_exec_results(count: usize) -> DatabaseConnection {
        MockDatabase::new(DatabaseBackend::Postgres)
            .append_exec_results(vec![
                MockExecResult {
                    last_insert_id: 0,
                    rows_affected: 1,
                };
                count
            ])
            .into_connection()
    }

    fn log_of(connection: DatabaseConnection) -> String {
        format!("{:?}", connection.into_transaction_log())
    }

    #[tokio::test]
    async fn unsafe_pool_schema_is_rejected_before_any_statement_is_issued() {
        let registry = Registry::from_connections(empty_mock(), empty_mock());
        let catalog = empty_mock();

        let result =
            provision_startup_pool_tenant(&registry, &catalog, tenant_id(), UNSAFE_SCHEMA).await;

        assert!(!result.success);
        assert_eq!(result.schema_name.as_deref(), Some(UNSAFE_SCHEMA));
        assert!(
            result
                .error
                .as_deref()
                .is_some_and(|error| error.starts_with("invalid schema name:")),
            "{result:?}"
        );
        assert_eq!(
            log_of(catalog),
            "[]",
            "a rejected identifier must reach no catalog statement"
        );
        let (pool_statements, pool_log) = registry.into_tenant_pool_transaction_log();
        assert_eq!(pool_statements, 0, "unexpected pool statements: {pool_log}");
    }

    #[tokio::test]
    async fn storage_failure_never_reaches_the_catalog_write() {
        // The pool mock has no results appended, so the very first storage
        // statement fails — the earliest possible failure before the write.
        let registry = Registry::from_connections(empty_mock(), empty_mock());
        let catalog = empty_mock();

        let result =
            provision_startup_pool_tenant(&registry, &catalog, tenant_id(), "tenant_partial").await;

        assert!(!result.success);
        assert_eq!(result.schema_name.as_deref(), Some("tenant_partial"));
        assert!(
            result
                .error
                .as_deref()
                .is_some_and(|error| error.starts_with("template application failed:")),
            "{result:?}"
        );
        let catalog_log = log_of(catalog);
        assert!(
            !catalog_log.contains("UPDATE"),
            "the tenant must stay unmarked on a partial failure: {catalog_log}"
        );
    }

    #[tokio::test]
    async fn the_pool_schema_step_precedes_the_template_and_is_idempotent_sql() {
        let pool = mock_with_exec_results(1);
        create_pool_schema(&pool, "tenant_step_two")
            .await
            .expect("the schema step should succeed");

        let log = log_of(pool);
        assert!(
            log.contains("CREATE SCHEMA IF NOT EXISTS tenant_step_two"),
            "{log}"
        );
        assert!(!log.contains("DROP"), "{log}");
    }

    #[tokio::test]
    async fn the_catalog_write_is_one_update_recording_the_schema_and_clearing_the_dsn() {
        let catalog = mock_with_exec_results(1);
        mark_startup_pool_provisioned(&catalog, tenant_id(), "tenant_marked")
            .await
            .expect("the catalog write should succeed");

        let log = log_of(catalog);
        assert_eq!(
            log.matches("Statement { sql:").count(),
            1,
            "the provisioned-marking must be a single statement: {log}"
        );
        assert!(
            log.contains("UPDATE \\\"global_catalog\\\".\\\"tenants\\\""),
            "{log}"
        );
        assert!(log.contains("target_schema_name"), "{log}");
        assert!(log.contains("db_connection_string"), "{log}");
        assert!(
            log.contains("String(None)"),
            "the pool route needs a null DSN: {log}"
        );
        assert!(log.contains(&tenant_id().to_string()), "{log}");
    }

    #[tokio::test]
    async fn a_failing_catalog_write_is_reported_rather_than_unwound() {
        let catalog = MockDatabase::new(DatabaseBackend::Postgres)
            .append_exec_errors(vec![DbErr::Custom("catalog unavailable".into())])
            .into_connection();

        let error = mark_startup_pool_provisioned(&catalog, tenant_id(), "tenant_unwritable")
            .await
            .expect_err("the mocked catalog write must fail");

        assert!(
            matches!(error, PersistenceError::Db(DbErr::Custom(ref value)) if value == "catalog unavailable"),
            "{error:?}"
        );
    }

    #[tokio::test]
    async fn the_silo_dsn_gate_precedes_the_admin_connection() {
        // An unusable admin DSN proves no admin connection was attempted: the
        // returned error is the DSN gate's, not a connection failure.
        let registry = Registry::from_connections(empty_mock(), empty_mock());
        let catalog = empty_mock();
        let unusable_admin = "postgresql://unreachable.invalid:1/postgres";

        for dsn in ["postgresql://silo.invalid", "postgresql://silo.invalid/"] {
            let result = provision_enterprise_silo_tenant(
                &registry,
                &catalog,
                tenant_id(),
                dsn,
                unusable_admin,
            )
            .await;
            assert!(!result.success);
            assert_eq!(result.schema_name, None);
            assert_eq!(
                result.error.as_deref(),
                Some("silo_dsn does not name a target database"),
                "a DSN without a database must fail at the gate: {result:?}"
            );
        }

        let result = provision_enterprise_silo_tenant(
            &registry,
            &catalog,
            tenant_id(),
            "postgresql://silo.invalid/silo_ok;DROP DATABASE postgres",
            unusable_admin,
        )
        .await;
        assert!(!result.success);
        assert!(
            result
                .error
                .as_deref()
                .is_some_and(|error| error.starts_with("invalid silo database name:")),
            "{result:?}"
        );
        assert_eq!(log_of(catalog), "[]", "no catalog write may occur");
    }

    #[test]
    fn the_silo_database_name_comes_from_the_dsn_path() {
        assert_eq!(
            silo_database_name("postgresql://user:pw@silo.invalid:5432/tenant_acme").as_deref(),
            Ok("tenant_acme")
        );
        assert!(silo_database_name("postgresql://silo.invalid").is_err());
        assert!(silo_database_name("not a url").is_err());
    }

    #[tokio::test]
    async fn the_seed_insert_qualifies_the_ported_enum_and_binds_every_value() {
        let catalog = mock_with_exec_results(1);
        let tenant_id = insert_seed_tenant(&catalog, "tenant_seeded")
            .await
            .expect("the seed insert should succeed");

        let log = log_of(catalog);
        assert!(
            log.contains("CAST($3 AS global_catalog.tenant_tier)"),
            "the ported enum is schema-qualified and must be cast as such: {log}"
        );
        assert!(log.contains("INSERT INTO global_catalog.tenants"), "{log}");
        assert!(log.contains(&tenant_id.to_string()), "{log}");
        assert!(log.contains(STARTUP_POOL), "{log}");
        assert!(log.contains("tenant_seeded"), "{log}");
    }

    #[tokio::test]
    async fn bootstrap_rejects_an_unsafe_seed_schema_before_any_statement() {
        let registry = Registry::from_connections(empty_mock(), empty_mock());

        let result = bootstrap(&registry, UNSAFE_SCHEMA).await;

        assert!(!result.success);
        assert_eq!(result.schema_name, UNSAFE_SCHEMA);
        assert_eq!(result.tenant_id, None);
        assert!(!result.created);
        assert!(
            result
                .error
                .as_deref()
                .is_some_and(|error| error.starts_with("invalid seed schema name:")),
            "{result:?}"
        );
        let (statements, log) = registry.into_global_catalog_transaction_log();
        assert_eq!(statements, 0, "unexpected catalog statements: {log}");
    }

    #[tokio::test]
    async fn bootstrap_stops_at_a_failed_upgrade_without_seeding_a_row() {
        let registry = Registry::from_connections(empty_mock(), empty_mock());

        let result = bootstrap(&registry, DEFAULT_SEED_SCHEMA).await;

        assert!(!result.success);
        assert_eq!(result.tenant_id, None);
        assert!(!result.created);
        assert!(
            result
                .error
                .as_deref()
                .is_some_and(|error| error.starts_with("global_catalog migration failed:")),
            "{result:?}"
        );
        let (_, log) = registry.into_global_catalog_transaction_log();
        assert!(
            !log.contains("INSERT INTO") && !log.contains("tenants"),
            "the seed row must not be looked up or inserted before the upgrade succeeds: {log}"
        );
    }
}
