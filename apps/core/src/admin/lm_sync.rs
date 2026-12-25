//! Keeps every backend process on the admin-managed default AI provider.
//!
//! Precedence is DB default > environment > unbound. `core` and `core-worker`
//! both run [`spawn_platform_lm_sync`], which polls `global_catalog.ai_providers`
//! and re-binds the process-wide LM (`set_platform_lm_settings` +
//! `configure_lm`) when the default row changes, so a change made on any
//! replica reaches every other process without a restart. A fresh install with
//! an empty registry is seeded once from the environment
//! ([`seed_from_env_if_empty`]) so the admin panel shows what is in use.
//!
//! Nothing here logs credentials: only provider codes and error classes.

use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use sea_orm::{ConnectionTrait, Value};
use serde_json::json;
use tokio::task::JoinHandle;
use uuid::Uuid;

use super::{
    crypto::{self, SecretBox},
    error::AdminError,
    providers::{self, ProviderRow, PROVIDER_COLUMNS},
    sql,
};
use crate::{
    copilot::lm::{self, LMSettings},
    db::DbRegistry,
};

/// Env var overriding the poll interval, in seconds.
pub const REFRESH_SECS_ENV: &str = "ADMIN_PROVIDER_REFRESH_SECS";
const DEFAULT_REFRESH_SECS: u64 = 15;
const MIN_REFRESH_SECS: u64 = 5;
const MAX_REFRESH_SECS: u64 = 300;

/// Code of the provider row seeded from the environment.
pub const SEED_CODE: &str = "env-default";
const SEED_LABEL: &str = "Imported from environment";
const SEED_ACTOR: &str = "system:bootstrap";
const SEED_ACTION: &str = "ai_provider.seed_from_env";

// --- change detection --------------------------------------------------------

/// Identifies one version of the default provider row. Any admin edit bumps
/// `updated_at`, so an unchanged stamp means the applied binding is current.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stamp {
    pub id: Uuid,
    pub updated_at: DateTime<Utc>,
    pub enabled: bool,
    pub is_default: bool,
    /// The wire API is part of the stamp so a process never keeps speaking the
    /// previous protocol after the row changed (even if `updated_at` were not
    /// bumped by whatever wrote it).
    pub wire_api: String,
}

impl Stamp {
    fn of(row: &ProviderRow) -> Self {
        Stamp {
            id: row.id,
            updated_at: row.updated_at,
            enabled: row.enabled,
            is_default: row.is_default,
            wire_api: row.wire_api.clone(),
        }
    }
}

/// What a refresh tick must do given the current and last-applied stamps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Nothing changed (or there never was a DB default): leave the binding.
    Nothing,
    /// A new or modified default exists: bind it.
    Apply,
    /// The DB default disappeared: drop it and fall back to the environment.
    Clear,
}

pub fn decide(current: Option<&Stamp>, last_applied: Option<&Stamp>) -> Decision {
    match (current, last_applied) {
        (None, None) => Decision::Nothing,
        (None, Some(_)) => Decision::Clear,
        (Some(now), Some(prev)) if now == prev => Decision::Nothing,
        (Some(_), _) => Decision::Apply,
    }
}

/// The stamp to remember after acting on `decision`. A failed apply keeps the
/// previous stamp so the previous binding stays in force and the next tick
/// retries.
pub fn next_stamp(
    decision: Decision,
    applied: bool,
    current: Option<Stamp>,
    last_applied: Option<Stamp>,
) -> Option<Stamp> {
    match decision {
        Decision::Nothing => last_applied,
        Decision::Clear => None,
        Decision::Apply if applied => current,
        Decision::Apply => last_applied,
    }
}

/// Result of one refresh tick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Unchanged,
    Applied {
        code: String,
    },
    Cleared {
        env_bound: bool,
    },
    /// The new default could not be built (for example `ADMIN_SECRETS_KEY` is
    /// missing); the previous binding is kept and the next tick retries.
    Deferred {
        code: String,
    },
}

/// Operator-safe rendering of an admin error (the `Internal` detail is driver
/// or config text only, never request secrets).
fn describe(error: &AdminError) -> String {
    match error {
        AdminError::Internal(detail) => detail.clone(),
        other => other.to_string(),
    }
}

