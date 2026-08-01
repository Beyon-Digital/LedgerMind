//! Global Catalog tenant-target resolution and transaction-scoped isolation.
//!
//! The stored `global_catalog.tenants` row selected by `TenantContext::tenant_id`
//! is the sole routing authority. Context schema names, users, and scopes never
//! influence the target. Tenant data-plane work receives only a
//! [`DatabaseTransaction`]: startup-pool transactions install a validated
//! transaction-local search path before the handle is returned, while silo
//! transactions run on the registry's memoized per-DSN connection.

use std::sync::Arc;

use finops_core::{TenantContext, assert_safe_schema_name};
use sea_orm::{
    ConnectionTrait, DatabaseConnection, DatabaseTransaction, EntityTrait, TransactionTrait,
    prelude::Uuid,
};

use crate::{PersistenceError, Registry, entities::tenant};

/// Shared-schema tenant tier stored in the Global Catalog.
pub const STARTUP_POOL: &str = "STARTUP_POOL";
/// Dedicated-database tenant tier stored in the Global Catalog.
pub const ENTERPRISE_SILO: &str = "ENTERPRISE_SILO";

const SET_LOCAL_SEARCH_PATH_PREFIX: &str = "SET LOCAL search_path TO ";

/// Opaque description of the connection and optional schema selected from the
/// tenant's stored catalog row.
///
/// The connection remains private deliberately: resolving a target must not
/// provide a bare connection usable for tenant queries. [`tenant_txn`] is the
/// only public route from a tenant context to a tenant-scoped database handle.
pub struct ResolvedTarget {
    conn: Arc<DatabaseConnection>,
    schema_name: Option<String>,
}

impl ResolvedTarget {
    /// The validated startup-pool schema, or `None` for an enterprise silo.
    #[must_use]
    pub fn schema_name(&self) -> Option<&str> {
        self.schema_name.as_deref()
    }
}

/// Resolve a tenant's physical target solely from its stored Global Catalog row.
///
/// Only `ctx.tenant_id` is read. A malformed UUID is indistinguishable from an
/// unknown catalog tenant. Enterprise silos with a null, empty, or whitespace-
/// only DSN fail closed and never fall back to the shared tenant pool.
pub async fn resolve_target(
    reg: &Registry,
    cat: &DatabaseConnection,
    ctx: &TenantContext,
) -> Result<ResolvedTarget, PersistenceError> {
    let tenant_id = Uuid::parse_str(&ctx.tenant_id)
        .map_err(|_| PersistenceError::TenantResolution(ctx.tenant_id.clone()))?;
    let stored = tenant::Entity::find_by_id(tenant_id)
        .one(cat)
        .await?
        .ok_or_else(|| PersistenceError::TenantResolution(ctx.tenant_id.clone()))?;

    match stored.tier {
        tenant::TenantTier::StartupPool => {
            let schema_name = assert_safe_schema_name(&stored.target_schema_name)
                .map_err(|_| PersistenceError::UnsafeSchemaName(stored.target_schema_name.clone()))?
                .to_owned();
            Ok(ResolvedTarget {
                conn: Arc::clone(&reg.tenant_pool),
                schema_name: Some(schema_name),
            })
        }
        tenant::TenantTier::EnterpriseSilo => {
            let dsn = stored
                .db_connection_string
                .filter(|value| !value.trim().is_empty())
                .ok_or_else(|| PersistenceError::SiloRouting(ctx.tenant_id.clone()))?;
            let conn = reg.silo(&dsn).await?;
            Ok(ResolvedTarget {
                conn,
                schema_name: None,
            })
        }
    }
}

