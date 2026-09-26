//! Fail-fast environment configuration.
//!
//! Port of `finops_api.db.config` (`DbSettings`, `load_settings`) extended with
//! the JWT/LM/vault/redis fields the unified core owns. Every value is read
//! from the environment; nothing is hardcoded. Validation is total before any
//! connection pool is constructed: both target prefixes are validated first,
//! and the *first* missing/empty variable in `{PREFIX}_{SUFFIX}` order is
//! named in the error (Requirement 1.2, 1.3).

use crate::errors::PersistenceConfigError;
use std::fmt;

/// The two accepted configuration prefixes (PRD §1.2).
pub const GLOBAL_CATALOG_PREFIX: &str = "GLOBAL_CATALOG";
pub const TENANT_POOL_PREFIX: &str = "TENANT_POOL";

/// Suffix check order — HOST, PORT, DB, USER, PASSWORD. The order of this
/// list is the order of precedence in error messages (parity with
/// `load_settings`); `load_db_target` enforces it by explicit sequencing.
/// Immutable connection parameters for a single PostgreSQL target.
///
/// The `password` is sourced from the environment and is deliberately excluded
/// from `Debug`/`Display` rendering so credentials can never reach a log or
/// trace through an accidental print (Requirement 2.5 posture).
#[derive(Clone, PartialEq, Eq)]
pub struct DbTarget {
    pub host: String,
    pub port: u16,
    pub database: String,
    pub user: String,
    password: String,
}

impl DbTarget {
    /// Explicit constructor (tests / programmatic assembly; production loads
    /// from env via [`load_db_target`]).
    pub fn new(
        host: impl Into<String>,
        port: u16,
        database: impl Into<String>,
        user: impl Into<String>,
        password: impl Into<String>,
    ) -> Self {
        Self {
            host: host.into(),
            port,
            database: database.into(),
            user: user.into(),
            password: password.into(),
        }
    }

    /// PostgreSQL connection URL for SeaORM/sqlx. Contains the credential —
    /// never log the returned value.
    pub fn url(&self) -> String {
        format!(
            "postgres://{}:{}@{}:{}/{}",
            self.user, self.password, self.host, self.port, self.database
        )
    }
}

impl fmt::Debug for DbTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DbTarget")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("database", &self.database)
            .field("user", &self.user)
            .field("password", &"<redacted>")
            .finish()
    }
}

fn require_env(variable_name: &str) -> Result<String, PersistenceConfigError> {
    match std::env::var(variable_name) {
        Ok(raw) if !raw.trim().is_empty() => Ok(raw.trim().to_string()),
        _ => Err(PersistenceConfigError::new(variable_name)),
    }
}

/// Load one target's connection settings from the environment, fail-fast.
///
/// Reads `{prefix}_HOST`, `{prefix}_PORT`, `{prefix}_DB`, `{prefix}_USER`,
/// `{prefix}_PASSWORD` in that order; the first absent/empty one raises
/// [`PersistenceConfigError`] naming it. A non-integer port surfaces against
/// the same named variable (parity with the reference loader).
pub fn load_db_target(prefix: &str) -> Result<DbTarget, PersistenceConfigError> {
    let host = require_env(&format!("{prefix}_HOST"))?;
    let port_raw = require_env(&format!("{prefix}_PORT"))?;
    let database = require_env(&format!("{prefix}_DB"))?;
    let user = require_env(&format!("{prefix}_USER"))?;
    let password = require_env(&format!("{prefix}_PASSWORD"))?;

    let port: u16 = port_raw
        .parse()
        .map_err(|_| PersistenceConfigError::new(format!("{prefix}_PORT")))?;

    Ok(DbTarget {
        host,
        port,
        database,
        user,
        password,
    })
}

/// The fully validated application settings snapshot.
///
/// Constructed only through [`Settings::from_env`], which validates *both*
/// database targets before returning, so a caller holding a `Settings` can
/// open pools knowing neither will be partially configured (Requirement 1.3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    #[allow(dead_code)]
    pub global_catalog: DbTarget,
    #[allow(dead_code)]
    pub tenant_pool: DbTarget,
}

