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

// ---------------------------------------------------------------------------
// HC05 — finance worker host envs (additive; nothing above reads these).
// ---------------------------------------------------------------------------
//
// `core-worker` is env-only like `core`: the same GLOBAL_CATALOG_* /
// TENANT_POOL_* connection envs apply; the worker-specific knobs live
// here so operator docs can point at one section.

/// Required — the `service_principals` row this worker acts as.
pub const WORKER_PRINCIPAL_ID_ENV: &str = "FINANCE_WORKER_PRINCIPAL_ID";
/// Lease owner / heartbeat identity (default `core-worker-<pid>`).
pub const WORKER_ID_ENV: &str = "FINANCE_WORKER_ID";
/// Idle poll between passes (default 2000).
pub const WORKER_POLL_MS_ENV: &str = "FINANCE_WORKER_POLL_MS";
/// Max rows claimed per queue per tenant per pass (default 8, ≤64).
pub const WORKER_CLAIM_LIMIT_ENV: &str = "FINANCE_WORKER_CLAIM_LIMIT";
/// Lease duration in ms (default 30000, ≤900000).
pub const WORKER_LEASE_MS_ENV: &str = "FINANCE_WORKER_LEASE_MS";
/// Max live leases per queue per tenant (default 16).
pub const WORKER_MAX_INFLIGHT_ENV: &str = "FINANCE_WORKER_MAX_INFLIGHT";
/// Heartbeat cadence per tenant (default 5000).
pub const WORKER_HEARTBEAT_MS_ENV: &str = "FINANCE_WORKER_HEARTBEAT_MS";
/// Tenant re-enumeration cadence (default 30000).
pub const WORKER_TENANT_REFRESH_MS_ENV: &str = "FINANCE_WORKER_TENANT_REFRESH_MS";
/// Optional CSV of tenant UUIDs this worker serves (default: all
/// tenants the principal has membership on).
pub const WORKER_TENANTS_ENV: &str = "FINANCE_WORKER_TENANTS";
/// Optional CSV of connector names to park truthfully
/// (`provider_disabled`) rather than dispatch — operator kill-switch.
pub const WORKER_DISABLED_CONNECTORS_ENV: &str = "FINANCE_WORKER_DISABLED_CONNECTORS";
/// Readiness freshness window for `--check-readiness` (default 15000).
pub const WORKER_READY_MAX_AGE_MS_ENV: &str = "FINANCE_WORKER_READY_MAX_AGE_MS";
/// Most triggered agent runs one worker process drives at once (default 2,
/// 1..=8). Each is a model conversation that can think for minutes, so this is
/// separate from the claim limits above.
pub const AGENT_RUN_CONCURRENCY_ENV: &str = "FINANCE_AGENT_RUN_CONCURRENCY";
/// Most of those one workspace may hold at once (default 1, 1..=the process
/// limit), so one workspace's burst cannot take every slot.
pub const AGENT_RUN_TENANT_CONCURRENCY_ENV: &str = "FINANCE_AGENT_RUN_TENANT_CONCURRENCY";
/// Seconds a stopping worker waits for runs in flight before it fails them as
/// interrupted (default 30, 0..=300).
pub const AGENT_RUN_DRAIN_SECS_ENV: &str = "FINANCE_AGENT_RUN_DRAIN_SECS";

/// Kill switch for the sole-approver separation-of-duties waiver
/// (`finance::workflow::approval`). Enabled by default; `0`, `false`, `off`
/// or `no` (any case) disables it, which restores the strict
/// `requester_neq_approver` behaviour. Read once per process.
pub const SOLO_SOD_WAIVER_ENV: &str = "FINANCE_SOLO_SOD_WAIVER";

/// Parse a default-on boolean flag: unset/blank/unknown = enabled; only the
/// explicit off tokens disable it.
pub fn parse_default_on_flag(raw: Option<&str>) -> bool {
    match raw.map(|v| v.trim().to_ascii_lowercase()) {
        Some(v) => !matches!(v.as_str(), "0" | "false" | "off" | "no"),
        None => true,
    }
}