/// Open the single transaction in which all tenant-scoped work must occur.
///
/// For a startup-pool target this begins the transaction first and then issues
/// exactly `SET LOCAL search_path TO <validated_schema>` through
/// `execute_unprepared`. The transaction is returned only after that statement
/// succeeds, so callers cannot issue a tenant query before isolation is active.
/// `SET LOCAL` reverts on commit, rollback, and rollback-on-drop. Enterprise
/// silos begin on their registry-routed connection and issue no search-path SQL.
/// No timeout is applied: the retired network commit timeout has no in-process
/// transaction counterpart.
pub async fn tenant_txn(
    reg: &Registry,
    cat: &DatabaseConnection,
    ctx: &TenantContext,
) -> Result<DatabaseTransaction, PersistenceError> {
    let target = resolve_target(reg, cat, ctx).await?;
    let txn = target.conn.begin().await?;

    if let Some(schema_name) = target.schema_name {
        // The identifier reached this interpolation only through
        // `assert_safe_schema_name` in `resolve_target`.
        txn.execute_unprepared(&format!("{SET_LOCAL_SEARCH_PATH_PREFIX}{schema_name}"))
            .await?;
    }

    Ok(txn)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use chrono::Utc;
    use finops_core::TenantContext;
    use sea_orm::{
        ConnectionTrait, DatabaseBackend, DatabaseConnection, DbErr, MockDatabase, MockExecResult,
        prelude::Uuid,
    };

    use super::*;

    const STORED_SCHEMA: &str = "tenant_stored_acme";
    const SILO_DSN: &str = "postgresql://silo-user:secret@silo.internal/ledger";

    fn next_tenant_id() -> Uuid {
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        Uuid::from_u128(u128::from(NEXT_ID.fetch_add(1, Ordering::Relaxed)))
    }

    fn context(tenant_id: Uuid) -> TenantContext {
        TenantContext {
            user_id: "attacker-controlled-user".into(),
            tenant_id: tenant_id.to_string(),
            schema_name: "tenant_context_must_never_route".into(),
            scopes: vec!["admin".into()],
        }
    }

    fn stored_tenant(
        tenant_id: Uuid,
        tier: tenant::TenantTier,
        dsn: Option<&str>,
        schema_name: &str,
    ) -> tenant::Model {
        tenant::Model {
            id: tenant_id,
            name: "Stored tenant".into(),
            tier,
            db_connection_string: dsn.map(str::to_owned),
            target_schema_name: schema_name.into(),
            region: "eastus2".into(),
            created_at: Utc::now().fixed_offset(),
        }
    }

    fn empty_mock() -> DatabaseConnection {
        MockDatabase::new(DatabaseBackend::Postgres).into_connection()
    }

    fn mock_with_exec_results(count: usize) -> DatabaseConnection {
        MockDatabase::new(DatabaseBackend::Postgres)
            .append_exec_results(vec![
                MockExecResult {
                    last_insert_id: 0,
                    rows_affected: 0,
                };
                count
            ])
            .into_connection()
    }

    fn catalog_with(row: tenant::Model) -> DatabaseConnection {
        MockDatabase::new(DatabaseBackend::Postgres)
            .append_query_results(vec![vec![row]])
            .into_connection()
    }

    fn catalog_without_tenant() -> DatabaseConnection {
        MockDatabase::new(DatabaseBackend::Postgres)
            .append_query_results::<tenant::Model, _, _>(vec![vec![]])
            .into_connection()
    }

    fn registry_with_pool(pool: DatabaseConnection) -> Registry {
        Registry::from_connections(empty_mock(), pool)
    }

    fn transaction_log_text(connection: DatabaseConnection) -> String {
        format!("{:?}", connection.into_transaction_log())
    }

    fn require_error<T>(
        result: Result<T, PersistenceError>,
        success_message: &str,
    ) -> PersistenceError {
        match result {
            Ok(_) => panic!("{success_message}"),
            Err(error) => error,
        }
    }

    fn assert_no_target_transactions((count, text): (usize, String)) {
        assert_eq!(count, 0, "unexpected target transaction log: {text}");
        assert_eq!(text, "[]");
    }

    #[tokio::test]
    async fn startup_pool_uses_only_stored_catalog_schema_and_shared_pool() {
        let tenant_id = next_tenant_id();
        let catalog = catalog_with(stored_tenant(
            tenant_id,
            tenant::TenantTier::StartupPool,
            Some("ignored-for-pool"),
            STORED_SCHEMA,
        ));
        let registry = registry_with_pool(empty_mock());
        let target = resolve_target(&registry, &catalog, &context(tenant_id))
            .await
            .expect("stored startup tenant should resolve");

        assert!(Arc::ptr_eq(&target.conn, &registry.tenant_pool));
        assert_eq!(target.schema_name(), Some(STORED_SCHEMA));
        assert_ne!(
            target.schema_name(),
            Some("tenant_context_must_never_route")
        );

        let catalog_log = transaction_log_text(catalog);
        assert!(catalog_log.contains("global_catalog"), "{catalog_log}");
        assert!(catalog_log.contains("tenants"), "{catalog_log}");
        assert!(
            catalog_log.contains(&tenant_id.to_string()),
            "{catalog_log}"
        );
    }

    #[tokio::test]
    async fn enterprise_silo_uses_registry_silo_route_and_no_schema() {
        let tenant_id = next_tenant_id();
        let catalog = catalog_with(stored_tenant(
            tenant_id,
            tenant::TenantTier::EnterpriseSilo,
            Some(SILO_DSN),
            "ignored_silo_schema",
        ));
        let registry = registry_with_pool(empty_mock());
        registry.cache_silo_connection(SILO_DSN, empty_mock());

        let target = resolve_target(&registry, &catalog, &context(tenant_id))
            .await
            .expect("stored silo tenant should resolve");

        assert_eq!(target.schema_name(), None);
        let cached = registry
            .silo(SILO_DSN)
            .await
            .expect("the resolved DSN must stay memoized");
        assert!(Arc::ptr_eq(&target.conn, &cached));
        drop(target);
        drop(cached);
        assert_no_target_transactions(registry.take_cached_silo_transaction_log(SILO_DSN));
    }

    #[tokio::test]
    async fn malformed_and_unknown_tenants_return_tenant_resolution() {
        let malformed = TenantContext {
            tenant_id: "not-a-uuid".into(),
            ..context(next_tenant_id())
        };
        let malformed_catalog = empty_mock();
        let registry = registry_with_pool(empty_mock());

        let malformed_error = require_error(
            resolve_target(&registry, &malformed_catalog, &malformed).await,
            "a malformed id must not resolve",
        );
        assert!(matches!(
            malformed_error,
            PersistenceError::TenantResolution(ref value) if value == "not-a-uuid"
        ));
        assert_eq!(transaction_log_text(malformed_catalog), "[]");

        let unknown_id = next_tenant_id();
        let unknown_catalog = catalog_without_tenant();
        let unknown_error = require_error(
            resolve_target(&registry, &unknown_catalog, &context(unknown_id)).await,
            "an absent catalog row must not resolve",
        );
        assert!(matches!(
            unknown_error,
            PersistenceError::TenantResolution(ref value) if value == &unknown_id.to_string()
        ));
        assert_no_target_transactions(registry.into_tenant_pool_transaction_log());
    }

    #[tokio::test]
    async fn missing_or_empty_silo_dsn_never_falls_back_to_pool() {
        for dsn in [None, Some(""), Some("   \t")] {
            let tenant_id = next_tenant_id();
            let catalog = catalog_with(stored_tenant(
                tenant_id,
                tenant::TenantTier::EnterpriseSilo,
                dsn,
                "ignored_silo_schema",
            ));
            let registry = registry_with_pool(empty_mock());

            let error = require_error(
                resolve_target(&registry, &catalog, &context(tenant_id)).await,
                "an empty-ish silo DSN must fail closed",
            );
            assert!(matches!(
                error,
                PersistenceError::SiloRouting(ref value) if value == &tenant_id.to_string()
            ));
            assert_no_target_transactions(registry.into_tenant_pool_transaction_log());
        }
    }

    #[tokio::test]
    async fn unsafe_stored_pool_schema_is_rejected_before_pool_begin() {
        let tenant_id = next_tenant_id();
        let unsafe_schema = "tenant_ok; SET ROLE superuser";
        let catalog = catalog_with(stored_tenant(
            tenant_id,
            tenant::TenantTier::StartupPool,
            None,
            unsafe_schema,
        ));
        let registry = registry_with_pool(empty_mock());

        let error = require_error(
            tenant_txn(&registry, &catalog, &context(tenant_id)).await,
            "unsafe schema must be rejected",
        );
        assert!(matches!(
            error,
            PersistenceError::UnsafeSchemaName(ref value) if value == unsafe_schema
        ));
        assert_no_target_transactions(registry.into_tenant_pool_transaction_log());
    }

    #[tokio::test]
    async fn startup_transaction_sets_exact_local_search_path_before_tenant_sql_and_commits() {
        let tenant_id = next_tenant_id();
        let catalog = catalog_with(stored_tenant(
            tenant_id,
            tenant::TenantTier::StartupPool,
            None,
            STORED_SCHEMA,
        ));
        let registry = registry_with_pool(mock_with_exec_results(2));

        let txn = tenant_txn(&registry, &catalog, &context(tenant_id))
            .await
            .expect("startup transaction should open");
        txn.execute_unprepared("SELECT tenant_work_after_scope")
            .await
            .expect("tenant work should run on the returned transaction");
        txn.commit().await.expect("transaction should commit");

        let (transaction_count, log) = registry.into_tenant_pool_transaction_log();
        assert_eq!(
            transaction_count, 1,
            "tenant SQL must stay in one transaction"
        );
        let set_position = log
            .find("SET LOCAL search_path TO tenant_stored_acme")
            .expect("the exact SET LOCAL statement must be recorded");
        let query_position = log
            .find("SELECT tenant_work_after_scope")
            .expect("tenant work must be recorded");
        assert!(set_position < query_position, "{log}");
        assert!(
            !log.contains("SET search_path"),
            "session SET is forbidden: {log}"
        );
    }

    #[tokio::test]
    async fn startup_transaction_can_roll_back_after_scope_setup() {
        let tenant_id = next_tenant_id();
        let catalog = catalog_with(stored_tenant(
            tenant_id,
            tenant::TenantTier::StartupPool,
            None,
            STORED_SCHEMA,
        ));
        let registry = registry_with_pool(mock_with_exec_results(2));

        let txn = tenant_txn(&registry, &catalog, &context(tenant_id))
            .await
            .expect("startup transaction should open");
        txn.execute_unprepared("SELECT tenant_work_to_rollback")
            .await
            .expect("tenant work should run inside the transaction");
        txn.rollback().await.expect("transaction should roll back");

        let (transaction_count, log) = registry.into_tenant_pool_transaction_log();
        assert_eq!(
            transaction_count, 1,
            "tenant SQL must stay in one transaction"
        );
        assert!(
            log.contains("SET LOCAL search_path TO tenant_stored_acme"),
            "{log}"
        );
        assert!(log.contains("SELECT tenant_work_to_rollback"), "{log}");
    }

    #[tokio::test]
    async fn silo_transaction_issues_no_search_path_statement() {
        let tenant_id = next_tenant_id();
        let catalog = catalog_with(stored_tenant(
            tenant_id,
            tenant::TenantTier::EnterpriseSilo,
            Some(SILO_DSN),
            "ignored_silo_schema",
        ));
        let registry = registry_with_pool(empty_mock());
        registry.cache_silo_connection(SILO_DSN, mock_with_exec_results(1));

        let txn = tenant_txn(&registry, &catalog, &context(tenant_id))
            .await
            .expect("silo transaction should open");
        txn.execute_unprepared("SELECT silo_tenant_work")
            .await
            .expect("silo work should use the returned transaction");
        txn.commit().await.expect("silo transaction should commit");

        let (transaction_count, log) = registry.take_cached_silo_transaction_log(SILO_DSN);
        assert_eq!(
            transaction_count, 1,
            "silo SQL must stay in one transaction"
        );
        assert!(log.contains("SELECT silo_tenant_work"), "{log}");
        assert!(
            !log.contains("search_path"),
            "silo routing must not set search_path: {log}"
        );
    }

    #[tokio::test]
    async fn set_local_failure_returns_no_transaction_to_the_caller() {
        let tenant_id = next_tenant_id();
        let catalog = catalog_with(stored_tenant(
            tenant_id,
            tenant::TenantTier::StartupPool,
            None,
            STORED_SCHEMA,
        ));
        let pool = MockDatabase::new(DatabaseBackend::Postgres)
            .append_exec_errors(vec![DbErr::Custom("set-local failed".into())])
            .into_connection();
        let registry = registry_with_pool(pool);

        let error = require_error(
            tenant_txn(&registry, &catalog, &context(tenant_id)).await,
            "SET LOCAL failure must withhold the transaction",
        );
        assert!(matches!(
            error,
            PersistenceError::Db(DbErr::Custom(ref value)) if value == "set-local failed"
        ));
    }

    #[tokio::test]
    async fn catalog_query_failure_opens_no_tenant_transaction() {
        let tenant_id = next_tenant_id();
        let catalog = MockDatabase::new(DatabaseBackend::Postgres)
            .append_query_errors(vec![DbErr::Custom("catalog unavailable".into())])
            .into_connection();
        let registry = registry_with_pool(empty_mock());

        let error = require_error(
            tenant_txn(&registry, &catalog, &context(tenant_id)).await,
            "catalog failure must prevent target transaction creation",
        );
        assert!(matches!(
            error,
            PersistenceError::Db(DbErr::Custom(ref value)) if value == "catalog unavailable"
        ));
        assert_no_target_transactions(registry.into_tenant_pool_transaction_log());
    }
}