impl Settings {
    /// Validate both targets from the environment; construct nothing on error.
    pub fn from_env() -> Result<Settings, PersistenceConfigError> {
        // Both configurations validated first: if either is incomplete this
        // returns before any pool construction site is reached.
        let global_catalog = load_db_target(GLOBAL_CATALOG_PREFIX)?;
        let tenant_pool = load_db_target(TENANT_POOL_PREFIX)?;
        Ok(Settings {
            global_catalog,
            tenant_pool,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use std::env;
    use std::sync::Mutex;

    fn config() -> ProptestConfig {
        ProptestConfig::with_cases(128)
    }

    /// Serializes every test that mutates process state (env vars). Cargo runs
    /// tests on parallel threads; env mutation is process-global. A poisoned
    /// lock (from an earlier panicking test) is recovered rather than cascading.
    static ENV_LOCK: Mutex<()> = Mutex::new(());

    fn env_lock() -> std::sync::MutexGuard<'static, ()> {
        ENV_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    const ALL_VARS: [(usize, &str); 10] = [
        (0, "GLOBAL_CATALOG_HOST"),
        (0, "GLOBAL_CATALOG_PORT"),
        (0, "GLOBAL_CATALOG_DB"),
        (0, "GLOBAL_CATALOG_USER"),
        (0, "GLOBAL_CATALOG_PASSWORD"),
        (1, "TENANT_POOL_HOST"),
        (1, "TENANT_POOL_PORT"),
        (1, "TENANT_POOL_DB"),
        (1, "TENANT_POOL_USER"),
        (1, "TENANT_POOL_PASSWORD"),
    ];

    fn clear_all() {
        for (_, name) in ALL_VARS {
            env::remove_var(name);
        }
    }

    fn set_valid(idx: usize) {
        for (target, name) in ALL_VARS {
            if target != idx {
                continue;
            }
            let value = match name.rsplit('_').next().unwrap() {
                "HOST" => "db.example.internal",
                "PORT" => "5432",
                "DB" => "ledgermind",
                "USER" => "core",
                "PASSWORD" => "s3cret",
                _ => unreachable!(),
            };
            env::set_var(name, value);
        }
    }

    // Property 1: removing or emptying any single required variable fails
    // fast naming exactly that variable; a complete map yields exact values.
    // Validates: Requirements 1.2, 1.3
    proptest! {
        #![proptest_config(config())]

        #[test]
        fn any_single_missing_variable_is_named(
            victim_idx in 0usize..10usize,
            mode in 0usize..2usize,
        ) {
            let _guard = env_lock();
            clear_all();
            set_valid(0);
            set_valid(1);

            let (_, victim) = ALL_VARS[victim_idx];
            match mode {
                0 => env::remove_var(victim),
                1 => env::set_var(victim, "   "),
                _ => unreachable!(),
            }

            let err = Settings::from_env().unwrap_err();
            prop_assert_eq!(err.variable_name.as_str(), victim);
            prop_assert_eq!(err.to_string(), format!("{victim} is missing or empty"));
        }

        #[test]
        fn complete_configuration_yields_exact_values(
            hosts in proptest::collection::vec("[a-z][a-z0-9.-]{0,20}", 2),
            ports in proptest::collection::vec(1u16..=65535, 2),
            dbs in proptest::collection::vec("[a-z_]{1,20}", 2),
            users in proptest::collection::vec("[a-z_]{1,20}", 2),
        ) {
            let _guard = env_lock();
            clear_all();
            env::set_var("GLOBAL_CATALOG_HOST", &hosts[0]);
            env::set_var("GLOBAL_CATALOG_PORT", ports[0].to_string());
            env::set_var("GLOBAL_CATALOG_DB", &dbs[0]);
            env::set_var("GLOBAL_CATALOG_USER", &users[0]);
            env::set_var("GLOBAL_CATALOG_PASSWORD", "pw-one");
            env::set_var("TENANT_POOL_HOST", &hosts[1]);
            env::set_var("TENANT_POOL_PORT", ports[1].to_string());
            env::set_var("TENANT_POOL_DB", &dbs[1]);
            env::set_var("TENANT_POOL_USER", &users[1]);
            env::set_var("TENANT_POOL_PASSWORD", "pw-two");

            let settings = Settings::from_env().unwrap();
            prop_assert_eq!(&settings.global_catalog.host, &hosts[0]);
            prop_assert_eq!(settings.global_catalog.port, ports[0]);
            prop_assert_eq!(&settings.global_catalog.database, &dbs[0]);
            prop_assert_eq!(&settings.global_catalog.user, &users[0]);
            prop_assert_eq!(&settings.tenant_pool.host, &hosts[1]);
            prop_assert_eq!(settings.tenant_pool.port, ports[1]);
            prop_assert_eq!(&settings.tenant_pool.database, &dbs[1]);
            prop_assert_eq!(&settings.tenant_pool.user, &users[1]);
        }
    }

    #[test]
    fn whitespace_only_value_counts_as_missing() {
        let _guard = env_lock();
        clear_all();
        env::set_var("GLOBAL_CATALOG_HOST", "  ");
        let err = load_db_target(GLOBAL_CATALOG_PREFIX).unwrap_err();
        assert_eq!(err.variable_name, "GLOBAL_CATALOG_HOST");
    }

    #[test]
    fn non_integer_port_names_the_port_variable() {
        let _guard = env_lock();
        clear_all();
        set_valid(0);
        env::set_var("GLOBAL_CATALOG_PORT", "not-a-number");
        let err = load_db_target(GLOBAL_CATALOG_PREFIX).unwrap_err();
        assert_eq!(err.variable_name, "GLOBAL_CATALOG_PORT");
    }

    #[test]
    fn port_outside_u16_names_the_port_variable() {
        let _guard = env_lock();
        clear_all();
        set_valid(0);
        env::set_var("GLOBAL_CATALOG_PORT", "70000");
        let err = load_db_target(GLOBAL_CATALOG_PREFIX).unwrap_err();
        assert_eq!(err.variable_name, "GLOBAL_CATALOG_PORT");
    }

    #[test]
    fn catalog_failure_prevents_pool_validation_side_effects() {
        let _guard = env_lock();
        clear_all();
        // Catalog incomplete, pool complete: from_env must still fail naming
        // the CATALOG variable first (both-prefixes-before-pools ordering).
        set_valid(1);
        let err = Settings::from_env().unwrap_err();
        assert!(err.variable_name.starts_with("GLOBAL_CATALOG_"));
    }

    #[test]
    fn debug_never_renders_password() {
        let _guard = env_lock();
        clear_all();
        env::set_var("GLOBAL_CATALOG_HOST", "h");
        env::set_var("GLOBAL_CATALOG_PORT", "5432");
        env::set_var("GLOBAL_CATALOG_DB", "d");
        env::set_var("GLOBAL_CATALOG_USER", "u");
        env::set_var("GLOBAL_CATALOG_PASSWORD", "super-secret-value");
        let target = load_db_target(GLOBAL_CATALOG_PREFIX).unwrap();
        let rendered = format!("{target:?}");
        assert!(!rendered.contains("super-secret-value"));
        assert!(rendered.contains("<redacted>"));
    }
}