/// Whether the sole-approver SoD waiver is enabled for this process (env
/// read once, then cached).
pub fn solo_sod_waiver_enabled() -> bool {
    static FLAG: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *FLAG.get_or_init(|| parse_default_on_flag(std::env::var(SOLO_SOD_WAIVER_ENV).ok().as_deref()))
}

/// Validated worker settings — `from_env` fails fast naming the bad var.
#[derive(Clone, Debug)]
pub struct WorkerSettings {
    pub principal_id: uuid::Uuid,
    pub worker_id: String,
    pub poll_ms: u64,
    pub claim_limit: i64,
    pub lease_ms: i64,
    pub max_inflight: i64,
    pub heartbeat_ms: u64,
    pub tenant_refresh_ms: u64,
    pub tenant_allowlist: Option<Vec<uuid::Uuid>>,
    pub disabled_connectors: Vec<String>,
    pub ready_max_age_ms: u64,
}

impl WorkerSettings {
    /// Read the `FINANCE_WORKER_*` env block; only the principal id is
    /// required — every knob has an operational default.
    pub fn from_env() -> Result<WorkerSettings, PersistenceConfigError> {
        let raw = require_env(WORKER_PRINCIPAL_ID_ENV)?;
        let principal_id: uuid::Uuid = raw
            .parse()
            .map_err(|_| PersistenceConfigError::new(WORKER_PRINCIPAL_ID_ENV))?;
        let worker_id = std::env::var(WORKER_ID_ENV)
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| {
                // Containers all run as PID 1, so the pid alone would give
                // every replica the same lease-owner identity; the hostname
                // (the container id under Docker/Kubernetes) disambiguates.
                let host = std::env::var("HOSTNAME")
                    .ok()
                    .map(|h| h.trim().to_string())
                    .filter(|h| !h.is_empty() && h.len() <= 48);
                match host {
                    Some(h) => format!("core-worker-{h}-{}", std::process::id()),
                    None => format!("core-worker-{}", std::process::id()),
                }
            });
        let parse_u64 = |name: &str, default: u64| -> Result<u64, PersistenceConfigError> {
            match std::env::var(name) {
                Ok(v) if !v.trim().is_empty() => v
                    .trim()
                    .parse()
                    .map_err(|_| PersistenceConfigError::new(name)),
                _ => Ok(default),
            }
        };
        let parse_i64 = |name: &str, default: i64| -> Result<i64, PersistenceConfigError> {
            match std::env::var(name) {
                Ok(v) if !v.trim().is_empty() => v
                    .trim()
                    .parse()
                    .map_err(|_| PersistenceConfigError::new(name)),
                _ => Ok(default),
            }
        };
        let parse_uuid_csv =
            |name: &str| -> Result<Option<Vec<uuid::Uuid>>, PersistenceConfigError> {
                match std::env::var(name) {
                    Ok(v) if !v.trim().is_empty() => v
                        .split(',')
                        .map(|s| {
                            s.trim()
                                .parse()
                                .map_err(|_| PersistenceConfigError::new(name))
                        })
                        .collect::<Result<Vec<uuid::Uuid>, _>>()
                        .map(Some),
                    _ => Ok(None),
                }
            };
        let disabled_connectors = std::env::var(WORKER_DISABLED_CONNECTORS_ENV)
            .ok()
            .map(|v| {
                v.split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        Ok(WorkerSettings {
            principal_id,
            worker_id,
            poll_ms: parse_u64(WORKER_POLL_MS_ENV, 2_000)?,
            claim_limit: parse_i64(WORKER_CLAIM_LIMIT_ENV, 8)?,
            lease_ms: parse_i64(WORKER_LEASE_MS_ENV, 30_000)?,
            max_inflight: parse_i64(WORKER_MAX_INFLIGHT_ENV, 16)?,
            heartbeat_ms: parse_u64(WORKER_HEARTBEAT_MS_ENV, 5_000)?,
            tenant_refresh_ms: parse_u64(WORKER_TENANT_REFRESH_MS_ENV, 30_000)?,
            tenant_allowlist: parse_uuid_csv(WORKER_TENANTS_ENV)?,
            disabled_connectors,
            ready_max_age_ms: parse_u64(WORKER_READY_MAX_AGE_MS_ENV, 15_000)?,
        })
    }
}

/// Email-in (2c-9): the deployment's mailbox address. The API shows each
/// workspace's sub-address from it; unset, email-in is off.
pub const INBOUND_EMAIL_ADDRESS_ENV: &str = "INBOUND_EMAIL_ADDRESS";
/// The IMAP host the worker pulls; unset, the worker runs no email-in.
pub const INBOUND_EMAIL_IMAP_HOST_ENV: &str = "INBOUND_EMAIL_IMAP_HOST";
/// IMAP port with implicit TLS (default 993).
pub const INBOUND_EMAIL_IMAP_PORT_ENV: &str = "INBOUND_EMAIL_IMAP_PORT";
pub const INBOUND_EMAIL_IMAP_USER_ENV: &str = "INBOUND_EMAIL_IMAP_USER";
pub const INBOUND_EMAIL_IMAP_PASSWORD_ENV: &str = "INBOUND_EMAIL_IMAP_PASSWORD";
/// The folder to read (default `INBOX`).
pub const INBOUND_EMAIL_IMAP_MAILBOX_ENV: &str = "INBOUND_EMAIL_IMAP_MAILBOX";
/// The receiving provider's authserv-id: the only `Authentication-Results`
/// writer email-in trusts.
pub const INBOUND_EMAIL_AUTHSERV_ID_ENV: &str = "INBOUND_EMAIL_AUTHSERV_ID";
/// Seconds between two pulls (10 to 3600, default 60).
pub const INBOUND_EMAIL_POLL_SECS_ENV: &str = "INBOUND_EMAIL_POLL_SECS";

/// The validated email-in mailbox address, or `None` when email-in is off.
pub fn inbound_email_address_from_env(
) -> Result<Option<crate::finance::evidence::inbound_email::InboundAddress>, PersistenceConfigError>
{
    parse_inbound_address(std::env::var(INBOUND_EMAIL_ADDRESS_ENV).ok().as_deref())
}

fn parse_inbound_address(
    raw: Option<&str>,
) -> Result<Option<crate::finance::evidence::inbound_email::InboundAddress>, PersistenceConfigError>
{
    match raw.map(str::trim).filter(|v| !v.is_empty()) {
        None => Ok(None),
        Some(v) => crate::finance::evidence::inbound_email::InboundAddress::parse(v)
            .map(Some)
            .ok_or_else(|| PersistenceConfigError::new(INBOUND_EMAIL_ADDRESS_ENV)),
    }
}

/// The worker's email-in connector settings. Off (`None`) unless
/// `INBOUND_EMAIL_IMAP_HOST` is set; once it is, every other required
/// variable must be valid or the worker refuses to start.
#[derive(Clone)]
pub struct InboundEmailSettings {
    pub address: crate::finance::evidence::inbound_email::InboundAddress,
    pub imap: crate::finance::evidence::inbound_email::imap::ImapConfig,
    pub authserv_id: String,
    pub poll_secs: u64,
}

impl fmt::Debug for InboundEmailSettings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InboundEmailSettings")
            .field("address", &self.address)
            .field("imap", &self.imap)
            .field("authserv_id", &self.authserv_id)
            .field("poll_secs", &self.poll_secs)
            .finish()
    }
}

