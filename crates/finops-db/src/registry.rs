//! Database connection ownership and lazy enterprise-silo routing.

use std::{future::Future, sync::Arc};

use dashmap::DashMap;
use sea_orm::{DatabaseConnection, RuntimeErr, SqlxPostgresConnector};
use sqlx::{Executor, PgPool, postgres::PgPoolOptions};
use tokio::sync::Mutex;

use crate::{DbSettings, PersistenceError, config::load_registry_settings};

const TENANT_POOL_AFTER_CONNECT_SQL: &str = "SET search_path TO ''";
const SILO_AFTER_CONNECT_SQL: &str = "SET search_path TO public";

struct ManagedConnection {
    database: DatabaseConnection,
    pool: Option<PgPool>,
}

/// Owns the two shared connections and memoized enterprise-silo connections.
pub struct Registry {
    pub global_catalog: Arc<DatabaseConnection>,
    pub tenant_pool: Arc<DatabaseConnection>,
    silos: DashMap<String, Arc<DatabaseConnection>>,
    // Keep SQLx handles so `close_all(&self)` can explicitly close pools even
    // though callers may still hold an Arc to the SeaORM facade.
    global_catalog_pool: Option<PgPool>,
    tenant_pool_handle: Option<PgPool>,
    silo_pools: DashMap<String, PgPool>,
    // One initialization lock per DSN prevents concurrent first requests from
    // opening duplicate pools. It deliberately has the same lifetime as the
    // memoized DSN and is cleared during shutdown.
    silo_initializers: DashMap<String, Arc<Mutex<()>>>,
}

impl Registry {
    fn new(global_catalog: ManagedConnection, tenant_pool: ManagedConnection) -> Self {
        Self {
            global_catalog: Arc::new(global_catalog.database),
            tenant_pool: Arc::new(tenant_pool.database),
            silos: DashMap::new(),
            global_catalog_pool: global_catalog.pool,
            tenant_pool_handle: tenant_pool.pool,
            silo_pools: DashMap::new(),
            silo_initializers: DashMap::new(),
        }
    }

    /// Build a registry around already-opened connections.
    ///
    /// Kept crate-private so focused persistence tests can exercise routing
    /// without opening network connections; production construction remains
    /// [`build_registry`].
    #[cfg(test)]
    pub(crate) fn from_connections(
        global_catalog: DatabaseConnection,
        tenant_pool: DatabaseConnection,
    ) -> Self {
        Self::new(
            ManagedConnection {
                database: global_catalog,
                pool: None,
            },
            ManagedConnection {
                database: tenant_pool,
                pool: None,
            },
        )
    }

    #[cfg(test)]
    pub(crate) fn cache_silo_connection(
        &self,
        dsn: impl Into<String>,
        connection: DatabaseConnection,
    ) {
        self.silos.insert(dsn.into(), Arc::new(connection));
    }

    /// Drain the Global Catalog connection's log, so provisioning tests can
    /// assert what did — and did not — reach the catalog.
    #[cfg(test)]
    pub(crate) fn into_global_catalog_transaction_log(self) -> (usize, String) {
        let connection = match Arc::try_unwrap(self.global_catalog) {
            Ok(connection) => connection,
            Err(_) => panic!("global catalog still has outstanding handles"),
        };
        let log = connection.into_transaction_log();
        (log.len(), format!("{log:?}"))
    }

    #[cfg(test)]
    pub(crate) fn into_tenant_pool_transaction_log(self) -> (usize, String) {
        let connection = match Arc::try_unwrap(self.tenant_pool) {
            Ok(connection) => connection,
            Err(_) => panic!("tenant pool still has outstanding handles"),
        };
        let log = connection.into_transaction_log();
        (log.len(), format!("{log:?}"))
    }

    /// Remove the memoized silo connection for `dsn` and drain its log.
    ///
    /// Takes `&self` rather than `self` so a single test registry can be
    /// interrogated about both a silo route and the shared tenant pool — a
    /// silo request must leave the pool statement-free, which is only
    /// observable if both logs are readable from one registry.
    #[cfg(test)]
    pub(crate) fn take_cached_silo_transaction_log(&self, dsn: &str) -> (usize, String) {
        let (_, connection) = self
            .silos
            .remove(dsn)
            .expect("expected a cached silo connection");
        let connection = match Arc::try_unwrap(connection) {
            Ok(connection) => connection,
            Err(_) => panic!("silo still has outstanding handles"),
        };
        let log = connection.into_transaction_log();
        (log.len(), format!("{log:?}"))
    }

