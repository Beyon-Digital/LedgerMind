//! `LM_Backend` binding for the copilot — the sole place dsir's LM is bound.
//!
//! Port of `finops_api.copilot.lm_config` onto dsir. The provider is selected
//! by `COPILOT_LM_PROVIDER`; for `azure_openai` the four `AZURE_OPENAI_*`
//! variables are read verbatim (no credential literal in source) and bound as
//! an OpenAI-compatible endpoint (dsir builder case 1: base_url + api_key +
//! deployment-as-model); for `mock` a scripted, network-free
//! [`dsir::LMClient::Test`] model is injected. Missing/empty required
//! variables fail fast naming the exact variable BEFORE any LM request is
//! issued (Requirement 2.2), and credential values never appear in any Debug
//! or log rendering — parameter names only (Requirement 2.5).

use std::collections::BTreeMap;

use crate::copilot::errors::CopilotConfigError;

/// The environment variable selecting the LM provider.
pub const COPILOT_LM_PROVIDER_ENV: &str = "COPILOT_LM_PROVIDER";

/// The required Azure OpenAI connection variables, read verbatim from env.
pub const AZURE_OPENAI_ENDPOINT_ENV: &str = "AZURE_OPENAI_ENDPOINT";
pub const AZURE_OPENAI_API_KEY_ENV: &str = "AZURE_OPENAI_API_KEY";
pub const AZURE_OPENAI_DEPLOYMENT_ENV: &str = "AZURE_OPENAI_DEPLOYMENT";
pub const AZURE_OPENAI_API_VERSION_ENV: &str = "AZURE_OPENAI_API_VERSION";

/// Ordered variable names for fail-fast validation (`{PREFIX}` order parity).
pub const AZURE_OPENAI_VARS: [&str; 4] = [
    AZURE_OPENAI_ENDPOINT_ENV,
    AZURE_OPENAI_API_KEY_ENV,
    AZURE_OPENAI_DEPLOYMENT_ENV,
    AZURE_OPENAI_API_VERSION_ENV,
];

pub const PROVIDER_AZURE_OPENAI: &str = "azure_openai";
pub const PROVIDER_MOCK: &str = "mock";
/// Hosted LedgerMind cloud inference — the only provider that talks to the
/// network in local mode. OpenAI-compatible; credentials arrive via
/// `LEDGERMIND_CLOUD_*` env or the persisted `cloud-session.json`.
pub const PROVIDER_HOSTED: &str = "hosted";

/// Hosted-provider parameter keys inside [`LMSettings::params`].
pub const HOSTED_BASE_URL: &str = "LEDGERMIND_CLOUD_LM_BASE_URL";
pub const HOSTED_MODEL: &str = "LEDGERMIND_CLOUD_MODEL";
pub const HOSTED_TOKEN: &str = "LEDGERMIND_CLOUD_TOKEN";

/// Build settings for the hosted provider directly (local cloud-connect
/// path). `base_url`/`model` carry their caller-resolved defaults; the
/// token is the cloud session's access token used as the bearer.
pub fn hosted_settings(
    base_url: impl Into<String>,
    model: impl Into<String>,
    token: impl Into<String>,
) -> LMSettings {
    let mut params = BTreeMap::new();
    params.insert(HOSTED_BASE_URL.to_string(), base_url.into());
    params.insert(HOSTED_MODEL.to_string(), model.into());
    params.insert(HOSTED_TOKEN.to_string(), token.into());
    LMSettings {
        provider: PROVIDER_HOSTED.to_string(),
        params,
    }
}

/// An immutable snapshot of the resolved LM configuration.
///
/// Every `params` value is a credential: the Debug rendering lists parameter
/// NAMES only so no value can reach a log, trace, or record through an
/// accidental format (Requirement 2.5).
#[derive(Clone, PartialEq, Eq)]
pub struct LMSettings {
    pub provider: String,
    pub params: BTreeMap<String, String>,
}