#[cfg(test)]
mod routing_order_property_tests {
    use chrono::Utc;
    use finops_core::TenantContext;
    use proptest::{
        prelude::*,
        string::string_regex,
        test_runner::{RngAlgorithm, RngSeed},
    };
    use sea_orm::{
        ConnectionTrait, DatabaseBackend, DatabaseConnection, MockDatabase, MockExecResult,
        prelude::Uuid,
    };

    use super::*;

    const ROUTING_PROPERTY_CASES: u32 = 256;
    const ROUTING_PROPERTY_SEED: u64 = 0x4c45_4447_4552_3239;

    #[derive(Clone, Debug)]
    struct RoutingCase {
        schema_suffix: String,
        pool_query_marker: String,
        silo_query_marker: String,
        silo_dsn_suffix: String,
        pool_tenant: Uuid,
        silo_tenant: Uuid,
        unknown_tenant: Uuid,
        empty_silo_tenant: Uuid,
        emptyish_dsn: Option<String>,
    }

    fn routing_cases() -> impl Strategy<Value = RoutingCase> {
        (
            string_regex("[a-z][a-z0-9]{0,20}").expect("safe schema suffix regex"),
            string_regex("[a-z][a-z0-9_]{0,24}").expect("pool query marker regex"),
            string_regex("[a-z][a-z0-9_]{0,24}").expect("silo query marker regex"),
            string_regex("[a-z0-9]{1,20}").expect("silo DSN suffix regex"),
            any::<[u128; 4]>(),
            prop_oneof![
                Just(None),
                proptest::sample::select(vec!["", " ", "\t", "\n", " \t\r\n "])
                    .prop_map(|value| Some(value.to_owned())),
            ],
        )
            .prop_map(
                |(
                    schema_suffix,
                    pool_query_marker,
                    silo_query_marker,
                    silo_dsn_suffix,
                    tenant_ids,
                    emptyish_dsn,
                )| RoutingCase {
                    schema_suffix,
                    pool_query_marker,
                    silo_query_marker,
                    silo_dsn_suffix,
                    pool_tenant: Uuid::from_u128(tenant_ids[0]),
                    silo_tenant: Uuid::from_u128(tenant_ids[1]),
                    unknown_tenant: Uuid::from_u128(tenant_ids[2]),
                    empty_silo_tenant: Uuid::from_u128(tenant_ids[3]),
                    emptyish_dsn,
                },
            )
    }

    fn context(tenant_id: Uuid) -> TenantContext {
        TenantContext {
            user_id: "routing-property-user".into(),
            tenant_id: tenant_id.to_string(),
            schema_name: "context_schema_is_not_authoritative".into(),
            scopes: vec!["routing:test".into()],
        }
    }

    fn stored_tenant(
        tenant_id: Uuid,
        tier: tenant::TenantTier,
        dsn: Option<String>,
        schema_name: String,
    ) -> tenant::Model {
        tenant::Model {
            id: tenant_id,
            name: "Routing property tenant".into(),
            tier,
            db_connection_string: dsn,
            target_schema_name: schema_name,
            region: "test".into(),
            created_at: Utc::now().fixed_offset(),
        }
    }

    fn empty_mock() -> DatabaseConnection {
        MockDatabase::new(DatabaseBackend::Postgres).into_connection()
    }

    fn mock_with_exec_results(count: usize) -> DatabaseConnection {
        MockDatabase::new(DatabaseBackend::Postgres)
            .append_exec_results(vec![
                MockExecResult {
                    last_insert_id: 0,
                    rows_affected: 0,
                };
                count
            ])
            .into_connection()
    }

    fn catalog_with(row: tenant::Model) -> DatabaseConnection {
        MockDatabase::new(DatabaseBackend::Postgres)
            .append_query_results(vec![vec![row]])
            .into_connection()
    }

    fn catalog_without_tenant() -> DatabaseConnection {
        MockDatabase::new(DatabaseBackend::Postgres)
            .append_query_results::<tenant::Model, _, _>(vec![vec![]])
            .into_connection()
    }

    fn require_error<T>(result: Result<T, PersistenceError>, message: &str) -> PersistenceError {
        match result {
            Ok(_) => panic!("{message}"),
            Err(error) => error,
        }
    }