impl InboundEmailSettings {
    pub fn from_env() -> Result<Option<InboundEmailSettings>, PersistenceConfigError> {
        Self::parse(|name| std::env::var(name).ok())
    }

    /// Validate from a variable reader (`None` or blank is unset).
    pub fn parse(
        read: impl Fn(&str) -> Option<String>,
    ) -> Result<Option<InboundEmailSettings>, PersistenceConfigError> {
        let get = |name: &str| {
            read(name)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let Some(host) = get(INBOUND_EMAIL_IMAP_HOST_ENV) else {
            return Ok(None);
        };
        let need = |name: &str| get(name).ok_or_else(|| PersistenceConfigError::new(name));
        let address = parse_inbound_address(Some(&need(INBOUND_EMAIL_ADDRESS_ENV)?))?
            .ok_or_else(|| PersistenceConfigError::new(INBOUND_EMAIL_ADDRESS_ENV))?;
        if host.len() > 253 || host.contains(|c: char| c.is_whitespace() || c == '/') {
            return Err(PersistenceConfigError::new(INBOUND_EMAIL_IMAP_HOST_ENV));
        }
        let port = match get(INBOUND_EMAIL_IMAP_PORT_ENV) {
            None => 993,
            Some(v) => v
                .parse::<u16>()
                .ok()
                .filter(|p| *p > 0)
                .ok_or_else(|| PersistenceConfigError::new(INBOUND_EMAIL_IMAP_PORT_ENV))?,
        };
        let user = need(INBOUND_EMAIL_IMAP_USER_ENV)?;
        // The password is used as given (only blank counts as unset).
        let password = read(INBOUND_EMAIL_IMAP_PASSWORD_ENV)
            .filter(|v| !v.trim().is_empty())
            .ok_or_else(|| PersistenceConfigError::new(INBOUND_EMAIL_IMAP_PASSWORD_ENV))?;
        let mailbox = get(INBOUND_EMAIL_IMAP_MAILBOX_ENV).unwrap_or_else(|| "INBOX".to_string());
        if mailbox.len() > 100 || mailbox.contains(['"', '\r', '\n', '\\']) {
            return Err(PersistenceConfigError::new(INBOUND_EMAIL_IMAP_MAILBOX_ENV));
        }
        let authserv_id = need(INBOUND_EMAIL_AUTHSERV_ID_ENV)?;
        if authserv_id.len() > 255 || authserv_id.contains(|c: char| c.is_whitespace() || c == ';')
        {
            return Err(PersistenceConfigError::new(INBOUND_EMAIL_AUTHSERV_ID_ENV));
        }
        let poll_secs = match get(INBOUND_EMAIL_POLL_SECS_ENV) {
            None => 60,
            Some(v) => v
                .parse::<u64>()
                .ok()
                .filter(|s| (10..=3600).contains(s))
                .ok_or_else(|| PersistenceConfigError::new(INBOUND_EMAIL_POLL_SECS_ENV))?,
        };
        Ok(Some(InboundEmailSettings {
            address,
            imap: crate::finance::evidence::inbound_email::imap::ImapConfig {
                host,
                port,
                user,
                password,
                mailbox,
            },
            authserv_id,
            poll_secs,
        }))
    }
}

/// The worker lane for triggered agent runs: how many it drives at once and
/// how long a stopping process waits for them. Validated like the rest of the
/// worker's env block, so a bad value stops the process at boot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AgentRunSettings {
    /// Runs in flight across the whole process.
    pub concurrency: usize,
    /// Runs in flight for one workspace.
    pub tenant_concurrency: usize,
    /// Seconds a stopping process waits before it fails runs as interrupted.
    pub drain_secs: u64,
}