impl std::fmt::Debug for LMSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut names = self.params.keys().collect::<Vec<_>>();
        names.sort();
        f.debug_struct("LMSettings")
            .field("provider", &self.provider)
            .field("params_keys", &names)
            .finish()
    }
}

impl LMSettings {
    /// Read one credential from settings by its environment-variable name.
    pub fn param(&self, name: &str) -> Option<&str> {
        self.params.get(name).map(String::as_str)
    }
}

/// Resolve [`LMSettings`] from the process environment, failing fast.
///
/// The first absent or empty required variable raises
/// [`CopilotConfigError`] naming it exactly; no request is issued.
pub fn load_lm_settings() -> Result<LMSettings, CopilotConfigError> {
    let provider = std::env::var(COPILOT_LM_PROVIDER_ENV).unwrap_or_default();
    if provider.is_empty() {
        return Err(CopilotConfigError::new(COPILOT_LM_PROVIDER_ENV));
    }

    if provider == PROVIDER_AZURE_OPENAI {
        let mut params = BTreeMap::new();
        for name in AZURE_OPENAI_VARS {
            let value = std::env::var(name).unwrap_or_default();
            if value.is_empty() {
                return Err(CopilotConfigError::new(name));
            }
            params.insert(name.to_string(), value);
        }
        return Ok(LMSettings {
            provider: PROVIDER_AZURE_OPENAI.to_string(),
            params,
        });
    }

    if provider == PROVIDER_MOCK {
        return Ok(LMSettings {
            provider: PROVIDER_MOCK.to_string(),
            params: BTreeMap::new(),
        });
    }

    if provider == PROVIDER_HOSTED {
        // Base URL is required; the token resolves from env directly or a
        // token file (the local runtime exports LEDGERMIND_CLOUD_TOKEN_FILE
        // pointing at the persisted session when one exists).
        let base_url = std::env::var(HOSTED_BASE_URL).unwrap_or_default();
        if base_url.is_empty() {
            return Err(CopilotConfigError::new(HOSTED_BASE_URL));
        }
        let token = std::env::var(HOSTED_TOKEN)
            .ok()
            .filter(|t| !t.trim().is_empty())
            .or_else(|| {
                std::env::var("LEDGERMIND_CLOUD_TOKEN_FILE")
                    .ok()
                    .and_then(|path| std::fs::read_to_string(path).ok())
                    .map(|t| t.trim().to_string())
                    .filter(|t| !t.is_empty())
            })
            .ok_or_else(|| CopilotConfigError::new(HOSTED_TOKEN))?;
        return Ok(hosted_settings(
            base_url,
            std::env::var(HOSTED_MODEL)
                .ok()
                .filter(|m| !m.trim().is_empty())
                .unwrap_or_else(|| "ledgermind-copilot".to_string()),
            token,
        ));
    }

    // Unrecognized provider: the provider variable itself is the offender.
    Err(CopilotConfigError::new(COPILOT_LM_PROVIDER_ENV))
}