    async fn assert_routing_case(case: RoutingCase) -> Result<(), TestCaseError> {
        let schema = format!("tenant_route_{}", case.schema_suffix);
        let set_local = format!("SET LOCAL search_path TO {schema}");
        let pool_query = format!("SELECT pool_route_{}", case.pool_query_marker);
        let pool_catalog = catalog_with(stored_tenant(
            case.pool_tenant,
            tenant::TenantTier::StartupPool,
            None,
            schema,
        ));
        let pool_registry = Registry::from_connections(empty_mock(), mock_with_exec_results(2));
        let pool_txn = tenant_txn(&pool_registry, &pool_catalog, &context(case.pool_tenant))
            .await
            .map_err(|error| TestCaseError::fail(format!("pool routing failed: {error}")))?;
        pool_txn
            .execute_unprepared(&pool_query)
            .await
            .map_err(|error| TestCaseError::fail(format!("pool tenant query failed: {error}")))?;
        pool_txn
            .commit()
            .await
            .map_err(|error| TestCaseError::fail(format!("pool commit failed: {error}")))?;

        let (pool_transactions, pool_log) = pool_registry.into_tenant_pool_transaction_log();
        prop_assert_eq!(
            pool_transactions,
            1,
            "pool route must BEGIN exactly one transaction; log={}",
            pool_log
        );
        prop_assert_eq!(
            pool_log.matches(&set_local).count(),
            1,
            "pool route must issue exactly one SET LOCAL; log={}",
            pool_log
        );
        prop_assert_eq!(
            pool_log.matches(&pool_query).count(),
            1,
            "pool route must issue exactly one generated tenant query; log={}",
            pool_log
        );
        let begin_position = pool_log
            .find("sql: \"BEGIN\"")
            .expect("the transaction log must begin with BEGIN");
        let set_position = pool_log
            .find(&set_local)
            .expect("the generated SET LOCAL was counted in the transaction log");
        let query_position = pool_log
            .find(&pool_query)
            .expect("the generated pool query was counted in the transaction log");
        let commit_position = pool_log
            .find("sql: \"COMMIT\"")
            .expect("the transaction log must end with COMMIT");
        prop_assert!(
            begin_position < set_position
                && set_position < query_position
                && query_position < commit_position,
            "pool statement order must be BEGIN, SET LOCAL, tenant query, COMMIT; log={}",
            pool_log
        );
        prop_assert_eq!(
            pool_log.matches("Statement { sql:").count(),
            4,
            "pool transaction must contain no statement outside BEGIN, SET LOCAL, tenant query, COMMIT; log={}",
            pool_log
        );
        prop_assert!(
            !pool_log.contains("SET search_path"),
            "pool routing must never use session-scoped SET; log={}",
            pool_log
        );

        let silo_dsn = format!(
            "postgresql://routing-{}.invalid/tenant",
            case.silo_dsn_suffix
        );
        let silo_query = format!("SELECT silo_route_{}", case.silo_query_marker);
        let silo_catalog = catalog_with(stored_tenant(
            case.silo_tenant,
            tenant::TenantTier::EnterpriseSilo,
            Some(silo_dsn.clone()),
            "ignored_silo_schema".into(),
        ));
        let silo_registry = Registry::from_connections(empty_mock(), empty_mock());
        silo_registry.cache_silo_connection(&silo_dsn, mock_with_exec_results(1));
        let silo_txn = tenant_txn(&silo_registry, &silo_catalog, &context(case.silo_tenant))
            .await
            .map_err(|error| TestCaseError::fail(format!("silo routing failed: {error}")))?;
        silo_txn
            .execute_unprepared(&silo_query)
            .await
            .map_err(|error| TestCaseError::fail(format!("silo tenant query failed: {error}")))?;
        silo_txn
            .commit()
            .await
            .map_err(|error| TestCaseError::fail(format!("silo commit failed: {error}")))?;

        let (silo_transactions, silo_log) =
            silo_registry.take_cached_silo_transaction_log(&silo_dsn);
        prop_assert_eq!(
            silo_transactions,
            1,
            "silo route must BEGIN exactly one transaction; log={}",
            silo_log
        );
        prop_assert!(
            silo_log.contains(&silo_query),
            "silo query missing: {}",
            silo_log
        );
        prop_assert!(
            !silo_log.contains("search_path"),
            "silo tenant transactions must issue no search_path statement; log={}",
            silo_log
        );
        let (silo_pool_transactions, silo_pool_log) =
            silo_registry.into_tenant_pool_transaction_log();
        prop_assert_eq!(
            silo_pool_transactions,
            0,
            "a silo route must never touch the shared tenant pool; log={}",
            silo_pool_log
        );
        prop_assert_eq!(silo_pool_log, "[]", "a silo route emitted tenant-pool SQL");

        let unknown_catalog = catalog_without_tenant();
        let unknown_registry = Registry::from_connections(empty_mock(), empty_mock());
        let unknown_error = require_error(
            tenant_txn(
                &unknown_registry,
                &unknown_catalog,
                &context(case.unknown_tenant),
            )
            .await,
            "an unknown tenant unexpectedly opened a transaction",
        );
        prop_assert!(matches!(
            unknown_error,
            PersistenceError::TenantResolution(ref tenant_id)
                if tenant_id == &case.unknown_tenant.to_string()
        ));
        let (unknown_transactions, unknown_log) =
            unknown_registry.into_tenant_pool_transaction_log();
        prop_assert_eq!(
            unknown_transactions,
            0,
            "unknown tenant touched pool: {}",
            unknown_log
        );
        prop_assert_eq!(unknown_log, "[]", "unknown tenant emitted pool SQL");

        let empty_dsn_catalog = catalog_with(stored_tenant(
            case.empty_silo_tenant,
            tenant::TenantTier::EnterpriseSilo,
            case.emptyish_dsn,
            "ignored_silo_schema".into(),
        ));
        let empty_dsn_registry = Registry::from_connections(empty_mock(), empty_mock());
        let empty_dsn_error = require_error(
            tenant_txn(
                &empty_dsn_registry,
                &empty_dsn_catalog,
                &context(case.empty_silo_tenant),
            )
            .await,
            "an empty-ish silo DSN unexpectedly opened a transaction",
        );
        prop_assert!(matches!(
            empty_dsn_error,
            PersistenceError::SiloRouting(ref tenant_id)
                if tenant_id == &case.empty_silo_tenant.to_string()
        ));
        let (empty_dsn_transactions, empty_dsn_log) =
            empty_dsn_registry.into_tenant_pool_transaction_log();
        prop_assert_eq!(
            empty_dsn_transactions,
            0,
            "empty-ish silo DSN touched pool: {}",
            empty_dsn_log
        );
        prop_assert_eq!(empty_dsn_log, "[]", "empty-ish silo DSN emitted pool SQL");

        Ok(())
    }

    proptest! {
        #![proptest_config(ProptestConfig {
            cases: ROUTING_PROPERTY_CASES,
            max_shrink_iters: 4_096,
            rng_algorithm: RngAlgorithm::ChaCha,
            rng_seed: RngSeed::Fixed(ROUTING_PROPERTY_SEED),
            .. ProptestConfig::default()
        })]

        /// Feature: unified-rust-backend, Property: resolution ordering and
        /// routing failures fail closed before any tenant-pool statement.
        ///
        /// Every generated case covers all four routes: a startup-pool tenant,
        /// an enterprise silo, an unknown tenant, and an enterprise tenant with
        /// a generated null/empty/whitespace-only DSN. The mock transaction log
        /// makes BEGIN boundaries and statement order observable without a
        /// PostgreSQL dependency; P1/P2 separately exercise the same code over
        /// a real, single-connection PostgreSQL pool.
        ///
        /// **Validates: Requirements 3.3, 3.4, 3.5, 3.6**
        #[test]
        fn resolution_ordering_and_routing_failures(case in routing_cases()) {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("the deterministic routing property runtime should build");
            runtime.block_on(assert_routing_case(case))?;
        }
    }
}

#[cfg(test)]
mod pooled_connection_property_tests {
    use std::{collections::BTreeSet, env};