impl AgentRunSettings {
    pub const MAX_CONCURRENCY: usize = 8;
    pub const MAX_DRAIN_SECS: u64 = 300;
    pub const DEFAULT: AgentRunSettings = AgentRunSettings {
        concurrency: 2,
        tenant_concurrency: 1,
        drain_secs: 30,
    };

    /// Read the three `FINANCE_AGENT_RUN_*` variables; every one has a default.
    pub fn from_env() -> Result<AgentRunSettings, PersistenceConfigError> {
        let read = |name: &str| std::env::var(name).ok();
        Self::parse(
            read(AGENT_RUN_CONCURRENCY_ENV).as_deref(),
            read(AGENT_RUN_TENANT_CONCURRENCY_ENV).as_deref(),
            read(AGENT_RUN_DRAIN_SECS_ENV).as_deref(),
        )
    }

    /// Validate raw values (`None` or blank takes the default). A value that is
    /// not an integer in range names its own variable. The per-workspace limit
    /// is checked against the process limit it falls under.
    pub fn parse(
        concurrency: Option<&str>,
        tenant_concurrency: Option<&str>,
        drain_secs: Option<&str>,
    ) -> Result<AgentRunSettings, PersistenceConfigError> {
        fn value<T: std::str::FromStr + PartialOrd + Copy>(
            raw: Option<&str>,
            name: &str,
            default: T,
            min: T,
            max: T,
        ) -> Result<T, PersistenceConfigError> {
            match raw.map(str::trim).filter(|v| !v.is_empty()) {
                None => Ok(default),
                Some(v) => {
                    let parsed: T = v.parse().map_err(|_| PersistenceConfigError::new(name))?;
                    if parsed < min || parsed > max {
                        return Err(PersistenceConfigError::new(name));
                    }
                    Ok(parsed)
                }
            }
        }
        let d = Self::DEFAULT;
        let concurrency = value(
            concurrency,
            AGENT_RUN_CONCURRENCY_ENV,
            d.concurrency,
            1,
            Self::MAX_CONCURRENCY,
        )?;
        let tenant_concurrency = value(
            tenant_concurrency,
            AGENT_RUN_TENANT_CONCURRENCY_ENV,
            d.tenant_concurrency.min(concurrency),
            1,
            concurrency,
        )?;
        let drain_secs = value(
            drain_secs,
            AGENT_RUN_DRAIN_SECS_ENV,
            d.drain_secs,
            0,
            Self::MAX_DRAIN_SECS,
        )?;
        Ok(AgentRunSettings {
            concurrency,
            tenant_concurrency,
            drain_secs,
        })
    }