/// Re-read the enabled default provider and re-bind this process if it changed.
///
/// Errors are database errors only; a provider that cannot be decrypted or
/// built is reported as [`Outcome::Deferred`] with a warning that carries no
/// secret material.
pub async fn refresh_platform_default(
    registry: &DbRegistry,
    last_applied: &mut Option<Stamp>,
) -> Result<Outcome, AdminError> {
    let row = registry
        .catalog
        .query_one(sql::stmt(
            format!(
                "SELECT {PROVIDER_COLUMNS} FROM global_catalog.ai_providers \
                 WHERE is_default AND enabled LIMIT 1"
            ),
            vec![],
        ))
        .await?;
    let provider = row.as_ref().map(ProviderRow::from_row).transpose()?;
    let current = provider.as_ref().map(Stamp::of);
    let decision = decide(current.as_ref(), last_applied.as_ref());

    match decision {
        Decision::Nothing => Ok(Outcome::Unchanged),
        Decision::Clear => {
            lm::set_platform_lm_settings(None);
            let env_bound = lm::bind_from_env_lenient().await;
            if !env_bound {
                lm::unbind_lm();
            }
            *last_applied = next_stamp(decision, true, current, last_applied.take());
            tracing::info!(env_bound, "platform AI provider cleared; using environment");
            Ok(Outcome::Cleared { env_bound })
        }
        Decision::Apply => {
            let provider = provider
                .ok_or_else(|| AdminError::Internal("default provider row vanished".into()))?;
            let code = provider.code.clone();
            match build_for_apply(&provider).await {
                Ok(settings) => {
                    let bound = providers::apply_default(settings).await;
                    *last_applied = next_stamp(decision, bound, current, last_applied.take());
                    if bound {
                        tracing::info!(code = %code, "platform AI provider changed");
                        Ok(Outcome::Applied { code })
                    } else {
                        tracing::warn!(code = %code, "platform AI provider did not bind; keeping the previous binding");
                        Ok(Outcome::Deferred { code })
                    }
                }
                Err(error) => {
                    tracing::warn!(
                        code = %code,
                        error = %describe(&error),
                        "platform AI provider not applied; keeping the previous binding and retrying"
                    );
                    *last_applied = next_stamp(decision, false, current, last_applied.take());
                    Ok(Outcome::Deferred { code })
                }
            }
        }
    }
}

/// Decrypt and validate the row before touching any process-wide state.
async fn build_for_apply(provider: &ProviderRow) -> Result<LMSettings, AdminError> {
    let (settings, _secret) = providers::settings_from_row(provider)?;
    lm::build_lm(&settings)
        .await
        .map_err(|_| AdminError::invalid("the provider configuration cannot be built"))?;
    Ok(settings)
}

/// One refresh that never fails the caller: errors are logged.
pub async fn sync_once(registry: &DbRegistry, last_applied: &mut Option<Stamp>) {
    if let Err(error) = refresh_platform_default(registry, last_applied).await {
        tracing::warn!(error = %describe(&error), "platform AI provider refresh failed; will retry");
    }
}

/// Poll interval from the raw env value: default 15s, clamped to 5..=300s.
pub fn refresh_interval(raw: Option<&str>) -> Duration {
    let secs = raw
        .and_then(|value| value.trim().parse::<u64>().ok())
        .unwrap_or(DEFAULT_REFRESH_SECS)
        .clamp(MIN_REFRESH_SECS, MAX_REFRESH_SECS);
    Duration::from_secs(secs)
}

/// Poll the registry for the life of the process. Errors are logged and the
/// loop continues. The task is detached; it ends with the runtime on exit.
pub fn spawn_platform_lm_sync(registry: Arc<DbRegistry>) -> JoinHandle<()> {
    spawn_platform_lm_sync_from(registry, None)
}

/// As [`spawn_platform_lm_sync`], continuing from the stamp a prior synchronous
/// refresh already applied (so the first tick does not re-bind).
pub fn spawn_platform_lm_sync_from(
    registry: Arc<DbRegistry>,
    initial: Option<Stamp>,
) -> JoinHandle<()> {
    let period = refresh_interval(std::env::var(REFRESH_SECS_ENV).ok().as_deref());
    tokio::spawn(async move {
        // A rotated master key: move stored keys onto it so the old one can be removed.
        if std::env::var(super::crypto::PREVIOUS_SECRETS_KEY_ENV).is_ok() {
            match super::providers::reseal_with_current_key(&registry).await {
                Ok(count) => tracing::info!(count, "re-sealed provider keys with the current key"),
                Err(error) => tracing::error!(%error, "could not re-seal provider keys"),
            }
            match crate::ai_records::keys::reseal_with_current_key(&registry).await {
                Ok(count) => {
                    tracing::info!(count, "re-sealed AI record keys with the current key");
                }
                Err(error) => tracing::error!(%error, "could not re-seal AI record keys"),
            }
            match super::settings::reseal_with_current_key(&registry).await {
                Ok(count) => tracing::info!(count, "re-sealed settings with the current key"),
                Err(error) => tracing::error!(%error, "could not re-seal settings"),
            }
        }
        let mut last_applied = initial;
        let mut ticker = tokio::time::interval(period);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            // The first tick completes immediately.
            ticker.tick().await;
            sync_once(&registry, &mut last_applied).await;
            super::settings::refresh_cache(&registry).await;
        }
    })
}