    use proptest::{
        collection::{btree_set, vec},
        prelude::*,
        string::string_regex,
        test_runner::{Config, RngAlgorithm, RngSeed, TestRunner},
    };
    use sea_orm::{
        ConnectionTrait, DbErr, EntityTrait, QueryOrder, RuntimeErr, SqlxPostgresConnector,
        Statement,
    };
    use sqlx::{Executor, PgPool, postgres::PgPoolOptions};
    use testcontainers::{
        ContainerAsync, GenericImage, ImageExt,
        core::{IntoContainerPort, WaitFor},
        runners::AsyncRunner,
    };
    use tokio::runtime::Runtime;

    use super::*;
    use crate::entities::chart_of_account;

    const PROPERTY_CASES: u32 = 128;
    const PROPERTY_SEED: u64 = 0x4c45_4447_4550_5031;
    const SEARCH_PATH_PROPERTY_SEED: u64 = 0x4c45_4447_4550_5032;
    const TEST_DATABASE_URL_ENV: &str = "FINOPS_DB_P1_TEST_URL";
    const POSTGRES_PORT: u16 = 5432;
    const SEARCH_PATH_SCHEMA: &str = "tenant_p2_search_path";
    const TENANT_TABLES: [&str; 12] = [
        "events",
        "chart_of_accounts",
        "projected_ledger_entries",
        "bridge_messages",
        "tenant_documents",
        "ai_suggestions",
        "ai_reconciliation_proposals",
        "ai_chat_sessions",
        "ai_chat_turns",
        "ai_automation_definitions",
        "ai_automation_runs",
        "ai_action_audit",
    ];

    #[derive(Clone, Copy, Debug)]
    enum TransactionEnding {
        Commit,
        Rollback,
        Drop,
    }

    #[derive(Clone, Debug)]
    struct SearchPathStep {
        ending: TransactionEnding,
        tenant_table: usize,
    }

    #[derive(Clone, Debug)]
    struct IsolationCase {
        suffix: String,
        tenant_a_rows: BTreeSet<u16>,
        tenant_b_rows: BTreeSet<u16>,
        changed_user: String,
        changed_schema: String,
        changed_scopes: Vec<String>,
    }

    struct PostgresHarness {
        url: String,
        _container: Option<ContainerAsync<GenericImage>>,
    }

    struct PropertyDatabase {
        admin: PgPool,
        registry: Registry,
    }

    fn search_path_sequences() -> impl Strategy<Value = Vec<SearchPathStep>> {
        vec(
            (0_u8..3, 0_usize..TENANT_TABLES.len()).prop_map(|(ending, tenant_table)| {
                let ending = match ending {
                    0 => TransactionEnding::Commit,
                    1 => TransactionEnding::Rollback,
                    2 => TransactionEnding::Drop,
                    _ => unreachable!("the generated ending is in 0..3"),
                };
                SearchPathStep {
                    ending,
                    tenant_table,
                }
            }),
            1..=8,
        )
    }

    fn isolation_cases() -> impl Strategy<Value = IsolationCase> {
        (
            string_regex("[a-z][a-z0-9_]{0,16}").expect("safe schema suffix regex"),
            btree_set(0_u16..10_000, 0..12),
            btree_set(0_u16..10_000, 0..12),
            string_regex("[ -~]{0,32}").expect("user perturbation regex"),
            string_regex("[ -~]{0,48}").expect("schema perturbation regex"),
            vec(string_regex("[a-z:]{0,16}").expect("scope regex"), 0..6),
        )
            .prop_map(
                |(
                    suffix,
                    tenant_a_rows,
                    tenant_b_rows,
                    changed_user,
                    changed_schema,
                    changed_scopes,
                )| IsolationCase {
                    suffix,
                    tenant_a_rows,
                    tenant_b_rows,
                    changed_user,
                    changed_schema,
                    changed_scopes,
                },
            )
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

        /// Drops the harness from inside `runtime`, because the testcontainers
        /// container teardown runs asynchronously in `Drop` and panics with
        /// "there is no reactor running" when the value is dropped outside a
        /// live Tokio runtime context.
        fn shutdown(self, runtime: &Runtime) {
            runtime.block_on(async move {
                drop(self);
            });
        }
    }

    impl PropertyDatabase {
        async fn connect(url: &str) -> Result<Self, String> {
            let admin = PgPoolOptions::new()
                .max_connections(2)
                .connect(url)
                .await
                .map_err(|error| format!("could not connect property-test admin pool: {error}"))?;
            admin
                .execute("CREATE SCHEMA IF NOT EXISTS global_catalog")
                .await
                .map_err(|error| format!("could not create global_catalog schema: {error}"))?;
            admin
                .execute(
                    "CREATE TABLE IF NOT EXISTS global_catalog.tenants (\
                        id uuid PRIMARY KEY, name text NOT NULL, tier text NOT NULL, \
                        db_connection_string text NULL, target_schema_name varchar(63) NOT NULL, \
                        region varchar(31) NOT NULL, created_at timestamptz NOT NULL DEFAULT now()\
                    )",
                )
                .await
                .map_err(|error| format!("could not create routing table: {error}"))?;

            let catalog_pool = PgPoolOptions::new()
                .max_connections(1)
                .connect(url)
                .await
                .map_err(|error| format!("could not connect catalog pool: {error}"))?;
            let tenant_pool = PgPoolOptions::new()
                .max_connections(1)
                .after_connect(|connection, _metadata| {
                    Box::pin(async move {
                        connection.execute("SET search_path TO ''").await?;
                        Ok(())
                    })
                })
                .connect(url)
                .await
                .map_err(|error| {
                    format!("could not connect single-connection tenant pool: {error}")
                })?;
            let catalog = SqlxPostgresConnector::from_sqlx_postgres_pool(catalog_pool);
            let tenant = SqlxPostgresConnector::from_sqlx_postgres_pool(tenant_pool.clone());

            Ok(Self {
                admin,
                registry: Registry::from_connections(catalog, tenant),
            })
        }
    }

    fn tenant_uuid(suffix: &str, discriminator: u8) -> Uuid {
        let mut bytes = [0_u8; 16];
        bytes[0] = discriminator;
        for (index, byte) in suffix.bytes().enumerate() {
            let slot = 1 + index % 15;
            bytes[slot] = bytes[slot].wrapping_mul(31).wrapping_add(byte);
        }
        Uuid::from_bytes(bytes)
    }

    fn context_for(tenant_id: Uuid) -> TenantContext {
        TenantContext {
            user_id: "baseline-user".into(),
            tenant_id: tenant_id.to_string(),
            schema_name: "client_schema_must_be_ignored".into(),
            scopes: vec!["baseline:scope".into()],
        }
    }

    fn account_numbers(rows: &BTreeSet<u16>) -> BTreeSet<String> {
        rows.iter()
            .map(|value| format!("acct-{value:04}"))
            .collect()
    }

    async fn execute_admin(database: &PropertyDatabase, sql: String) -> Result<(), TestCaseError> {
        database
            .admin
            .execute(sql.as_str())
            .await
            .map_err(|error| {
                TestCaseError::fail(format!("admin SQL failed: {error}; sql={sql}"))
            })?;
        Ok(())
    }