    /// Return the single lazily-created connection associated with `dsn`.
    pub async fn silo(&self, dsn: &str) -> Result<Arc<DatabaseConnection>, PersistenceError> {
        self.silo_with(dsn, |dsn| {
            let dsn = dsn.to_owned();
            async move { connect_silo_url(&dsn).await }
        })
        .await
    }

    async fn silo_with<F, Fut>(
        &self,
        dsn: &str,
        connect: F,
    ) -> Result<Arc<DatabaseConnection>, PersistenceError>
    where
        F: FnOnce(&str) -> Fut,
        Fut: Future<Output = Result<ManagedConnection, PersistenceError>>,
    {
        if let Some(existing) = self.silos.get(dsn) {
            return Ok(Arc::clone(existing.value()));
        }

        let initializer = Arc::clone(
            self.silo_initializers
                .entry(dsn.to_owned())
                .or_insert_with(|| Arc::new(Mutex::new(())))
                .value(),
        );
        let _guard = initializer.lock().await;

        // Another request may have populated the map while this request waited.
        if let Some(existing) = self.silos.get(dsn) {
            return Ok(Arc::clone(existing.value()));
        }

        let managed = connect(dsn).await?;
        if let Some(pool) = managed.pool {
            self.silo_pools.insert(dsn.to_owned(), pool);
        }
        let connection = Arc::new(managed.database);
        self.silos.insert(dsn.to_owned(), Arc::clone(&connection));
        Ok(connection)
    }

    /// Close all pools owned by the registry and discard memoized silos.
    pub async fn close_all(&self) {
        let silo_pools: Vec<_> = self
            .silo_pools
            .iter()
            .map(|entry| entry.value().clone())
            .collect();
        for pool in silo_pools {
            pool.close().await;
        }
        if let Some(pool) = &self.tenant_pool_handle {
            pool.close().await;
        }
        if let Some(pool) = &self.global_catalog_pool {
            pool.close().await;
        }

        self.silos.clear();
        self.silo_pools.clear();
        self.silo_initializers.clear();
    }
}

/// Validate both configured targets, then open their connections.
pub async fn build_registry() -> Result<Registry, PersistenceError> {
    // No I/O occurs until both targets have successfully validated. Passing the
    // validation result across the connection boundary makes that ordering
    // explicit and directly testable.
    build_registry_with(
        load_registry_settings(),
        |settings, empty_search_path| async move { connect(&settings, empty_search_path).await },
    )
    .await
}

async fn build_registry_with<C, Fut>(
    settings: Result<(DbSettings, DbSettings), PersistenceError>,
    mut connector: C,
) -> Result<Registry, PersistenceError>
where
    C: FnMut(DbSettings, bool) -> Fut,
    Fut: Future<Output = Result<ManagedConnection, PersistenceError>>,
{
    let (global_settings, tenant_settings) = settings?;
    let global_catalog = connector(global_settings, false).await?;
    let tenant_pool = connector(tenant_settings, true).await?;
    Ok(Registry::new(global_catalog, tenant_pool))
}

async fn connect(
    settings: &DbSettings,
    empty_search_path: bool,
) -> Result<ManagedConnection, PersistenceError> {
    connect_url(&settings.connection_url()?, empty_search_path).await
}

async fn connect_url(
    url: &str,
    empty_search_path: bool,
) -> Result<ManagedConnection, PersistenceError> {
    connect_url_with_session_setup(
        url,
        empty_search_path.then_some(TENANT_POOL_AFTER_CONNECT_SQL),
    )
    .await
}

async fn connect_silo_url(url: &str) -> Result<ManagedConnection, PersistenceError> {
    connect_url_with_session_setup(url, Some(SILO_AFTER_CONNECT_SQL)).await
}