/// Build the dsir [`dsir::LM`] for `settings` WITHOUT installing it globally.
///
/// `azure_openai` maps onto dsir builder case 1 (OpenAI-compatible with auth):
/// base_url = endpoint, api_key, model = deployment. `mock` injects a scripted
/// network-free [`dsir::TestCompletionModel`] through dsir's public
/// `LM::with_client` seam. Neither path performs network I/O at construction.
pub async fn build_lm(settings: &LMSettings) -> Result<dsir::LM, CopilotConfigError> {
    match settings.provider.as_str() {
        PROVIDER_MOCK => {
            // Case-1 build against an unreachable local endpoint constructs an
            // idle HTTP client with NO env dependency and issues NO request;
            // with_client then swaps in the scripted network-free Test model.
            let base = dsir::LM::builder()
                .base_url("http://127.0.0.1:9".to_string())
                .api_key("unused".to_string())
                .build()
                .await
                .map_err(|_| CopilotConfigError::new(COPILOT_LM_PROVIDER_ENV))?;
            base.with_client(dsir::LMClient::Test(dsir::TestCompletionModel::new([])))
                .await
                .map_err(|_| CopilotConfigError::new(COPILOT_LM_PROVIDER_ENV))
        }
        PROVIDER_AZURE_OPENAI => {
            // load_lm_settings guarantees all four are present; defensive
            // naming keeps a direct-construction misuse diagnosable.
            let endpoint = settings
                .param(AZURE_OPENAI_ENDPOINT_ENV)
                .ok_or_else(|| CopilotConfigError::new(AZURE_OPENAI_ENDPOINT_ENV))?;
            let api_key = settings
                .param(AZURE_OPENAI_API_KEY_ENV)
                .ok_or_else(|| CopilotConfigError::new(AZURE_OPENAI_API_KEY_ENV))?;
            let deployment = settings
                .param(AZURE_OPENAI_DEPLOYMENT_ENV)
                .ok_or_else(|| CopilotConfigError::new(AZURE_OPENAI_DEPLOYMENT_ENV))?;
            let _api_version = settings
                .param(AZURE_OPENAI_API_VERSION_ENV)
                .ok_or_else(|| CopilotConfigError::new(AZURE_OPENAI_API_VERSION_ENV))?;
            dsir::LM::builder()
                .base_url(endpoint.to_string())
                .api_key(api_key.to_string())
                .model(deployment.to_string())
                .build()
                .await
                .map_err(|_| CopilotConfigError::new(COPILOT_LM_PROVIDER_ENV))
        }
        PROVIDER_HOSTED => {
            let endpoint = settings
                .param(HOSTED_BASE_URL)
                .ok_or_else(|| CopilotConfigError::new(HOSTED_BASE_URL))?;
            let token = settings
                .param(HOSTED_TOKEN)
                .ok_or_else(|| CopilotConfigError::new(HOSTED_TOKEN))?;
            let model = settings
                .param(HOSTED_MODEL)
                .ok_or_else(|| CopilotConfigError::new(HOSTED_MODEL))?;
            dsir::LM::builder()
                .base_url(endpoint.to_string())
                .api_key(token.to_string())
                .model(model.to_string())
                .build()
                .await
                .map_err(|_| CopilotConfigError::new(COPILOT_LM_PROVIDER_ENV))
        }
        _ => Err(CopilotConfigError::new(COPILOT_LM_PROVIDER_ENV)),
    }
}

/// The model ids this provider advertises — the same list `GET
/// /api/v1/copilot/models` returns, and the allowlist a run's `model_id`
/// must belong to (otherwise a caller could point inference at an arbitrary
/// azure deployment / hosted model by name).
pub fn catalog_model_ids(settings: &LMSettings) -> Vec<String> {
    match settings.provider.as_str() {
        PROVIDER_MOCK => vec!["openai:gpt-4o-mini".to_string()],
        PROVIDER_AZURE_OPENAI => settings
            .param(AZURE_OPENAI_DEPLOYMENT_ENV)
            .map(|s| s.to_string())
            .into_iter()
            .collect(),
        PROVIDER_HOSTED => settings
            .param(HOSTED_MODEL)
            .map(|s| s.to_string())
            .into_iter()
            .collect(),
        _ => vec![],
    }
}

/// Build the LM honoring a per-request model override: the run's recorded
/// `model_id` selects the deployment/model on providers that accept one
/// (azure_openai → deployment, hosted → model). `mock` ignores the override
/// (the scripted model is content-driven).
pub async fn build_lm_for_model(
    settings: &LMSettings,
    model_id: Option<&str>,
) -> Result<dsir::LM, CopilotConfigError> {
    let model_id = model_id.filter(|m| !m.trim().is_empty());
    match (settings.provider.as_str(), model_id) {
        (PROVIDER_AZURE_OPENAI, Some(m)) => {
            let mut overridden = settings.clone();
            overridden
                .params
                .insert(AZURE_OPENAI_DEPLOYMENT_ENV.to_string(), m.to_string());
            build_lm(&overridden).await
        }
        (PROVIDER_HOSTED, Some(m)) => {
            let mut overridden = settings.clone();
            overridden
                .params
                .insert(HOSTED_MODEL.to_string(), m.to_string());
            build_lm(&overridden).await
        }
        _ => build_lm(settings).await,
    }
}