    async fn prepare_case(
        database: &PropertyDatabase,
        case: &IsolationCase,
    ) -> Result<(Uuid, Uuid, String, String), TestCaseError> {
        let schema_a = format!("tenant_a_{}", case.suffix);
        let schema_b = format!("tenant_b_{}", case.suffix);
        let tenant_a = tenant_uuid(&case.suffix, 0xa1);
        let tenant_b = tenant_uuid(&case.suffix, 0xb2);

        for schema in [&schema_a, &schema_b] {
            assert_safe_schema_name(schema).map_err(|error| {
                TestCaseError::fail(format!("generated unsafe schema {schema:?}: {error}"))
            })?;
            execute_admin(database, format!("DROP SCHEMA IF EXISTS {schema} CASCADE")).await?;
            execute_admin(database, format!("CREATE SCHEMA {schema}")).await?;
            execute_admin(
                database,
                format!(
                    "CREATE TABLE {schema}.chart_of_accounts (\
                        id uuid PRIMARY KEY, account_number varchar(31) UNIQUE NOT NULL, \
                        account_name varchar(127) NOT NULL, account_type varchar(63) NOT NULL, \
                        current_balance numeric(28,4) NOT NULL, is_active boolean NOT NULL\
                    )"
                ),
            )
            .await?;
        }

        sqlx::query("DELETE FROM global_catalog.tenants WHERE id = $1::uuid OR id = $2::uuid")
            .bind(tenant_a.to_string())
            .bind(tenant_b.to_string())
            .execute(&database.admin)
            .await
            .map_err(|error| TestCaseError::fail(format!("catalog cleanup failed: {error}")))?;
        for (tenant_id, schema) in [(tenant_a, &schema_a), (tenant_b, &schema_b)] {
            sqlx::query(
                "INSERT INTO global_catalog.tenants \
                 (id, name, tier, db_connection_string, target_schema_name, region) \
                 VALUES ($1::uuid, $2, 'STARTUP_POOL', NULL, $3, 'test')",
            )
            .bind(tenant_id.to_string())
            .bind(format!("property tenant {tenant_id}"))
            .bind(schema)
            .execute(&database.admin)
            .await
            .map_err(|error| TestCaseError::fail(format!("catalog seed failed: {error}")))?;
        }

        for (tenant_id, schema, rows) in [
            (tenant_a, &schema_a, &case.tenant_a_rows),
            (tenant_b, &schema_b, &case.tenant_b_rows),
        ] {
            for value in rows {
                let row_id =
                    Uuid::from_u128(tenant_id.as_u128().wrapping_add(u128::from(*value) + 1));
                sqlx::query(&format!(
                    "INSERT INTO {schema}.chart_of_accounts \
                     (id, account_number, account_name, account_type, current_balance, is_active) \
                     VALUES ($1::uuid, $2, $3, 'ASSET', 0.0000, true)"
                ))
                .bind(row_id.to_string())
                .bind(format!("acct-{value:04}"))
                .bind(format!("generated account {value}"))
                .execute(&database.admin)
                .await
                .map_err(|error| TestCaseError::fail(format!("tenant row seed failed: {error}")))?;
            }
        }

        Ok((tenant_a, tenant_b, schema_a, schema_b))
    }

    async fn read_rows_and_backend(
        transaction: &DatabaseTransaction,
    ) -> Result<(BTreeSet<String>, i32), TestCaseError> {
        let rows = chart_of_account::Entity::find()
            .order_by_asc(chart_of_account::Column::AccountNumber)
            .all(transaction)
            .await
            .map_err(|error| TestCaseError::fail(format!("tenant entity read failed: {error}")))?;
        let backend = transaction
            .query_one(Statement::from_string(
                sea_orm::DatabaseBackend::Postgres,
                "SELECT pg_backend_pid() AS pid",
            ))
            .await
            .map_err(|error| TestCaseError::fail(format!("backend pid query failed: {error}")))?
            .ok_or_else(|| TestCaseError::fail("backend pid query returned no row"))?;
        let pid: i32 = backend
            .try_get("", "pid")
            .map_err(|error| TestCaseError::fail(format!("backend pid decode failed: {error}")))?;
        Ok((
            rows.into_iter().map(|row| row.account_number).collect(),
            pid,
        ))
    }

    async fn assert_pool_search_path_empty(
        database: &PropertyDatabase,
    ) -> Result<(), TestCaseError> {
        let row = database
            .registry
            .tenant_pool
            .query_one(Statement::from_string(
                sea_orm::DatabaseBackend::Postgres,
                "SHOW search_path",
            ))
            .await
            .map_err(|error| TestCaseError::fail(format!("SHOW search_path failed: {error}")))?
            .ok_or_else(|| TestCaseError::fail("SHOW search_path returned no row"))?;
        let search_path: String = row
            .try_get("", "search_path")
            .map_err(|error| TestCaseError::fail(format!("search_path decode failed: {error}")))?;
        prop_assert_eq!(search_path, "\"\"", "pooled session search_path leaked");
        Ok(())
    }

    async fn prepare_search_path_property(
        database: &PropertyDatabase,
    ) -> Result<(Uuid, TenantContext), String> {
        assert_safe_schema_name(SEARCH_PATH_SCHEMA)
            .map_err(|error| format!("P2 schema should be safe: {error}"))?;
        database
            .admin
            .execute(format!("DROP SCHEMA IF EXISTS {SEARCH_PATH_SCHEMA} CASCADE").as_str())
            .await
            .map_err(|error| format!("could not reset P2 schema: {error}"))?;
        database
            .admin
            .execute(format!("CREATE SCHEMA {SEARCH_PATH_SCHEMA}").as_str())
            .await
            .map_err(|error| format!("could not create P2 schema: {error}"))?;

        for table in TENANT_TABLES {
            database
                .admin
                .execute(
                    format!("CREATE TABLE {SEARCH_PATH_SCHEMA}.{table} (marker integer NOT NULL)")
                        .as_str(),
                )
                .await
                .map_err(|error| format!("could not create P2 tenant table {table}: {error}"))?;
            database
                .admin
                .execute(
                    format!("INSERT INTO {SEARCH_PATH_SCHEMA}.{table} (marker) VALUES (7)")
                        .as_str(),
                )
                .await
                .map_err(|error| format!("could not seed P2 tenant table {table}: {error}"))?;
        }

        let tenant_id = tenant_uuid(SEARCH_PATH_SCHEMA, 0xd4);
        sqlx::query("DELETE FROM global_catalog.tenants WHERE id = $1::uuid")
            .bind(tenant_id.to_string())
            .execute(&database.admin)
            .await
            .map_err(|error| format!("could not clean the P2 catalog row: {error}"))?;
        sqlx::query(
            "INSERT INTO global_catalog.tenants \
             (id, name, tier, db_connection_string, target_schema_name, region) \
             VALUES ($1::uuid, 'search path property tenant', 'STARTUP_POOL', NULL, $2, 'test')",
        )
        .bind(tenant_id.to_string())
        .bind(SEARCH_PATH_SCHEMA)
        .execute(&database.admin)
        .await
        .map_err(|error| format!("could not seed the P2 catalog row: {error}"))?;

        Ok((tenant_id, context_for(tenant_id)))
    }

    fn postgres_error_code(error: &DbErr) -> Option<String> {
        match error {
            DbErr::Query(RuntimeErr::SqlxError(sqlx::Error::Database(database_error)))
            | DbErr::Exec(RuntimeErr::SqlxError(sqlx::Error::Database(database_error))) => {
                database_error.code().map(|code| code.into_owned())
            }
            _ => None,
        }
    }

