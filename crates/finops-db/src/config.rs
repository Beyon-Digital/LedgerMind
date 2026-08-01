//! Environment-backed PostgreSQL connection configuration.

use std::{env, fmt};

use url::Url;

use crate::PersistenceError;

pub const GLOBAL_CATALOG_PREFIX: &str = "GLOBAL_CATALOG";
pub const TENANT_POOL_PREFIX: &str = "TENANT_POOL";

const HOST_SUFFIX: &str = "HOST";
const PORT_SUFFIX: &str = "PORT";
const DATABASE_SUFFIX: &str = "DB";
const USER_SUFFIX: &str = "USER";
const PASSWORD_SUFFIX: &str = "PASSWORD";

/// Validated settings for one PostgreSQL connection target.
#[derive(Clone, PartialEq, Eq)]
pub struct DbSettings {
    pub host: String,
    pub port: u16,
    pub database: String,
    pub user: String,
    password: String,
}

impl fmt::Debug for DbSettings {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DbSettings")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("database", &self.database)
            .field("user", &self.user)
            .field("password", &"[REDACTED]")
            .finish()
    }
}

impl fmt::Display for DbSettings {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "DbSettings(host={}, port={}, database={}, user={}, password=[REDACTED])",
            self.host, self.port, self.database, self.user
        )
    }
}

impl DbSettings {
    pub(crate) fn connection_url(&self) -> Result<String, PersistenceError> {
        // Build through `Url` rather than interpolation so credentials and database
        // names containing URL metacharacters are encoded rather than reinterpreted.
        let mut url = Url::parse("postgresql://localhost")
            .expect("the static PostgreSQL base URL must be valid");
        url.set_host(Some(&self.host))
            .map_err(|_| PersistenceError::Config("database host".into()))?;
        url.set_port(Some(self.port))
            .map_err(|_| PersistenceError::Config("database port".into()))?;
        url.set_username(&self.user)
            .map_err(|()| PersistenceError::Config("database user".into()))?;
        url.set_password(Some(&self.password))
            .map_err(|()| PersistenceError::Config("database password".into()))?;
        url.path_segments_mut()
            .expect("a PostgreSQL URL is hierarchical")
            .clear()
            .push(&self.database);
        Ok(url.into())
    }
}

/// Load one connection target from `{prefix}_HOST`, `_PORT`, `_DB`, `_USER`,
/// and `_PASSWORD`, stopping at the first absent or empty value.
pub fn load_settings(prefix: &str) -> Result<DbSettings, PersistenceError> {
    load_settings_from(prefix, &mut |name| env::var(name).ok())
}

pub(crate) fn load_registry_settings() -> Result<(DbSettings, DbSettings), PersistenceError> {
    load_registry_settings_from(&mut |name| env::var(name).ok())
}

pub(crate) fn load_registry_settings_from(
    lookup: &mut impl FnMut(&str) -> Option<String>,
) -> Result<(DbSettings, DbSettings), PersistenceError> {
    // Keep both validations on the left side of the connection-opening boundary.
    let global_catalog = load_settings_from(GLOBAL_CATALOG_PREFIX, lookup)?;
    let tenant_pool = load_settings_from(TENANT_POOL_PREFIX, lookup)?;
    Ok((global_catalog, tenant_pool))
}

pub(crate) fn load_settings_from(
    prefix: &str,
    lookup: &mut impl FnMut(&str) -> Option<String>,
) -> Result<DbSettings, PersistenceError> {
    let host = required(prefix, HOST_SUFFIX, lookup)?;

    let port_variable = variable_name(prefix, PORT_SUFFIX);
    let port_raw = required(prefix, PORT_SUFFIX, lookup)?;
    let port = port_raw
        .parse::<u16>()
        .map_err(|_| PersistenceError::Config(port_variable))?;

    let database = required(prefix, DATABASE_SUFFIX, lookup)?;
    let user = required(prefix, USER_SUFFIX, lookup)?;
    let password = required(prefix, PASSWORD_SUFFIX, lookup)?;

    Ok(DbSettings {
        host,
        port,
        database,
        user,
        password,
    })
}