/// Bind the LM described by `settings` as the process-wide default
/// (`configure(lm, ChatAdapter)`), returning whether the bind succeeded.
pub async fn configure_lm(settings: &LMSettings) -> bool {
    match build_lm(settings).await {
        Ok(lm) => {
            dsir::configure(lm, dsir::ChatAdapter);
            true
        }
        Err(_) => false,
    }
}

/// Remove the process-wide LM binding entirely. Local-mode cloud disconnect
/// uses this so a previously connected hosted session stops serving
/// inference immediately instead of lingering until restart.
pub fn unbind_lm() {
    *dsir::GLOBAL_SETTINGS
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
}

/// True when a process-wide LM is bound (dsir `GLOBAL_SETTINGS` non-empty).
/// dsir module `forward` calls panic on an empty binding; capability handlers
/// check this first so an unbound LM surfaces an error instead of aborting
/// the request task.
pub fn lm_bound() -> bool {
    dsir::GLOBAL_SETTINGS
        .read()
        .map(|guard| guard.is_some())
        .unwrap_or(false)
}

/// Startup bind: configure from env when valid; absent/invalid configuration
/// is non-fatal here (mirrors the reference engine construction posture) —
/// copilot fields then surface an internal error instead of issuing requests.
pub async fn bind_from_env_lenient() -> bool {
    match load_lm_settings() {
        Ok(settings) => configure_lm(&settings).await,
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn config() -> ProptestConfig {
        ProptestConfig::with_cases(256)
    }

    /// Serializes tests that touch the COPILOT_LM_*/AZURE_OPENAI_* env
    /// namespace (module-local; disjoint from other suites' variables).
    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn env_lock() -> std::sync::MutexGuard<'static, ()> {
        ENV_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn clear_env() {
        for name in [
            COPILOT_LM_PROVIDER_ENV,
            AZURE_OPENAI_ENDPOINT_ENV,
            AZURE_OPENAI_API_KEY_ENV,
            AZURE_OPENAI_DEPLOYMENT_ENV,
            AZURE_OPENAI_API_VERSION_ENV,
        ] {
            std::env::remove_var(name);
        }
    }

    #[tokio::test]
    async fn mock_provider_binds_network_free_test_client() {
        let settings = LMSettings {
            provider: PROVIDER_MOCK.to_string(),
            params: BTreeMap::new(),
        };
        let lm = build_lm(&settings).await.expect("mock binds");
        // Built WITHOUT any provider credentials/env: construction performs
        // no I/O and the injected Test client serves scripts only.
        assert_eq!(lm.model, "openai:gpt-4o-mini");
    }

    #[tokio::test]
    async fn azure_provider_builds_case1_openai_compatible_client() {
        let params = BTreeMap::from([
            (
                AZURE_OPENAI_ENDPOINT_ENV.to_string(),
                "https://acct.example/openai/v1".to_string(),
            ),
            (
                AZURE_OPENAI_API_KEY_ENV.to_string(),
                "test-key-value".to_string(),
            ),
            (
                AZURE_OPENAI_DEPLOYMENT_ENV.to_string(),
                "deploy-x".to_string(),
            ),
            (
                AZURE_OPENAI_API_VERSION_ENV.to_string(),
                "2024-10-21".to_string(),
            ),
        ]);
        let settings = LMSettings {
            provider: PROVIDER_AZURE_OPENAI.to_string(),
            params,
        };
        let lm = build_lm(&settings).await.expect("azure binds");
        // Case-1 shape: endpoint + key carried, deployment becomes the model.
        assert_eq!(
            lm.base_url.as_deref(),
            Some("https://acct.example/openai/v1")
        );
        assert_eq!(lm.model, "deploy-x");
    }

    #[test]
    fn settings_debug_never_renders_credential_values() {
        let params = BTreeMap::from([
            (
                AZURE_OPENAI_API_KEY_ENV.to_string(),
                "super-secret-key".to_string(),
            ),
            (
                AZURE_OPENAI_ENDPOINT_ENV.to_string(),
                "https://acct.example".to_string(),
            ),
        ]);
        let settings = LMSettings {
            provider: PROVIDER_AZURE_OPENAI.to_string(),
            params,
        };
        let rendered = format!("{settings:?}");
        assert!(rendered.contains("params_keys"), "{rendered}");
        assert!(!rendered.contains("super-secret-key"), "{rendered}");
    }

    // Property 18 (config half): the loader returns EXACT environment values;
    // removing or emptying any single required variable errors naming exactly
    // that variable before any request can be issued; an unknown provider
    // names the provider variable itself.
    // Validates: Requirements 2.2, 2.3
    proptest! {
        #![proptest_config(config())]

        #[test]
        fn azure_settings_carry_exact_values_and_fail_fast(
            endpoint in "https://[a-z]{3,12}\\.example\\.com/openai/v1",
            api_key in "[A-Za-z0-9]{8,32}",
            deployment in "[a-z0-9-]{3,20}",
            api_version in "[0-9]{4}-[0-9]{2}-[0-9]{2}",
            victim_idx in 0usize..5usize,
            blank_not_removed in proptest::bool::ANY,
        ) {
            let _guard = env_lock();
            clear_env();

            let victims = [
                COPILOT_LM_PROVIDER_ENV,
                AZURE_OPENAI_ENDPOINT_ENV,
                AZURE_OPENAI_API_KEY_ENV,
                AZURE_OPENAI_DEPLOYMENT_ENV,
                AZURE_OPENAI_API_VERSION_ENV,
            ];

            // Complete map ⇒ exact values round-trip into settings.
            std::env::set_var(COPILOT_LM_PROVIDER_ENV, PROVIDER_AZURE_OPENAI);
            std::env::set_var(AZURE_OPENAI_ENDPOINT_ENV, endpoint.clone());
            std::env::set_var(AZURE_OPENAI_API_KEY_ENV, api_key.clone());
            std::env::set_var(AZURE_OPENAI_DEPLOYMENT_ENV, deployment.clone());
            std::env::set_var(AZURE_OPENAI_API_VERSION_ENV, api_version.clone());
            let ok = load_lm_settings().expect("complete config");
            prop_assert_eq!(ok.param(AZURE_OPENAI_ENDPOINT_ENV), Some(endpoint.as_str()));
            prop_assert_eq!(ok.param(AZURE_OPENAI_API_KEY_ENV), Some(api_key.as_str()));
            prop_assert_eq!(ok.param(AZURE_OPENAI_DEPLOYMENT_ENV), Some(deployment.as_str()));
            prop_assert_eq!(ok.param(AZURE_OPENAI_API_VERSION_ENV), Some(api_version.as_str()));

            // Remove (or blank) ONE victim ⇒ error names exactly that var.
            let victim = victims[victim_idx];
            if blank_not_removed {
                std::env::set_var(victim, "");
            } else {
                std::env::remove_var(victim);
            }
            let err = load_lm_settings().unwrap_err();
            prop_assert_eq!(err.to_string(), format!("{victim} is missing or empty"));
            prop_assert_eq!(err.variable_name, victim);
        }

        #[test]
        fn unknown_provider_names_the_provider_variable(
            bogus in "[a-z_]{2,20}",
        ) {
            prop_assume!(
                bogus != PROVIDER_AZURE_OPENAI && bogus != PROVIDER_MOCK && bogus != PROVIDER_HOSTED
            );
            let _guard = env_lock();
            clear_env();
            std::env::set_var(COPILOT_LM_PROVIDER_ENV, bogus);
            let err = load_lm_settings().unwrap_err();
            prop_assert_eq!(err.variable_name, COPILOT_LM_PROVIDER_ENV);

            // Absent provider fails the same way.
            clear_env();
            let err = load_lm_settings().unwrap_err();
            prop_assert_eq!(err.variable_name, COPILOT_LM_PROVIDER_ENV);
        }
    }
}