    async fn assert_unqualified_table_fails_closed(
        database: &PropertyDatabase,
        table: &str,
    ) -> Result<(), TestCaseError> {
        let error = database
            .registry
            .tenant_pool
            .query_one(Statement::from_string(
                sea_orm::DatabaseBackend::Postgres,
                format!("SELECT marker FROM {table}"),
            ))
            .await
            .expect_err("an unqualified tenant table must not resolve on the bare pool");
        let error_code = postgres_error_code(&error);
        prop_assert_eq!(
            error_code.as_deref(),
            Some("42P01"),
            "bare tenant query did not fail with PostgreSQL undefined_relation; table={}; error={}",
            table,
            error
        );
        Ok(())
    }

    async fn assert_qualified_catalog_resolves(
        database: &PropertyDatabase,
        tenant_id: Uuid,
    ) -> Result<(), TestCaseError> {
        let stored = tenant::Entity::find_by_id(tenant_id)
            .one(database.registry.tenant_pool.as_ref())
            .await
            .map_err(|error| {
                TestCaseError::fail(format!(
                    "qualified global_catalog tenant query failed under empty search_path: {error}"
                ))
            })?
            .ok_or_else(|| {
                TestCaseError::fail(
                    "qualified global_catalog tenant query returned no seeded row under empty search_path",
                )
            })?;
        prop_assert_eq!(stored.id, tenant_id);
        prop_assert_eq!(stored.target_schema_name, SEARCH_PATH_SCHEMA);
        Ok(())
    }

    async fn run_search_path_case(
        database: &PropertyDatabase,
        tenant_id: Uuid,
        context: &TenantContext,
        sequence: Vec<SearchPathStep>,
    ) -> Result<(), TestCaseError> {
        for (step_index, step) in sequence.into_iter().enumerate() {
            let table = TENANT_TABLES[step.tenant_table];
            let transaction = tenant_txn(
                &database.registry,
                &database.registry.global_catalog,
                context,
            )
            .await
            .map_err(|error| {
                TestCaseError::fail(format!(
                    "P2 tenant transaction failed at step {step_index}: {error}"
                ))
            })?;
            let row = transaction
                .query_one(Statement::from_string(
                    sea_orm::DatabaseBackend::Postgres,
                    format!("SELECT marker FROM {table}"),
                ))
                .await
                .map_err(|error| {
                    TestCaseError::fail(format!(
                        "SET LOCAL did not resolve {table} at step {step_index}: {error}"
                    ))
                })?
                .ok_or_else(|| {
                    TestCaseError::fail(format!(
                        "scoped tenant query returned no marker at step {step_index}; table={table}"
                    ))
                })?;
            let marker: i32 = row.try_get("", "marker").map_err(|error| {
                TestCaseError::fail(format!(
                    "could not decode tenant marker at step {step_index}: {error}"
                ))
            })?;
            prop_assert_eq!(marker, 7);

            match step.ending {
                TransactionEnding::Commit => transaction.commit().await,
                TransactionEnding::Rollback => transaction.rollback().await,
                TransactionEnding::Drop => {
                    drop(transaction);
                    tokio::task::yield_now().await;
                    Ok(())
                }
            }
            .map_err(|error| {
                TestCaseError::fail(format!(
                    "could not end P2 transaction at step {step_index}: {error}"
                ))
            })?;

            assert_pool_search_path_empty(database).await?;
            assert_unqualified_table_fails_closed(database, table).await?;
            assert_qualified_catalog_resolves(database, tenant_id).await?;
        }
        Ok(())
    }

    async fn run_isolation_case(
        database: &PropertyDatabase,
        case: IsolationCase,
    ) -> Result<(), TestCaseError> {
        let (tenant_a, tenant_b, schema_a, schema_b) = prepare_case(database, &case).await?;
        let expected_a = account_numbers(&case.tenant_a_rows);
        let expected_b = account_numbers(&case.tenant_b_rows);
        let context_a = context_for(tenant_a);
        let context_b = context_for(tenant_b);

        let mut perturbed_a = context_a.clone();
        perturbed_a.user_id = case.changed_user.clone();
        perturbed_a.schema_name = case.changed_schema.clone();
        perturbed_a.scopes = case.changed_scopes.clone();
        let baseline_target = resolve_target(
            &database.registry,
            &database.registry.global_catalog,
            &context_a,
        )
        .await
        .map_err(|error| TestCaseError::fail(format!("baseline routing failed: {error}")))?;
        let perturbed_target = resolve_target(
            &database.registry,
            &database.registry.global_catalog,
            &perturbed_a,
        )
        .await
        .map_err(|error| TestCaseError::fail(format!("perturbed routing failed: {error}")))?;
        prop_assert_eq!(baseline_target.schema_name(), Some(schema_a.as_str()));
        prop_assert_eq!(
            perturbed_target.schema_name(),
            baseline_target.schema_name()
        );

        // Commit A, then force the same physical pool connection to serve B.
        let transaction = tenant_txn(
            &database.registry,
            &database.registry.global_catalog,
            &perturbed_a,
        )
        .await
        .map_err(|error| {
            TestCaseError::fail(format!("tenant A commit transaction failed: {error}"))
        })?;
        let (rows, backend_pid) = read_rows_and_backend(&transaction).await?;
        prop_assert_eq!(
            rows,
            expected_a.clone(),
            "tenant A commit read crossed schemas"
        );
        transaction
            .commit()
            .await
            .map_err(|error| TestCaseError::fail(error.to_string()))?;
        assert_pool_search_path_empty(database).await?;

        let transaction = tenant_txn(
            &database.registry,
            &database.registry.global_catalog,
            &context_b,
        )
        .await
        .map_err(|error| {
            TestCaseError::fail(format!("tenant B rollback transaction failed: {error}"))
        })?;
        let (rows, reused_pid) = read_rows_and_backend(&transaction).await?;
        prop_assert_eq!(
            reused_pid,
            backend_pid,
            "pool size one did not reuse its backend"
        );
        prop_assert_eq!(
            rows,
            expected_b.clone(),
            "tenant B rollback read crossed schemas"
        );
        transaction
            .rollback()
            .await
            .map_err(|error| TestCaseError::fail(error.to_string()))?;
        assert_pool_search_path_empty(database).await?;

        // A statement error aborts A's transaction; dropping it must still return
        // a clean connection that B can immediately and exclusively reuse.
        let transaction = tenant_txn(
            &database.registry,
            &database.registry.global_catalog,
            &context_a,
        )
        .await
        .map_err(|error| {
            TestCaseError::fail(format!("tenant A error transaction failed: {error}"))
        })?;
        let (rows, reused_pid) = read_rows_and_backend(&transaction).await?;
        prop_assert_eq!(reused_pid, backend_pid);
        prop_assert_eq!(rows, expected_a.clone());
        let statement_error = transaction
            .execute_unprepared("SELECT * FROM p1_relation_that_does_not_exist")
            .await
            .expect_err("the generated transaction error must abort the transaction");
        prop_assert!(statement_error.to_string().contains("does not exist"));
        drop(transaction);
        tokio::task::yield_now().await;
        assert_pool_search_path_empty(database).await?;

        let transaction = tenant_txn(
            &database.registry,
            &database.registry.global_catalog,
            &context_b,
        )
        .await
        .map_err(|error| {
            TestCaseError::fail(format!("tenant B dropped transaction failed: {error}"))
        })?;
        let (rows, reused_pid) = read_rows_and_backend(&transaction).await?;
        prop_assert_eq!(reused_pid, backend_pid);
        prop_assert_eq!(
            rows,
            expected_b.clone(),
            "tenant B read after error crossed schemas"
        );
        drop(transaction);
        tokio::task::yield_now().await;
        assert_pool_search_path_empty(database).await?;

        // Dropping A's physical schema after its transaction has ended must not
        // alter the next reused connection's resolution of B's unqualified entity.
        execute_admin(database, format!("DROP SCHEMA {schema_a} CASCADE")).await?;
        let transaction = tenant_txn(
            &database.registry,
            &database.registry.global_catalog,
            &context_b,
        )
        .await
        .map_err(|error| {
            TestCaseError::fail(format!(
                "tenant B post-schema-drop transaction failed: {error}"
            ))
        })?;
        let (rows, reused_pid) = read_rows_and_backend(&transaction).await?;
        prop_assert_eq!(reused_pid, backend_pid);
        prop_assert_eq!(
            rows,
            expected_b,
            "tenant B read after tenant A schema drop crossed schemas"
        );
        transaction
            .commit()
            .await
            .map_err(|error| TestCaseError::fail(error.to_string()))?;
        assert_pool_search_path_empty(database).await?;

        // An unsafe stored identifier fails before BEGIN/interpolation. The pool
        // remains empty and reusable, and no injected schema fragment executes.
        let unsafe_tenant = tenant_uuid(&case.suffix, 0xc3);
        let unsafe_schema = format!("unsafe_{};select_1", case.suffix);
        sqlx::query("DELETE FROM global_catalog.tenants WHERE id = $1::uuid")
            .bind(unsafe_tenant.to_string())
            .execute(&database.admin)
            .await
            .map_err(|error| {
                TestCaseError::fail(format!("unsafe route cleanup failed: {error}"))
            })?;
        sqlx::query(
            "INSERT INTO global_catalog.tenants \
             (id, name, tier, db_connection_string, target_schema_name, region) \
             VALUES ($1::uuid, 'unsafe property tenant', 'STARTUP_POOL', NULL, $2, 'test')",
        )
        .bind(unsafe_tenant.to_string())
        .bind(&unsafe_schema)
        .execute(&database.admin)
        .await
        .map_err(|error| TestCaseError::fail(format!("unsafe route seed failed: {error}")))?;
        let error = tenant_txn(
            &database.registry,
            &database.registry.global_catalog,
            &context_for(unsafe_tenant),
        )
        .await
        .expect_err("unsafe stored schema must fail closed");
        prop_assert!(matches!(
            error,
            PersistenceError::UnsafeSchemaName(ref rejected) if rejected == &unsafe_schema
        ));
        assert_pool_search_path_empty(database).await?;

        execute_admin(
            database,
            format!("DROP SCHEMA IF EXISTS {schema_b} CASCADE"),
        )
        .await?;
        sqlx::query(
            "DELETE FROM global_catalog.tenants WHERE id = $1::uuid OR id = $2::uuid OR id = $3::uuid",
        )
        .bind(tenant_a.to_string())
        .bind(tenant_b.to_string())
        .bind(unsafe_tenant.to_string())
        .execute(&database.admin)
        .await
        .map_err(|error| TestCaseError::fail(format!("final catalog cleanup failed: {error}")))?;
        Ok(())
    }