fn required(
    prefix: &str,
    suffix: &str,
    lookup: &mut impl FnMut(&str) -> Option<String>,
) -> Result<String, PersistenceError> {
    let variable = variable_name(prefix, suffix);
    match lookup(&variable) {
        Some(value) if !value.trim().is_empty() => Ok(value),
        _ => Err(PersistenceError::Config(variable)),
    }
}

fn variable_name(prefix: &str, suffix: &str) -> String {
    format!("{prefix}_{suffix}")
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use proptest::prelude::*;
    use proptest::test_runner::{RngAlgorithm, RngSeed};

    use super::{
        DbSettings, GLOBAL_CATALOG_PREFIX, TENANT_POOL_PREFIX, load_registry_settings_from,
        load_settings_from,
    };

    fn complete(prefix: &str) -> HashMap<String, String> {
        [
            (format!("{prefix}_HOST"), "db.internal".into()),
            (format!("{prefix}_PORT"), "5432".into()),
            (format!("{prefix}_DB"), "finops".into()),
            (format!("{prefix}_USER"), "finops-user".into()),
            (format!("{prefix}_PASSWORD"), "unique-secret-4F7A".into()),
        ]
        .into_iter()
        .collect()
    }

    #[test]
    fn settings_are_read_in_declared_order() {
        let values = complete(GLOBAL_CATALOG_PREFIX);
        let mut observed = Vec::new();
        let settings = load_settings_from(GLOBAL_CATALOG_PREFIX, &mut |name| {
            observed.push(name.to_owned());
            values.get(name).cloned()
        })
        .expect("complete settings should load");

        assert_eq!(
            observed,
            [
                "GLOBAL_CATALOG_HOST",
                "GLOBAL_CATALOG_PORT",
                "GLOBAL_CATALOG_DB",
                "GLOBAL_CATALOG_USER",
                "GLOBAL_CATALOG_PASSWORD",
            ]
        );
        assert_eq!(settings.port, 5432);
    }

    #[test]
    fn first_missing_or_empty_setting_is_reported() {
        let mut values = complete(GLOBAL_CATALOG_PREFIX);
        values.insert("GLOBAL_CATALOG_PORT".into(), "  ".into());
        values.remove("GLOBAL_CATALOG_DB");
        let mut observed = Vec::new();

        let error = load_settings_from(GLOBAL_CATALOG_PREFIX, &mut |name| {
            observed.push(name.to_owned());
            values.get(name).cloned()
        })
        .expect_err("an empty port must fail");

        assert_eq!(error.to_string(), "GLOBAL_CATALOG_PORT is missing or empty");
        assert_eq!(observed, ["GLOBAL_CATALOG_HOST", "GLOBAL_CATALOG_PORT"]);
    }

    #[test]
    fn invalid_port_names_the_port_variable_and_stops_loading() {
        let mut values = complete(TENANT_POOL_PREFIX);
        values.insert("TENANT_POOL_PORT".into(), "not-a-port".into());
        let mut observed = Vec::new();

        let error = load_settings_from(TENANT_POOL_PREFIX, &mut |name| {
            observed.push(name.to_owned());
            values.get(name).cloned()
        })
        .expect_err("a non-numeric port must fail");

        assert_eq!(error.to_string(), "TENANT_POOL_PORT is missing or empty");
        assert_eq!(observed, ["TENANT_POOL_HOST", "TENANT_POOL_PORT"]);
    }

    #[test]
    fn both_targets_are_validated_before_the_connection_boundary() {
        let mut values = complete(GLOBAL_CATALOG_PREFIX);
        values.extend(complete(TENANT_POOL_PREFIX));
        values.remove("TENANT_POOL_DB");
        let mut observed = Vec::new();

        let error = load_registry_settings_from(&mut |name| {
            observed.push(name.to_owned());
            values.get(name).cloned()
        })
        .expect_err("the invalid tenant target must reject registry settings");

        assert_eq!(error.to_string(), "TENANT_POOL_DB is missing or empty");
        assert_eq!(
            observed,
            [
                "GLOBAL_CATALOG_HOST",
                "GLOBAL_CATALOG_PORT",
                "GLOBAL_CATALOG_DB",
                "GLOBAL_CATALOG_USER",
                "GLOBAL_CATALOG_PASSWORD",
                "TENANT_POOL_HOST",
                "TENANT_POOL_PORT",
                "TENANT_POOL_DB",
            ]
        );
    }

    #[test]
    fn debug_redacts_the_password() {
        let settings = DbSettings {
            host: "db.internal".into(),
            port: 5432,
            database: "finops".into(),
            user: "finops-user".into(),
            password: "unique-secret-4F7A".into(),
        };

        let rendered = format!("{settings:?}");
        assert!(!rendered.contains("unique-secret-4F7A"));
        assert!(rendered.contains("[REDACTED]"));
    }

    #[test]
    fn connection_url_encodes_credentials_and_database_name() {
        let settings = DbSettings {
            host: "db.internal".into(),
            port: 5432,
            database: "ledger/main".into(),
            user: "user@example.com".into(),
            password: "p@ss/word".into(),
        };

        let url = settings
            .connection_url()
            .expect("settings should form a URL");
        assert_eq!(
            url,
            "postgresql://user%40example.com:p%40ss%2Fword@db.internal:5432/ledger%2Fmain"
        );
    }

    const CREDENTIAL_PROPTEST_CASES: u32 = 1_024;
    const CREDENTIAL_PROPTEST_SEED: u64 = 0x4c45_4447_4553_5339;
    const REDACTION_MARKER: &str = "[REDACTED]";
    const DIAGNOSTIC_HOST: &str = "s9-db.internal.example";
    const DIAGNOSTIC_DATABASE: &str = "s9_finops_catalog";
    const DIAGNOSTIC_USER: &str = "s9-diagnostic-user";
    const DIAGNOSTIC_PORT: u16 = 54_39;

    fn credential_payloads() -> BoxedStrategy<String> {
        let targeted = proptest::sample::select(vec![
            "p@ss://word?role=admin&mode=rw#fragment".to_owned(),
            "'\"`;$%&*()[]{}<>|\\/=?+:,@".to_owned(),
            "line-one\nline-two\r\ntab\tend\0nul".to_owned(),
            "密碼-数据库-κωδικός-пароль-كلمة-السر".to_owned(),
            "emoji-🔐-🗝️-💾-🚫".to_owned(),
            "combining-e\u{301}-a\u{30a}-zalgo\u{300}\u{301}".to_owned(),
            "bidi-\u{202e}terces\u{202c}-zero-width-\u{200b}\u{200d}".to_owned(),
            "percent-%00-%2F-%40-%25-plus+space value".to_owned(),
            "format-{{secret:?}}-{secret:#?}-%s-${SECRET}".to_owned(),
            REDACTION_MARKER.to_owned(),
        ]);
        let metacharacters = proptest::collection::vec(
            proptest::sample::select(
                "!@#$%^&*()[]{}<>;:'\"`|\\/?=+,%\n\r\t\0🔐密碼é\u{301}\u{200b}"
                    .chars()
                    .collect::<Vec<_>>(),
            ),
            1..=96,
        )
        .prop_map(|characters| characters.into_iter().collect::<String>());
        let arbitrary_unicode = proptest::collection::vec(any::<char>(), 1..=96)
            .prop_map(|characters| characters.into_iter().collect::<String>());

        prop_oneof![
            4 => targeted,
            4 => metacharacters,
            2 => arbitrary_unicode,
        ]
        .prop_map(|payload| format!("__S9_SECRET_START__{payload}__S9_SECRET_END__"))
        .boxed()
    }

    fn assert_credentials_never_render(secret: &str) -> Result<(), TestCaseError> {
        let settings = DbSettings {
            host: DIAGNOSTIC_HOST.into(),
            port: DIAGNOSTIC_PORT,
            database: DIAGNOSTIC_DATABASE.into(),
            user: DIAGNOSTIC_USER.into(),
            password: secret.into(),
        };

        // Build an intentionally unsafe connection representation as a canary:
        // the generated credential must really be present (possibly encoded)
        // somewhere before absence from diagnostic representations is useful.
        let connection_url = settings
            .connection_url()
            .expect("generated settings must form a PostgreSQL URL");
        let parsed_url = url::Url::parse(&connection_url)
            .expect("the generated PostgreSQL connection URL must parse");
        let encoded_secret = parsed_url
            .password()
            .expect("the generated non-empty credential must be in the URL");

        prop_assert!(
            !secret.is_empty(),
            "the credential canary must be non-empty"
        );
        prop_assert_ne!(
            secret,
            REDACTION_MARKER,
            "the secret must not equal its replacement"
        );
        prop_assert_ne!(
            encoded_secret,
            REDACTION_MARKER,
            "the encoded canary must not equal its replacement"
        );
        prop_assert!(
            connection_url.contains(encoded_secret),
            "the canary URL does not contain the generated credential; seed=0x{CREDENTIAL_PROPTEST_SEED:016x}; secret={secret:?}"
        );

        let renderings = [
            ("compact Debug", format!("{settings:?}")),
            ("pretty Debug", format!("{settings:#?}")),
            ("Display", format!("{settings}")),
            ("Option Debug", format!("{:?}", Some(&settings))),
            (
                "Result Debug",
                format!("{:?}", Ok::<&DbSettings, &'static str>(&settings)),
            ),
        ];

        for (path, rendered) in renderings {
            prop_assert!(
                !rendered.contains(secret),
                "raw credential leaked through {path}; seed=0x{CREDENTIAL_PROPTEST_SEED:016x}; secret={secret:?}; rendered={rendered:?}"
            );
            prop_assert!(
                !rendered.contains(encoded_secret),
                "URL-encoded credential leaked through {path}; seed=0x{CREDENTIAL_PROPTEST_SEED:016x}; secret={secret:?}; encoded={encoded_secret:?}; rendered={rendered:?}"
            );
            prop_assert!(
                rendered.contains(REDACTION_MARKER),
                "{path} omitted the explicit redaction marker; seed=0x{CREDENTIAL_PROPTEST_SEED:016x}; rendered={rendered:?}"
            );
            prop_assert!(
                rendered.contains(DIAGNOSTIC_HOST),
                "{path} lost the diagnostic host; seed=0x{CREDENTIAL_PROPTEST_SEED:016x}; rendered={rendered:?}"
            );
            prop_assert!(
                rendered.contains(DIAGNOSTIC_DATABASE),
                "{path} lost the diagnostic database; seed=0x{CREDENTIAL_PROPTEST_SEED:016x}; rendered={rendered:?}"
            );
            prop_assert!(
                rendered.contains(DIAGNOSTIC_USER),
                "{path} lost the diagnostic user; seed=0x{CREDENTIAL_PROPTEST_SEED:016x}; rendered={rendered:?}"
            );
            prop_assert!(
                rendered.contains(&DIAGNOSTIC_PORT.to_string()),
                "{path} lost the diagnostic port; seed=0x{CREDENTIAL_PROPTEST_SEED:016x}; rendered={rendered:?}"
            );
        }

        Ok(())
    }

    proptest! {
        #![proptest_config(ProptestConfig {
            cases: CREDENTIAL_PROPTEST_CASES,
            max_shrink_iters: 8_192,
            rng_algorithm: RngAlgorithm::ChaCha,
            rng_seed: RngSeed::Fixed(CREDENTIAL_PROPTEST_SEED),
            .. ProptestConfig::default()
        })]

        /// Feature: unified-rust-backend, Property S9: database credentials
        /// never reach compact/pretty Debug, Display, or nested log-relevant
        /// representations, while non-secret connection identity remains useful.
        ///
        /// The 1,024 deterministic cases use Unicode, control characters, URL,
        /// SQL, shell, and formatting metacharacters. Each case makes 39
        /// assertions and retains a shrunk counterexample on failure.
        ///
        /// **Validates: Requirements 4.4**
        #[test]
        fn credentials_never_reach_rendered_configuration(secret in credential_payloads()) {
            assert_credentials_never_render(&secret)?;
        }
    }
}