async fn connect_url_with_session_setup(
    url: &str,
    after_connect_sql: Option<&'static str>,
) -> Result<ManagedConnection, PersistenceError> {
    let mut options = PgPoolOptions::new();
    if let Some(statement) = after_connect_sql {
        options = options.after_connect(move |connection, _metadata| {
            Box::pin(async move {
                connection.execute(statement).await?;
                Ok(())
            })
        });
    }

    let pool = options.connect(url).await.map_err(|error| {
        PersistenceError::Db(sea_orm::DbErr::Conn(RuntimeErr::SqlxError(error)))
    })?;
    let database = SqlxPostgresConnector::from_sqlx_postgres_pool(pool.clone());
    Ok(ManagedConnection {
        database,
        pool: Some(pool),
    })
}

#[cfg(test)]
mod tests {
    use std::{
        collections::HashMap,
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
    };

    use proptest::prelude::*;
    use proptest::test_runner::{RngAlgorithm, RngSeed};
    use sea_orm::{DatabaseBackend, MockDatabase};

    use super::{
        ManagedConnection, Registry, SILO_AFTER_CONNECT_SQL, TENANT_POOL_AFTER_CONNECT_SQL,
        build_registry_with,
    };
    use crate::{
        GLOBAL_CATALOG_PREFIX, PersistenceError, TENANT_POOL_PREFIX,
        config::{load_registry_settings_from, load_settings_from},
    };

    fn mock_connection() -> ManagedConnection {
        ManagedConnection {
            database: MockDatabase::new(DatabaseBackend::Postgres).into_connection(),
            pool: None,
        }
    }

    fn registry() -> Registry {
        Registry::new(mock_connection(), mock_connection())
    }

    #[test]
    fn tenant_pool_hook_installs_the_empty_search_path() {
        assert_eq!(TENANT_POOL_AFTER_CONNECT_SQL, "SET search_path TO ''");
    }

    #[test]
    fn silo_hook_pins_unqualified_tenant_tables_to_public() {
        assert_eq!(SILO_AFTER_CONNECT_SQL, "SET search_path TO public");
        assert!(!SILO_AFTER_CONNECT_SQL.contains("SET LOCAL"));
    }