    /// Feature: unified-rust-backend, Property P1: tenant isolation across
    /// deterministic single-connection PostgreSQL pool reuse.
    ///
    /// The fixed-seed generated schemas and row sets alternate on one physical
    /// backend across commit, rollback, statement-error rollback-on-drop,
    /// ordinary rollback-on-drop, and schema drop. Proptest shrinks both tenant
    /// row sets and all non-authoritative context perturbations and reports the
    /// retained counterexample with the fixed seed.
    ///
    /// **Validates: Requirements 3.2, 3.12, 3.15, 3.16**
    #[test]
    fn tenant_isolation_across_pooled_connection_reuse() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("property runtime should build");
        let harness = match runtime.block_on(PostgresHarness::start()) {
            Ok(harness) => harness,
            Err(error) => {
                eprintln!(
                    "P1 PostgreSQL property skipped because neither {TEST_DATABASE_URL_ENV} nor a usable testcontainers runtime is available: {error}"
                );
                return;
            }
        };
        let database = runtime
            .block_on(PropertyDatabase::connect(&harness.url))
            .unwrap_or_else(|error| panic!("P1 PostgreSQL property setup failed: {error}"));
        let mut runner = TestRunner::new(Config {
            cases: PROPERTY_CASES,
            max_shrink_iters: 4_096,
            rng_algorithm: RngAlgorithm::ChaCha,
            rng_seed: RngSeed::Fixed(PROPERTY_SEED),
            failure_persistence: Some(Box::new(
                proptest::test_runner::FileFailurePersistence::SourceParallel(
                    "proptest-regressions",
                ),
            )),
            ..Config::default()
        });

        runner
            .run(&isolation_cases(), |case| {
                runtime.block_on(run_isolation_case(&database, case))
            })
            .unwrap_or_else(|error| {
                panic!(
                    "Property P1 failed; fixed seed=0x{PROPERTY_SEED:016x}; shrunk counterexample: {error}"
                )
            });
        runtime.block_on(database.registry.close_all());
        harness.shutdown(&runtime);
    }

    /// Feature: unified-rust-backend, Property P2: `search_path` never leaks
    /// after commit, rollback, or rollback-on-drop on a reused PostgreSQL pool.
    ///
    /// Each fixed-seed generated sequence scopes reads across every tenant-table
    /// name, chooses one of all three transaction endings per step, and then
    /// verifies the single physical pooled session has an empty search path.
    /// The same bare session must reject the selected unqualified tenant table
    /// with SQLSTATE 42P01 while its schema-qualified Global Catalog entity
    /// continues to return the seeded routing row.
    ///
    /// **Validates: Requirements 3.7, 3.8, 3.10, 3.11, 3.18**
    #[test]
    fn search_path_never_leaks_from_tenant_transactions() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("property runtime should build");
        let harness = match runtime.block_on(PostgresHarness::start()) {
            Ok(harness) => harness,
            Err(error) => {
                eprintln!(
                    "P2 PostgreSQL property skipped because neither {TEST_DATABASE_URL_ENV} nor a usable testcontainers runtime is available: {error}"
                );
                return;
            }
        };
        let database = runtime
            .block_on(PropertyDatabase::connect(&harness.url))
            .unwrap_or_else(|error| panic!("P2 PostgreSQL property setup failed: {error}"));
        let (tenant_id, context) = runtime
            .block_on(prepare_search_path_property(&database))
            .unwrap_or_else(|error| panic!("P2 PostgreSQL fixture setup failed: {error}"));
        let mut runner = TestRunner::new(Config {
            cases: PROPERTY_CASES,
            max_shrink_iters: 4_096,
            rng_algorithm: RngAlgorithm::ChaCha,
            rng_seed: RngSeed::Fixed(SEARCH_PATH_PROPERTY_SEED),
            failure_persistence: Some(Box::new(
                proptest::test_runner::FileFailurePersistence::SourceParallel(
                    "proptest-regressions",
                ),
            )),
            ..Config::default()
        });

        runner
            .run(&search_path_sequences(), |sequence| {
                runtime.block_on(run_search_path_case(
                    &database,
                    tenant_id,
                    &context,
                    sequence,
                ))
            })
            .unwrap_or_else(|error| {
                panic!(
                    "Property P2 failed; fixed seed=0x{SEARCH_PATH_PROPERTY_SEED:016x}; shrunk counterexample: {error}"
                )
            });
        runtime.block_on(database.registry.close_all());
        harness.shutdown(&runtime);
    }
}