// --- seeding -----------------------------------------------------------------

/// The provider row derived from the environment LM configuration.
pub struct SeedPlan {
    pub kind: &'static str,
    pub endpoint: Option<String>,
    pub deployment: Option<String>,
    pub api_version: Option<String>,
    pub model_ids: Vec<String>,
    pub api_key: Option<String>,
    /// From `COPILOT_LM_WIRE_API`; `chat_completions` unless the env says so.
    pub wire_api: lm::WireApi,
}

impl std::fmt::Debug for SeedPlan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SeedPlan")
            .field("kind", &self.kind)
            .field("endpoint", &self.endpoint)
            .field("deployment", &self.deployment)
            .field("model_ids", &self.model_ids)
            .field("wire_api", &self.wire_api)
            .field("has_api_key", &self.api_key.is_some())
            .finish()
    }
}

/// Map the env-derived LM settings onto a registry row:
/// `azure_openai` -> `azure_openai`, `mock` -> `mock`, `hosted` -> `openai`.
/// The error is a static reason with no configuration values in it.
pub fn seed_plan(settings: &LMSettings) -> Result<SeedPlan, &'static str> {
    let param = |name: &str| settings.param(name).map(str::to_string);
    let (kind, endpoint, deployment, api_version, model_ids, api_key) =
        match settings.provider.as_str() {
            lm::PROVIDER_MOCK => ("mock", None, None, None, Vec::new(), None),
            lm::PROVIDER_AZURE_OPENAI => {
                let deployment = param(lm::AZURE_OPENAI_DEPLOYMENT_ENV);
                (
                    "azure_openai",
                    param(lm::AZURE_OPENAI_ENDPOINT_ENV),
                    deployment.clone(),
                    param(lm::AZURE_OPENAI_API_VERSION_ENV),
                    deployment.into_iter().collect(),
                    param(lm::AZURE_OPENAI_API_KEY_ENV),
                )
            }
            lm::PROVIDER_HOSTED => (
                "openai",
                param(lm::HOSTED_BASE_URL),
                None,
                None,
                param(lm::HOSTED_MODEL).into_iter().collect(),
                param(lm::HOSTED_TOKEN),
            ),
            _ => return Err("the environment provider has no registry equivalent"),
        };
    let fields = providers::normalize(
        kind,
        endpoint.as_deref(),
        deployment.as_deref(),
        api_version.as_deref(),
        &model_ids,
    )
    .map_err(|_| "the environment provider settings are not valid registry values")?;
    let api_key = match (kind, api_key) {
        ("mock", _) => None,
        (_, Some(key)) => Some(
            providers::clean_api_key(&key).map_err(|_| "the environment API key is not usable")?,
        ),
        (_, None) => return Err("the environment provider has no API key"),
    };
    Ok(SeedPlan {
        kind,
        endpoint: fields.endpoint,
        deployment: fields.deployment,
        api_version: fields.api_version,
        model_ids: fields.model_ids,
        api_key,
        wire_api: if kind == "mock" {
            lm::WireApi::ChatCompletions
        } else {
            settings.wire_api()
        },
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeedOutcome {
    Seeded,
    /// The registry already has rows (or another replica seeded first).
    AlreadyPopulated,
    /// No valid environment LM configuration to import.
    EnvNotConfigured,
    /// The key would have to be stored but `ADMIN_SECRETS_KEY` is unusable.
    SkippedNoSecretKey,
    /// The environment provider cannot be expressed as a registry row.
    SkippedInvalid,
    Failed,
}

/// Import the environment LM configuration as the default provider when the
/// registry is empty. Safe across replicas starting together: the count check
/// and the insert are one statement guarded by the unique `code` index, so at
/// most one row is ever created. Never stores a plaintext key and never fatal.
pub async fn seed_from_env_if_empty(registry: &DbRegistry) -> SeedOutcome {
    let Ok(settings) = lm::load_lm_settings() else {
        return SeedOutcome::EnvNotConfigured;
    };
    match seed(registry, &settings).await {
        Ok(outcome) => outcome,
        Err(error) => {
            tracing::warn!(error = %describe(&error), "could not seed the AI provider registry from the environment");
            SeedOutcome::Failed
        }
    }
}

async fn seed(registry: &DbRegistry, settings: &LMSettings) -> Result<SeedOutcome, AdminError> {
    // Cheap pre-check so restarts neither build nor seal anything.
    let existing = registry
        .catalog
        .query_one(sql::stmt(
            "SELECT COUNT(*)::bigint AS n FROM global_catalog.ai_providers",
            vec![],
        ))
        .await?
        .map(|row| sql::get::<i64>(&row, "n"))
        .transpose()?
        .unwrap_or(0);
    if existing > 0 {
        return Ok(SeedOutcome::AlreadyPopulated);
    }
    let plan = match seed_plan(settings) {
        Ok(plan) => plan,
        Err(reason) => {
            tracing::warn!(
                reason,
                "AI provider registry not seeded from the environment"
            );
            return Ok(SeedOutcome::SkippedInvalid);
        }
    };

    let id = Uuid::new_v4();
    let sealed = match plan.api_key.as_deref() {
        Some(key) => match SecretBox::from_env() {
            Ok(secrets) => Some((secrets.seal(id.as_bytes(), key)?, crypto::hint_for(key))),
            Err(_) => {
                tracing::warn!(
                    kind = plan.kind,
                    "AI provider registry not seeded: the environment provider has an API key \
                     but ADMIN_SECRETS_KEY is not configured"
                );
                return Ok(SeedOutcome::SkippedNoSecretKey);
            }
        },
        None => None,
    };
    let (ciphertext, nonce, hint) = match &sealed {
        Some((sealed, hint)) => (
            Some(sealed.ciphertext.clone()),
            Some(sealed.nonce.clone()),
            hint.clone(),
        ),
        None => (None, None, None),
    };
    let payload = json!({
        "code": SEED_CODE,
        "kind": plan.kind,
        "endpoint": plan.endpoint,
        "deployment": plan.deployment,
        "model_ids": plan.model_ids,
        "wire_api": plan.wire_api.as_str(),
        "key_stored": sealed.is_some(),
    });

    // One statement: the NOT EXISTS guard plus ON CONFLICT DO NOTHING (unique
    // `code` and single-default indexes) make concurrent seeders insert at
    // most one row; the audit row is written only when the provider was.
    let result = registry
        .catalog
        .execute(sql::stmt(
            format!(
                "WITH ins AS ( \
                   INSERT INTO global_catalog.ai_providers \
                     (id, code, kind, label, endpoint, deployment, api_version, model_ids, \
                      enabled, is_default, secret_ciphertext, secret_nonce, secret_hint, \
                      wire_api) \
                   SELECT $1::uuid, '{SEED_CODE}', $2::text, '{SEED_LABEL}', $3::text, $4::text, \
                          $5::text, $6::text[], TRUE, TRUE, $7::bytea, $8::bytea, $9::text, \
                          $12::text \
                   WHERE NOT EXISTS (SELECT 1 FROM global_catalog.ai_providers) \
                   ON CONFLICT DO NOTHING \
                   RETURNING id \
                 ) \
                 INSERT INTO global_catalog.admin_audit_log \
                   (id, actor_id, action, target_type, target_id, payload) \
                 SELECT $10::uuid, '{SEED_ACTOR}', '{SEED_ACTION}', 'ai_provider', \
                        ins.id::text, $11::jsonb FROM ins"
            ),
            vec![
                Value::from(id.to_string()),
                Value::from(plan.kind.to_string()),
                Value::from(plan.endpoint.clone()),
                Value::from(plan.deployment.clone()),
                Value::from(plan.api_version.clone()),
                Value::from(plan.model_ids.clone()),
                Value::from(ciphertext),
                Value::from(nonce),
                Value::from(hint),
                Value::from(Uuid::new_v4().to_string()),
                Value::from(payload.to_string()),
                Value::from(plan.wire_api.as_str().to_string()),
            ],
        ))
        .await?;
    if result.rows_affected() == 1 {
        tracing::info!(
            code = SEED_CODE,
            kind = plan.kind,
            "AI provider registry seeded from the environment"
        );
        Ok(SeedOutcome::Seeded)
    } else {
        Ok(SeedOutcome::AlreadyPopulated)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    fn stamp(n: u128, secs: i64, enabled: bool, is_default: bool) -> Stamp {
        Stamp {
            id: Uuid::from_u128(n),
            updated_at: DateTime::<Utc>::from_timestamp(secs, 0).unwrap(),
            enabled,
            is_default,
            wire_api: "chat_completions".to_string(),
        }
    }

    #[test]
    fn wire_api_change_alone_reapplies() {
        let prev = stamp(1, 100, true, true);
        let mut changed = prev.clone();
        changed.wire_api = "responses".to_string();
        assert_eq!(decide(Some(&changed), Some(&prev)), Decision::Apply);
        assert_eq!(
            decide(Some(&changed), Some(&changed.clone())),
            Decision::Nothing
        );
    }

    #[test]
    fn no_default_and_none_applied_does_nothing() {
        assert_eq!(decide(None, None), Decision::Nothing);
    }

    #[test]
    fn first_default_is_applied() {
        let now = stamp(1, 100, true, true);
        assert_eq!(decide(Some(&now), None), Decision::Apply);
    }

    #[test]
    fn unchanged_stamp_is_skipped() {
        let a = stamp(1, 100, true, true);
        assert_eq!(decide(Some(&a), Some(&a.clone())), Decision::Nothing);
    }

    #[test]
    fn any_stamp_field_change_reapplies() {
        let prev = stamp(1, 100, true, true);
        assert_eq!(
            decide(Some(&stamp(2, 100, true, true)), Some(&prev)),
            Decision::Apply
        );
        assert_eq!(
            decide(Some(&stamp(1, 101, true, true)), Some(&prev)),
            Decision::Apply
        );
        assert_eq!(
            decide(Some(&stamp(1, 100, false, true)), Some(&prev)),
            Decision::Apply
        );
        assert_eq!(
            decide(Some(&stamp(1, 100, true, false)), Some(&prev)),
            Decision::Apply
        );
    }

    #[test]
    fn vanished_default_clears_only_if_one_was_applied() {
        let prev = stamp(1, 100, true, true);
        assert_eq!(decide(None, Some(&prev)), Decision::Clear);
        assert_eq!(decide(None, None), Decision::Nothing);
    }

    #[test]
    fn stamp_bookkeeping_keeps_previous_on_failed_apply() {
        let prev = stamp(1, 100, true, true);
        let cur = stamp(2, 200, true, true);
        // Success adopts the new stamp.
        assert_eq!(
            next_stamp(Decision::Apply, true, Some(cur.clone()), Some(prev.clone())),
            Some(cur.clone())
        );
        // Failure (bad/missing key) keeps the old stamp so the old binding
        // stays and the next tick retries.
        assert_eq!(
            next_stamp(
                Decision::Apply,
                false,
                Some(cur.clone()),
                Some(prev.clone())
            ),
            Some(prev.clone())
        );
        assert_eq!(
            next_stamp(Decision::Apply, false, Some(cur.clone()), None),
            None
        );
        // Clear forgets; Nothing leaves state alone.
        assert_eq!(
            next_stamp(Decision::Clear, true, None, Some(prev.clone())),
            None
        );
        assert_eq!(
            next_stamp(
                Decision::Nothing,
                true,
                Some(prev.clone()),
                Some(prev.clone())
            ),
            Some(prev)
        );
    }

    #[test]
    fn interval_defaults_and_clamps() {
        assert_eq!(refresh_interval(None), Duration::from_secs(15));
        assert_eq!(refresh_interval(Some("")), Duration::from_secs(15));
        assert_eq!(refresh_interval(Some("abc")), Duration::from_secs(15));
        assert_eq!(refresh_interval(Some("-3")), Duration::from_secs(15));
        assert_eq!(refresh_interval(Some("1")), Duration::from_secs(5));
        assert_eq!(refresh_interval(Some("0")), Duration::from_secs(5));
        assert_eq!(refresh_interval(Some(" 30 ")), Duration::from_secs(30));
        assert_eq!(refresh_interval(Some("300")), Duration::from_secs(300));
        assert_eq!(refresh_interval(Some("99999")), Duration::from_secs(300));
    }

    fn azure_env() -> LMSettings {
        LMSettings {
            provider: lm::PROVIDER_AZURE_OPENAI.to_string(),
            params: BTreeMap::from([
                (
                    lm::AZURE_OPENAI_ENDPOINT_ENV.to_string(),
                    "https://acct.openai.azure.com/openai/v1".to_string(),
                ),
                (
                    lm::AZURE_OPENAI_API_KEY_ENV.to_string(),
                    "sk-env-secret-value".to_string(),
                ),
                (
                    lm::AZURE_OPENAI_DEPLOYMENT_ENV.to_string(),
                    "gpt-4o".to_string(),
                ),
                (
                    lm::AZURE_OPENAI_API_VERSION_ENV.to_string(),
                    "2024-10-21".to_string(),
                ),
            ]),
        }
    }

    #[test]
    fn seed_maps_azure_env_onto_an_azure_row_with_a_key() {
        let plan = seed_plan(&azure_env()).unwrap();
        assert_eq!(plan.kind, "azure_openai");
        assert_eq!(
            plan.endpoint.as_deref(),
            Some("https://acct.openai.azure.com/openai/v1")
        );
        assert_eq!(plan.deployment.as_deref(), Some("gpt-4o"));
        assert_eq!(plan.api_version.as_deref(), Some("2024-10-21"));
        assert_eq!(plan.model_ids, vec!["gpt-4o".to_string()]);
        assert_eq!(plan.api_key.as_deref(), Some("sk-env-secret-value"));
        assert!(!format!("{plan:?}").contains("sk-env-secret-value"));
    }

    #[test]
    fn seed_maps_mock_env_onto_a_keyless_mock_row() {
        let plan = seed_plan(&LMSettings {
            provider: lm::PROVIDER_MOCK.to_string(),
            params: BTreeMap::new(),
        })
        .unwrap();
        assert_eq!(plan.kind, "mock");
        assert!(plan.api_key.is_none());
        assert!(plan.endpoint.is_none() && plan.deployment.is_none());
        assert!(plan.model_ids.is_empty());
    }

    #[test]
    fn seed_maps_hosted_env_onto_an_openai_row() {
        let plan = seed_plan(&lm::hosted_settings(
            "https://inference.example/v1",
            "ledgermind-copilot",
            "tok-hosted-123456",
        ))
        .unwrap();
        assert_eq!(plan.kind, "openai");
        assert_eq!(
            plan.endpoint.as_deref(),
            Some("https://inference.example/v1")
        );
        assert_eq!(plan.model_ids, vec!["ledgermind-copilot".to_string()]);
        assert_eq!(plan.api_key.as_deref(), Some("tok-hosted-123456"));
        assert_eq!(plan.wire_api, lm::WireApi::ChatCompletions);
    }

    #[test]
    fn seed_keeps_chat_completions_unless_the_env_says_responses() {
        let hosted = lm::hosted_settings("https://inference.example/v1", "m", "tok-123456");
        assert_eq!(
            seed_plan(&hosted).unwrap().wire_api,
            lm::WireApi::ChatCompletions
        );
        let responses = hosted.with_wire_api(lm::WireApi::Responses);
        assert_eq!(
            seed_plan(&responses).unwrap().wire_api,
            lm::WireApi::Responses
        );
        assert_eq!(
            seed_plan(&azure_env().with_wire_api(lm::WireApi::Responses))
                .unwrap()
                .wire_api,
            lm::WireApi::Responses
        );
        // Mock never carries a wire API.
        let mock = seed_plan(&LMSettings {
            provider: lm::PROVIDER_MOCK.to_string(),
            params: BTreeMap::new(),
        })
        .unwrap();
        assert_eq!(mock.wire_api, lm::WireApi::ChatCompletions);
    }

    #[test]
    fn seed_rejects_values_the_registry_would_reject() {
        let mut insecure = azure_env();
        insecure.params.insert(
            lm::AZURE_OPENAI_ENDPOINT_ENV.to_string(),
            "http://example.com/v1".to_string(),
        );
        assert!(seed_plan(&insecure).is_err());

        let mut no_key = azure_env();
        no_key.params.remove(lm::AZURE_OPENAI_API_KEY_ENV);
        assert!(seed_plan(&no_key).is_err());

        let unknown = LMSettings {
            provider: "other".to_string(),
            params: BTreeMap::new(),
        };
        assert!(seed_plan(&unknown).is_err());
    }
}