    #[tokio::test]
    async fn silo_connection_is_built_once_and_memoized_by_dsn() {
        let registry = registry();
        let calls = Arc::new(AtomicUsize::new(0));
        let first_calls = Arc::clone(&calls);

        let first = registry
            .silo_with("postgresql://silo-a", move |_| async move {
                first_calls.fetch_add(1, Ordering::SeqCst);
                Ok(mock_connection())
            })
            .await
            .expect("first silo lookup should connect");
        let second = registry
            .silo_with("postgresql://silo-a", |_| async move {
                panic!("memoized silo must not reconnect")
            })
            .await
            .expect("second silo lookup should use the memoized connection");

        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn distinct_dsns_receive_distinct_connections() {
        let registry = registry();
        let first = registry
            .silo_with("postgresql://silo-a", |_| async { Ok(mock_connection()) })
            .await
            .expect("first silo should connect");
        let second = registry
            .silo_with("postgresql://silo-b", |_| async { Ok(mock_connection()) })
            .await
            .expect("second silo should connect");

        assert!(!Arc::ptr_eq(&first, &second));
    }

    const SETTING_SUFFIXES: [&str; 5] = ["HOST", "PORT", "DB", "USER", "PASSWORD"];
    const CONFIG_PROPTEST_CASES: u32 = 1024;
    const CONFIG_PROPTEST_SEED: u64 = 0x4c45_4447_4553_3132;

    #[derive(Clone, Debug)]
    enum GeneratedValue {
        Present(&'static str),
        Missing,
        Empty(&'static str),
        InvalidPort(&'static str),
    }

    impl GeneratedValue {
        fn lookup_value(&self) -> Option<String> {
            match self {
                Self::Present(value) | Self::Empty(value) | Self::InvalidPort(value) => {
                    Some((*value).to_owned())
                }
                Self::Missing => None,
            }
        }
    }

    #[derive(Clone, Debug)]
    struct TargetConfigurationCase {
        first_failure: usize,
        values: Vec<GeneratedValue>,
    }

    fn valid_value(index: usize) -> GeneratedValue {
        match SETTING_SUFFIXES[index] {
            "HOST" => GeneratedValue::Present("db.internal"),
            "PORT" => GeneratedValue::Present("5432"),
            "DB" => GeneratedValue::Present("finops"),
            "USER" => GeneratedValue::Present("finops-user"),
            "PASSWORD" => GeneratedValue::Present("test-password"),
            suffix => panic!("unexpected configuration suffix: {suffix}"),
        }
    }

    fn failure_value(index: usize) -> BoxedStrategy<GeneratedValue> {
        let missing_or_empty = prop_oneof![
            Just(GeneratedValue::Missing),
            proptest::sample::select(vec!["", " ", "\t", "\n", " \t\n"])
                .prop_map(GeneratedValue::Empty),
        ];

        if SETTING_SUFFIXES[index] == "PORT" {
            prop_oneof![
                2 => missing_or_empty,
                1 => proptest::sample::select(vec!["not-a-port", "-1", "65536", "1.5"])
                    .prop_map(GeneratedValue::InvalidPort),
            ]
            .boxed()
        } else {
            missing_or_empty.boxed()
        }
    }

    fn arbitrary_suffix_value(index: usize, selector: u8) -> GeneratedValue {
        match selector {
            0 => valid_value(index),
            1 => GeneratedValue::Missing,
            2 => GeneratedValue::Empty(" \t"),
            3 if SETTING_SUFFIXES[index] == "PORT" => GeneratedValue::InvalidPort("65536"),
            3 => GeneratedValue::Empty("\n"),
            _ => unreachable!("selector strategy emits only 0..=3"),
        }
    }

    fn target_configuration_cases() -> BoxedStrategy<TargetConfigurationCase> {
        (0_usize..SETTING_SUFFIXES.len())
            .prop_flat_map(|first_failure| {
                (
                    failure_value(first_failure),
                    proptest::collection::vec(0_u8..4, SETTING_SUFFIXES.len()),
                )
                    .prop_map(move |(failure, suffix_selectors)| {
                        let values = (0..SETTING_SUFFIXES.len())
                            .map(|index| match index.cmp(&first_failure) {
                                std::cmp::Ordering::Less => valid_value(index),
                                std::cmp::Ordering::Equal => failure.clone(),
                                std::cmp::Ordering::Greater => {
                                    arbitrary_suffix_value(index, suffix_selectors[index])
                                }
                            })
                            .collect();
                        TargetConfigurationCase {
                            first_failure,
                            values,
                        }
                    })
            })
            .boxed()
    }

    fn variables_for(prefix: &str, case: &TargetConfigurationCase) -> HashMap<String, String> {
        SETTING_SUFFIXES
            .iter()
            .zip(&case.values)
            .filter_map(|(suffix, value)| {
                value
                    .lookup_value()
                    .map(|value| (format!("{prefix}_{suffix}"), value))
            })
            .collect()
    }

    fn complete_variables(prefix: &str) -> HashMap<String, String> {
        SETTING_SUFFIXES
            .iter()
            .enumerate()
            .map(|(index, suffix)| {
                let value = valid_value(index)
                    .lookup_value()
                    .expect("valid generated settings are present");
                (format!("{prefix}_{suffix}"), value)
            })
            .collect()
    }

    fn expected_failure_name(prefix: &str, case: &TargetConfigurationCase) -> String {
        format!("{prefix}_{}", SETTING_SUFFIXES[case.first_failure])
    }

    fn expected_observations(prefix: &str, case: &TargetConfigurationCase) -> Vec<String> {
        SETTING_SUFFIXES[..=case.first_failure]
            .iter()
            .map(|suffix| format!("{prefix}_{suffix}"))
            .collect()
    }

    fn config_error_name(error: &PersistenceError) -> Option<&str> {
        match error {
            PersistenceError::Config(name) => Some(name),
            _ => None,
        }
    }

    fn assert_target_first_failure(
        prefix: &str,
        case: &TargetConfigurationCase,
    ) -> Result<(), TestCaseError> {
        let values = variables_for(prefix, case);
        let mut observed = Vec::new();
        let result = load_settings_from(prefix, &mut |name| {
            observed.push(name.to_owned());
            values.get(name).cloned()
        });
        let error = result.expect_err("generated target has a guaranteed configuration failure");
        let expected_name = expected_failure_name(prefix, case);
        let seed = format!("0x{CONFIG_PROPTEST_SEED:016x}");

        prop_assert_eq!(
            config_error_name(&error),
            Some(expected_name.as_str()),
            "wrong first failure for target; seed={}; prefix={}; case={:?}",
            seed,
            prefix,
            case
        );
        prop_assert_eq!(
            observed,
            expected_observations(prefix, case),
            "lookup did not stop at the first failure; seed={}; prefix={}; case={:?}",
            seed,
            prefix,
            case
        );
        Ok(())
    }

    async fn assert_registry_first_failure(
        global_case: Option<&TargetConfigurationCase>,
        tenant_case: &TargetConfigurationCase,
    ) -> Result<(), TestCaseError> {
        let mut values = match global_case {
            Some(case) => variables_for(GLOBAL_CATALOG_PREFIX, case),
            None => complete_variables(GLOBAL_CATALOG_PREFIX),
        };
        values.extend(variables_for(TENANT_POOL_PREFIX, tenant_case));

        let mut observed = Vec::new();
        let settings = load_registry_settings_from(&mut |name| {
            observed.push(name.to_owned());
            values.get(name).cloned()
        });
        let connection_attempts = Arc::new(AtomicUsize::new(0));
        let counted_attempts = Arc::clone(&connection_attempts);
        let result = build_registry_with(settings, move |_, _| {
            counted_attempts.fetch_add(1, Ordering::SeqCst);
            std::future::ready(Ok(mock_connection()))
        })
        .await;
        let error = match result {
            Err(error) => error,
            Ok(_) => {
                return Err(TestCaseError::fail(format!(
                    "generated invalid registry configuration unexpectedly succeeded; seed=0x{CONFIG_PROPTEST_SEED:016x}; global={global_case:?}; tenant={tenant_case:?}"
                )));
            }
        };

        let (expected_name, expected_observed) = match global_case {
            Some(case) => (
                expected_failure_name(GLOBAL_CATALOG_PREFIX, case),
                expected_observations(GLOBAL_CATALOG_PREFIX, case),
            ),
            None => {
                let mut expected = SETTING_SUFFIXES
                    .iter()
                    .map(|suffix| format!("{GLOBAL_CATALOG_PREFIX}_{suffix}"))
                    .collect::<Vec<_>>();
                expected.extend(expected_observations(TENANT_POOL_PREFIX, tenant_case));
                (
                    expected_failure_name(TENANT_POOL_PREFIX, tenant_case),
                    expected,
                )
            }
        };
        let seed = format!("0x{CONFIG_PROPTEST_SEED:016x}");

        prop_assert_eq!(
            config_error_name(&error),
            Some(expected_name.as_str()),
            "registry named the wrong first failure; seed={}; global={:?}; tenant={:?}",
            seed,
            global_case,
            tenant_case
        );
        prop_assert_eq!(
            observed,
            expected_observed,
            "registry validation order diverged; seed={}; global={:?}; tenant={:?}",
            seed,
            global_case,
            tenant_case
        );
        prop_assert_eq!(
            connection_attempts.load(Ordering::SeqCst),
            0,
            "a connection opened before both targets validated; seed={}; global={:?}; tenant={:?}",
            seed,
            global_case,
            tenant_case
        );
        Ok(())
    }

    proptest! {
        #![proptest_config(ProptestConfig {
            cases: CONFIG_PROPTEST_CASES,
            max_shrink_iters: 4096,
            rng_algorithm: RngAlgorithm::ChaCha,
            rng_seed: RngSeed::Fixed(CONFIG_PROPTEST_SEED),
            .. ProptestConfig::default()
        })]

        /// Feature: unified-rust-backend, Property S12: configuration reports
        /// the first missing, empty, or invalid variable before connecting.
        ///
        /// Each of 1,024 deterministic generated cases performs ten assertions:
        /// two against each target loader, three with both targets invalid, and
        /// three with only the tenant target invalid. Proptest shrinks the full
        /// generated target states and prints the fixed seed with every failure.
        ///
        /// **Validates: Requirements 4.1, 4.2**
        #[test]
        fn configuration_reports_exact_ordered_first_failure_before_connecting(
            global_case in target_configuration_cases(),
            tenant_case in target_configuration_cases(),
        ) {
            assert_target_first_failure(GLOBAL_CATALOG_PREFIX, &global_case)?;
            assert_target_first_failure(TENANT_POOL_PREFIX, &tenant_case)?;

            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("the deterministic property runtime should build");
            runtime.block_on(async {
                assert_registry_first_failure(Some(&global_case), &tenant_case).await?;
                assert_registry_first_failure(None, &tenant_case).await?;
                Ok::<_, TestCaseError>(())
            })?;
        }
    }
}