    pub fn drain(&self) -> std::time::Duration {
        std::time::Duration::from_secs(self.drain_secs)
    }
}

impl Default for AgentRunSettings {
    fn default() -> Self {
        Self::DEFAULT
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
    fn agent_run_settings_take_defaults_and_validate_bounds() {
        let d = AgentRunSettings::parse(None, None, None).unwrap();
        assert_eq!(d, AgentRunSettings::DEFAULT);
        assert_eq!(
            AgentRunSettings::parse(Some(" "), Some(""), Some("")).unwrap(),
            d
        );

        let ok = AgentRunSettings::parse(Some("8"), Some("8"), Some("300")).unwrap();
        assert_eq!(
            (ok.concurrency, ok.tenant_concurrency, ok.drain_secs),
            (8, 8, 300)
        );
        assert_eq!(
            AgentRunSettings::parse(Some("3"), None, Some("0")).unwrap(),
            AgentRunSettings {
                concurrency: 3,
                tenant_concurrency: 1,
                drain_secs: 0
            }
        );
        // A process limit of one leaves the default workspace limit at one.
        assert_eq!(
            AgentRunSettings::parse(Some("1"), None, None)
                .unwrap()
                .tenant_concurrency,
            1
        );

        let named = |c, t, s| AgentRunSettings::parse(c, t, s).unwrap_err().variable_name;
        assert_eq!(named(Some("0"), None, None), AGENT_RUN_CONCURRENCY_ENV);
        assert_eq!(named(Some("9"), None, None), AGENT_RUN_CONCURRENCY_ENV);
        assert_eq!(named(Some("two"), None, None), AGENT_RUN_CONCURRENCY_ENV);
        assert_eq!(named(Some("-1"), None, None), AGENT_RUN_CONCURRENCY_ENV);
        assert_eq!(
            named(None, Some("0"), None),
            AGENT_RUN_TENANT_CONCURRENCY_ENV
        );
        // The workspace limit may not exceed the process limit.
        assert_eq!(
            named(Some("2"), Some("3"), None),
            AGENT_RUN_TENANT_CONCURRENCY_ENV
        );
        assert_eq!(named(None, None, Some("301")), AGENT_RUN_DRAIN_SECS_ENV);
        assert_eq!(named(None, None, Some("-1")), AGENT_RUN_DRAIN_SECS_ENV);
        assert_eq!(named(None, None, Some("soon")), AGENT_RUN_DRAIN_SECS_ENV);
        assert_eq!(
            AgentRunSettings::DEFAULT.drain(),
            std::time::Duration::from_secs(30)
        );
    }

    #[test]
    fn default_on_flag_parsing() {
        assert!(parse_default_on_flag(None));
        assert!(parse_default_on_flag(Some("")));
        assert!(parse_default_on_flag(Some("1")));
        assert!(parse_default_on_flag(Some("true")));
        assert!(parse_default_on_flag(Some("garbage")));
        for off in ["0", "false", "FALSE", " off ", "No", "no"] {
            assert!(!parse_default_on_flag(Some(off)), "{off}");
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

    fn inbound(
        vars: &[(&str, &str)],
    ) -> Result<Option<InboundEmailSettings>, PersistenceConfigError> {
        let vars: Vec<(String, String)> = vars
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        InboundEmailSettings::parse(|name| {
            vars.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone())
        })
    }

    const INBOUND_OK: [(&str, &str); 5] = [
        (INBOUND_EMAIL_IMAP_HOST_ENV, "imap.example.net"),
        (INBOUND_EMAIL_ADDRESS_ENV, "Bills@In.Example.com"),
        (INBOUND_EMAIL_IMAP_USER_ENV, "bills@in.example.com"),
        (INBOUND_EMAIL_IMAP_PASSWORD_ENV, " pass word "),
        (INBOUND_EMAIL_AUTHSERV_ID_ENV, "mx.example.net"),
    ];

    #[test]
    fn email_in_is_off_without_a_host_and_complete_with_one() {
        assert!(
            inbound(&[(INBOUND_EMAIL_ADDRESS_ENV, "bills@in.example.com")])
                .unwrap()
                .is_none()
        );
        let s = inbound(&INBOUND_OK).unwrap().expect("on");
        assert_eq!(s.imap.port, 993);
        assert_eq!(s.imap.mailbox, "INBOX");
        assert_eq!(s.imap.password, " pass word ");
        assert_eq!(s.poll_secs, 60);
        assert_eq!(
            s.address.route_address("0123456789abcdef0123456789abcdef"),
            "bills+0123456789abcdef0123456789abcdef@in.example.com"
        );
        assert!(!format!("{s:?}").contains("pass word"));
    }

    #[test]
    fn email_in_names_the_first_missing_or_bad_variable() {
        for (drop, name) in [
            (INBOUND_EMAIL_ADDRESS_ENV, INBOUND_EMAIL_ADDRESS_ENV),
            (INBOUND_EMAIL_IMAP_USER_ENV, INBOUND_EMAIL_IMAP_USER_ENV),
            (
                INBOUND_EMAIL_IMAP_PASSWORD_ENV,
                INBOUND_EMAIL_IMAP_PASSWORD_ENV,
            ),
            (INBOUND_EMAIL_AUTHSERV_ID_ENV, INBOUND_EMAIL_AUTHSERV_ID_ENV),
        ] {
            let vars: Vec<(&str, &str)> = INBOUND_OK
                .iter()
                .copied()
                .filter(|(k, _)| *k != drop)
                .collect();
            assert_eq!(inbound(&vars).unwrap_err().variable_name, name);
        }
        for (k, v) in [
            (INBOUND_EMAIL_ADDRESS_ENV, "bills+x@in.example.com"),
            (INBOUND_EMAIL_IMAP_PORT_ENV, "0"),
            (INBOUND_EMAIL_IMAP_MAILBOX_ENV, "In\"box"),
            (INBOUND_EMAIL_AUTHSERV_ID_ENV, "mx; evil"),
            (INBOUND_EMAIL_POLL_SECS_ENV, "5"),
        ] {
            let mut vars: Vec<(&str, &str)> = INBOUND_OK
                .iter()
                .copied()
                .filter(|(name, _)| *name != k)
                .collect();
            vars.push((k, v));
            assert_eq!(inbound(&vars).unwrap_err().variable_name, k);
        }
    }
}
