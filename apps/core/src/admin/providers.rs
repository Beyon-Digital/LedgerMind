//! AI provider registry (`global_catalog.ai_providers`).
//!
//! API keys are write-only: stored as AES-256-GCM ciphertext (see
//! [`super::crypto`]) and never returned; responses expose only `has_secret`
//! and a last-four `secret_hint`. Exactly one enabled provider can be the
//! platform default. Setting it applies to the running process immediately
//! (`copilot::lm::set_platform_lm_settings` + `configure_lm`). Every other
//! process (other `core` replicas, `core-worker`) adopts the change through the
//! polling loop in [`super::lm_sync`]; the environment is only a fallback.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use chrono::{DateTime, Utc};
use sea_orm::{ConnectionTrait, TransactionTrait, Value};
use serde::{Deserialize, Deserializer};
use serde_json::{json, Value as JsonValue};
use uuid::Uuid;

use super::{
    audit,
    auth::AdminPrincipal,
    crypto::{self, SecretBox, SecretString},
    error::AdminError,
    reason::{self, noted, OptionalReason},
    registry, sql, validate, AdminJson,
};
use crate::{
    copilot::{
        lm::{self, LMSettings},
        metering::{self, Rates},
    },
    db::DbRegistry,
    AppState,
};
use rust_decimal::Decimal;
use std::str::FromStr;

const KINDS: [&str; 3] = ["azure_openai", "openai", "mock"];
/// Placeholder bearer for keyless local servers (Ollama, LM Studio without
/// auth). Not a credential: dsir requires a non-empty key to build.
const KEYLESS_PLACEHOLDER: &str = "not-needed";
const DEFAULT_OPENAI_BASE: &str = "https://api.openai.com/v1";
const DEFAULT_AZURE_API_VERSION: &str = "2024-10-21";
const TEST_TIMEOUT: Duration = Duration::from_secs(15);

pub(super) const PROVIDER_COLUMNS: &str =
    "id::text AS id, code, kind, label, endpoint, deployment, \
     api_version, model_ids, enabled, is_default, secret_hint, secret_ciphertext, \
     secret_nonce, created_at, updated_at, wire_api, preset, max_output_tokens, \
     context_window, capabilities::text AS capabilities, \
     input_credits_per_1k::text AS input_credits_per_1k, \
     output_credits_per_1k::text AS output_credits_per_1k, \
     credit_multiplier::text AS credit_multiplier, \
     (SELECT COALESCE(jsonb_object_agg(m.model_id, jsonb_strip_nulls(jsonb_build_object( \
          'label', NULLIF(m.label, m.model_id), \
          'max_output_tokens', m.max_output_tokens, \
          'context_window', m.context_window, \
          'capabilities', NULLIF(m.capabilities, '{}'::jsonb)))), '{}'::jsonb)::text \
        FROM global_catalog.ai_models m \
       WHERE m.provider_id = ai_providers.id AND m.published \
         AND (m.label <> m.model_id OR m.max_output_tokens IS NOT NULL \
              OR m.context_window IS NOT NULL OR m.capabilities <> '{}'::jsonb)) AS model_meta";

/// One `ai_providers` row. Deliberately has no derived `Debug`: it carries
/// ciphertext.
pub struct ProviderRow {
    pub(super) id: Uuid,
    pub(super) code: String,
    pub(super) kind: String,
    pub(super) label: String,
    pub(super) endpoint: Option<String>,
    pub(super) deployment: Option<String>,
    pub(super) api_version: Option<String>,
    pub(super) model_ids: Vec<String>,
    pub(super) enabled: bool,
    pub(super) is_default: bool,
    pub(super) secret_hint: Option<String>,
    pub(super) ciphertext: Option<Vec<u8>>,
    pub(super) nonce: Option<Vec<u8>>,
    pub(super) created_at: DateTime<Utc>,
    pub(super) updated_at: DateTime<Utc>,
    pub(super) wire_api: String,
    pub(super) preset: Option<String>,
    pub(super) max_output_tokens: Option<i32>,
    pub(super) context_window: Option<i32>,
    pub(super) capabilities: lm::ProviderCapabilities,
    /// What a call costs in AI credits (see `copilot::metering`).
    pub(super) rates: Rates,
    /// The published models that carry their own label, limits or capability
    /// flags (the model catalogue, `admin::models`), by model id.
    pub(super) model_meta: BTreeMap<String, lm::ModelMeta>,
}

impl std::fmt::Debug for ProviderRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProviderRow")
            .field("id", &self.id)
            .field("code", &self.code)
            .field("kind", &self.kind)
            .field("has_secret", &self.has_secret())
            .finish()
    }
}

impl ProviderRow {
    fn has_secret(&self) -> bool {
        self.ciphertext.is_some() && self.nonce.is_some()
    }

    pub(super) fn from_row(row: &sea_orm::QueryResult) -> Result<Self, AdminError> {
        Ok(ProviderRow {
            id: sql::uuid_col(row, "id")?,
            code: sql::get(row, "code")?,
            kind: sql::get(row, "kind")?,
            label: sql::get(row, "label")?,
            endpoint: sql::get(row, "endpoint")?,
            deployment: sql::get(row, "deployment")?,
            api_version: sql::get(row, "api_version")?,
            model_ids: sql::get(row, "model_ids")?,
            enabled: sql::get(row, "enabled")?,
            is_default: sql::get(row, "is_default")?,
            secret_hint: sql::get(row, "secret_hint")?,
            ciphertext: sql::get(row, "secret_ciphertext")?,
            nonce: sql::get(row, "secret_nonce")?,
            created_at: sql::get(row, "created_at")?,
            updated_at: sql::get(row, "updated_at")?,
            wire_api: sql::get(row, "wire_api")?,
            preset: sql::get(row, "preset")?,
            max_output_tokens: sql::get(row, "max_output_tokens")?,
            context_window: sql::get(row, "context_window")?,
            capabilities: {
                let raw: String = sql::get(row, "capabilities")?;
                serde_json::from_str(&raw).unwrap_or_default()
            },
            rates: Rates {
                input_per_1k: decimal_opt(row, "input_credits_per_1k")?,
                output_per_1k: decimal_opt(row, "output_credits_per_1k")?,
                multiplier: decimal_opt(row, "credit_multiplier")?.unwrap_or(Decimal::ONE),
            },
            model_meta: {
                let raw: String = sql::get(row, "model_meta")?;
                serde_json::from_str(&raw).unwrap_or_default()
            },
        })
    }

    /// Wire shape: no ciphertext, nonce or key ever leaves the server.
    fn json(&self) -> JsonValue {
        json!({
            "id": self.id.to_string(),
            "code": self.code,
            "kind": self.kind,
            "label": self.label,
            "endpoint": self.endpoint,
            "deployment": self.deployment,
            "api_version": self.api_version,
            "model_ids": self.model_ids,
            "enabled": self.enabled,
            "is_default": self.is_default,
            "has_secret": self.has_secret(),
            "secret_hint": self.secret_hint,
            "wire_api": self.wire_api,
            "preset": self.preset,
            "max_output_tokens": self.max_output_tokens,
            "context_window": self.context_window,
            "capabilities": self.capabilities,
            "input_credits_per_1k": self.rates.input_per_1k.map(|r| r.normalize().to_string()),
            "output_credits_per_1k": self.rates.output_per_1k.map(|r| r.normalize().to_string()),
            "credit_multiplier": self.rates.multiplier.normalize().to_string(),
            "created_at": crate::render::format_utc_isoformat(self.created_at),
            "updated_at": crate::render::format_utc_isoformat(self.updated_at),
        })
    }
}

async fn fetch<C: ConnectionTrait>(
    conn: &C,
    id: Uuid,
    lock: bool,
) -> Result<ProviderRow, AdminError> {
    let suffix = if lock { " FOR UPDATE" } else { "" };
    let row = conn
        .query_one(sql::stmt(
            format!(
                "SELECT {PROVIDER_COLUMNS} FROM global_catalog.ai_providers \
                 WHERE id = $1::uuid{suffix}"
            ),
            vec![Value::from(id.to_string())],
        ))
        .await?
        .ok_or_else(|| AdminError::not_found("AI provider not found"))?;
    ProviderRow::from_row(&row)
}

/// One provider row by id, locked for the transaction (the model catalogue
/// changes what a provider serves under this lock).
pub(super) async fn fetch_locked<C: ConnectionTrait>(
    conn: &C,
    id: Uuid,
) -> Result<ProviderRow, AdminError> {
    fetch(conn, id, true).await
}

/// One provider row by id (shared with model discovery's `provider_id` mode).
pub(super) async fn fetch_row<C: ConnectionTrait>(
    conn: &C,
    id: Uuid,
) -> Result<ProviderRow, AdminError> {
    fetch(conn, id, false).await
}

/// A nullable `NUMERIC` column selected as text.
fn decimal_opt(row: &sea_orm::QueryResult, column: &str) -> Result<Option<Decimal>, AdminError> {
    let raw: Option<String> = sql::get(row, column)?;
    match raw {
        None => Ok(None),
        Some(text) => Decimal::from_str(text.trim())
            .map(Some)
            .map_err(|e| AdminError::Internal(format!("bad numeric in {column}: {e}"))),
    }
}

/// Validate a provider's credit pricing: each rate is a non-negative decimal
/// string (blank or absent means "no rate"), the multiplier is in (0, 1000]
/// and defaults to 1. Strings only, so no binary float ever enters.
pub fn validate_credit_rates(
    input: Option<&str>,
    output: Option<&str>,
    multiplier: Option<&str>,
) -> Result<Rates, AdminError> {
    let rate = |field: &str, raw: Option<&str>| -> Result<Option<Decimal>, AdminError> {
        match raw.map(str::trim).filter(|v| !v.is_empty()) {
            None => Ok(None),
            Some(text) => metering::parse_rate(field, text)
                .map(Some)
                .map_err(AdminError::invalid),
        }
    };
    let multiplier = match multiplier.map(str::trim).filter(|v| !v.is_empty()) {
        None => Decimal::ONE,
        Some(text) => metering::parse_multiplier(text).map_err(AdminError::invalid)?,
    };
    Ok(Rates {
        input_per_1k: rate("input_credits_per_1k", input)?,
        output_per_1k: rate("output_credits_per_1k", output)?,
        multiplier,
    })
}

fn rate_text(rate: Option<Decimal>) -> Option<String> {
    rate.map(|r| r.normalize().to_string())
}

// --- input validation --------------------------------------------------------

fn opt_clean(field: &str, value: Option<&str>, max: usize) -> Result<Option<String>, AdminError> {
    match value.map(str::trim).filter(|v| !v.is_empty()) {
        None => Ok(None),
        Some(v) => {
            if v.chars().count() > max {
                return Err(AdminError::invalid(format!(
                    "{field} must be at most {max} characters"
                )));
            }
            if v.chars().any(|c| c.is_control()) {
                return Err(AdminError::invalid(format!(
                    "{field} contains control characters"
                )));
            }
            Ok(Some(v.to_string()))
        }
    }
}

fn is_loopback_host(host: &str) -> bool {
    matches!(
        host,
        "localhost" | "127.0.0.1" | "[::1]" | "host.docker.internal"
    )
}

/// Absolute https URL (http only for loopback), no embedded credentials.
pub fn validate_endpoint(raw: &str) -> Result<String, AdminError> {
    let raw = raw.trim();
    if raw.is_empty() || raw.len() > 500 || raw.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(AdminError::invalid(
            "endpoint must be an absolute URL of at most 500 characters",
        ));
    }
    let url = reqwest::Url::parse(raw)
        .map_err(|_| AdminError::invalid("endpoint must be an absolute URL"))?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(AdminError::invalid("endpoint must not embed credentials"));
    }
    let host = url
        .host_str()
        .ok_or_else(|| AdminError::invalid("endpoint must include a host"))?;
    match url.scheme() {
        "https" => {}
        "http" if is_loopback_host(host) => {}
        _ => {
            return Err(AdminError::invalid(
                "endpoint must use https (http is allowed only for localhost)",
            ))
        }
    }
    Ok(raw.to_string())
}

/// Host of an endpoint URL, lower-cased (`None` when it does not parse).
pub(super) fn endpoint_host(raw: &str) -> Option<String> {
    reqwest::Url::parse(raw.trim())
        .ok()
        .and_then(|url| url.host_str().map(str::to_ascii_lowercase))
}

/// Anthropic's API host (and subdomains): it speaks Chat Completions through
/// its compatibility layer but has no OpenAI Responses API.
pub(super) fn is_anthropic_host(host: &str) -> bool {
    host == "anthropic.com" || host.ends_with(".anthropic.com")
}

/// Validate the wire API for a provider. `mock` is always
/// `chat_completions`; `responses` is refused for Anthropic (by endpoint host
/// or preset) and for a preset whose choices do not include it.
pub fn validate_wire_api(
    kind: &str,
    wire_api: &str,
    endpoint: Option<&str>,
    preset: Option<&str>,
) -> Result<lm::WireApi, AdminError> {
    let wire = lm::WireApi::parse(wire_api).ok_or_else(|| {
        AdminError::invalid("wire_api must be chat_completions, responses or anthropic_messages")
    })?;
    if wire == lm::WireApi::ChatCompletions {
        return Ok(wire);
    }
    if kind == "mock" {
        return Err(AdminError::invalid(
            "mock providers always use chat_completions",
        ));
    }
    if wire == lm::WireApi::AnthropicMessages {
        if kind != "openai" {
            return Err(AdminError::invalid(
                "wire_api anthropic_messages is only available for openai-kind providers",
            ));
        }
        if let Some(id) = preset {
            let known =
                super::presets::find(id).ok_or_else(|| AdminError::invalid("unknown preset"))?;
            if !known.wire_api_choices.contains(&"anthropic_messages") {
                return Err(AdminError::invalid(
                    "this preset does not support the Anthropic Messages API",
                ));
            }
        }
        return Ok(wire);
    }
    if kind != "openai" && kind != "azure_openai" {
        return Err(AdminError::invalid(
            "wire_api responses is only available for openai and azure_openai providers",
        ));
    }
    if endpoint
        .and_then(endpoint_host)
        .is_some_and(|host| is_anthropic_host(&host))
        || preset == Some("anthropic")
    {
        return Err(AdminError::invalid(
            "Anthropic does not support the OpenAI Responses API; use chat_completions",
        ));
    }
    if let Some(id) = preset {
        let known =
            super::presets::find(id).ok_or_else(|| AdminError::invalid("unknown preset"))?;
        if !known.wire_api_choices.contains(&"responses") {
            return Err(AdminError::invalid(
                "this preset does not support the Responses API",
            ));
        }
    }
    Ok(wire)
}

/// Validate the token limits: output 16..=1_000_000, context 1_024..=10_000_000,
/// and an output limit that fits inside the context window.
pub fn validate_limits(
    max_output_tokens: Option<i32>,
    context_window: Option<i32>,
) -> Result<(Option<i32>, Option<i32>), AdminError> {
    if let Some(n) = max_output_tokens {
        if !(16..=1_000_000).contains(&n) {
            return Err(AdminError::invalid(
                "max_output_tokens must be between 16 and 1000000",
            ));
        }
    }
    if let Some(n) = context_window {
        if !(1_024..=10_000_000).contains(&n) {
            return Err(AdminError::invalid(
                "context_window must be between 1024 and 10000000",
            ));
        }
    }
    if let (Some(out), Some(ctx)) = (max_output_tokens, context_window) {
        if out > ctx {
            return Err(AdminError::invalid(
                "max_output_tokens cannot exceed context_window",
            ));
        }
    }
    Ok((max_output_tokens, context_window))
}

/// A preset id must name a preset in the static table.
pub fn validate_preset(preset: Option<&str>) -> Result<Option<String>, AdminError> {
    match preset.map(str::trim).filter(|p| !p.is_empty()) {
        None => Ok(None),
        Some(id) if super::presets::find(id).is_some() => Ok(Some(id.to_string())),
        Some(_) => Err(AdminError::invalid("unknown preset")),
    }
}

pub fn clean_model_ids(ids: &[String]) -> Result<Vec<String>, AdminError> {
    if ids.len() > 50 {
        return Err(AdminError::invalid("model_ids allows at most 50 entries"));
    }
    let mut out: Vec<String> = Vec::with_capacity(ids.len());
    for id in ids {
        let id = id.trim();
        if id.is_empty()
            || id.chars().count() > 127
            || id.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            return Err(AdminError::invalid(
                "model_ids entries must be 1-127 characters without whitespace",
            ));
        }
        if !out.iter().any(|existing| existing == id) {
            out.push(id.to_string());
        }
    }
    Ok(out)
}

pub fn clean_api_key(raw: &str) -> Result<String, AdminError> {
    let key = raw.trim();
    if key.is_empty() {
        return Err(AdminError::invalid("api_key must not be empty"));
    }
    if key.len() > 4096 || key.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(AdminError::invalid(
            "api_key must be at most 4096 characters without whitespace",
        ));
    }
    Ok(key.to_string())
}

#[derive(Debug, PartialEq, Eq)]
pub struct Fields {
    pub endpoint: Option<String>,
    pub deployment: Option<String>,
    pub api_version: Option<String>,
    pub model_ids: Vec<String>,
}

/// Validate and canonicalise the connection fields for a provider `kind`.
pub fn normalize(
    kind: &str,
    endpoint: Option<&str>,
    deployment: Option<&str>,
    api_version: Option<&str>,
    model_ids: &[String],
) -> Result<Fields, AdminError> {
    if !KINDS.contains(&kind) {
        return Err(AdminError::invalid(
            "kind must be azure_openai, openai or mock",
        ));
    }
    let mut ids = clean_model_ids(model_ids)?;
    match kind {
        "mock" => Ok(Fields {
            endpoint: None,
            deployment: None,
            api_version: None,
            model_ids: ids,
        }),
        "azure_openai" => {
            let endpoint = opt_clean("endpoint", endpoint, 500)?
                .ok_or_else(|| AdminError::invalid("azure_openai requires an endpoint"))?;
            let endpoint = validate_endpoint(&endpoint)?;
            let deployment = opt_clean("deployment", deployment, 127)?
                .ok_or_else(|| AdminError::invalid("azure_openai requires a deployment"))?;
            if deployment.chars().any(char::is_whitespace) {
                return Err(AdminError::invalid(
                    "deployment must not contain whitespace",
                ));
            }
            let api_version = opt_clean("api_version", api_version, 32)?;
            if !ids.contains(&deployment) {
                ids.insert(0, deployment.clone());
            }
            Ok(Fields {
                endpoint: Some(endpoint),
                deployment: Some(deployment),
                api_version,
                model_ids: ids,
            })
        }
        _ => {
            let endpoint = match opt_clean("endpoint", endpoint, 500)? {
                Some(value) => Some(validate_endpoint(&value)?),
                None => None,
            };
            if ids.is_empty() {
                return Err(AdminError::invalid("openai requires at least one model id"));
            }
            Ok(Fields {
                endpoint,
                deployment: None,
                api_version: None,
                model_ids: ids,
            })
        }
    }
}

// --- LM settings -------------------------------------------------------------

/// Build the LM settings the copilot runner consumes for one provider.
///
/// `openai` maps onto the existing OpenAI-compatible `hosted` provider
/// (base URL + bearer + model); `azure_openai` onto the four Azure params.
pub fn lm_settings_for(
    kind: &str,
    endpoint: Option<&str>,
    deployment: Option<&str>,
    api_version: Option<&str>,
    model_ids: &[String],
    api_key: Option<&str>,
    wire: lm::WireApi,
) -> Result<LMSettings, AdminError> {
    let need_key = || {
        api_key
            .filter(|k| !k.is_empty())
            .ok_or_else(|| AdminError::conflict("provider has no API key stored"))
    };
    let ids_param = serde_json::to_string(model_ids)
        .map_err(|e| AdminError::Internal(format!("model ids: {e}")))?;
    match kind {
        // Mock is network-free and always chat_completions.
        "mock" => Ok(LMSettings {
            provider: lm::PROVIDER_MOCK.to_string(),
            params: BTreeMap::new(),
        }),
        "azure_openai" => {
            let key = need_key()?;
            let endpoint = endpoint
                .ok_or_else(|| AdminError::conflict("provider has no endpoint configured"))?;
            let deployment = deployment
                .ok_or_else(|| AdminError::conflict("provider has no deployment configured"))?;
            let mut params = BTreeMap::new();
            params.insert(
                lm::AZURE_OPENAI_ENDPOINT_ENV.to_string(),
                endpoint.to_string(),
            );
            params.insert(lm::AZURE_OPENAI_API_KEY_ENV.to_string(), key.to_string());
            params.insert(
                lm::AZURE_OPENAI_DEPLOYMENT_ENV.to_string(),
                deployment.to_string(),
            );
            params.insert(
                lm::AZURE_OPENAI_API_VERSION_ENV.to_string(),
                api_version.unwrap_or(DEFAULT_AZURE_API_VERSION).to_string(),
            );
            params.insert(lm::PLATFORM_MODEL_IDS_PARAM.to_string(), ids_param);
            Ok(LMSettings {
                provider: lm::PROVIDER_AZURE_OPENAI.to_string(),
                params,
            }
            .with_wire_api(wire))
        }
        "openai" => {
            // A keyless provider is only possible for a local model server
            // (Ollama, LM Studio); anything else needs its stored key.
            let local = endpoint
                .and_then(endpoint_host)
                .is_some_and(|host| super::net::is_local_host(&host));
            let key = match api_key.filter(|k| !k.is_empty()) {
                Some(key) => key,
                None if local => KEYLESS_PLACEHOLDER,
                None => return Err(AdminError::conflict("provider has no API key stored")),
            };
            let model = model_ids
                .first()
                .ok_or_else(|| AdminError::conflict("provider has no model ids configured"))?;
            let mut settings =
                lm::hosted_settings(endpoint.unwrap_or(DEFAULT_OPENAI_BASE), model.as_str(), key);
            settings
                .params
                .insert(lm::PLATFORM_MODEL_IDS_PARAM.to_string(), ids_param);
            Ok(settings.with_wire_api(wire))
        }
        _ => Err(AdminError::invalid(
            "kind must be azure_openai, openai or mock",
        )),
    }
}

pub(super) fn open_secret(row: &ProviderRow) -> Result<Option<SecretString>, AdminError> {
    match (&row.ciphertext, &row.nonce) {
        (Some(ciphertext), Some(nonce)) => {
            let secrets = SecretBox::from_env()?;
            Ok(Some(secrets.open(row.id.as_bytes(), ciphertext, nonce)?))
        }
        _ => Ok(None),
    }
}

pub(super) fn settings_from_row(
    row: &ProviderRow,
) -> Result<(LMSettings, Option<SecretString>), AdminError> {
    // Mock never needs (or reads) a stored secret.
    let secret = if row.kind == "mock" {
        None
    } else {
        open_secret(row)?
    };
    let mut settings = lm_settings_for(
        &row.kind,
        row.endpoint.as_deref(),
        row.deployment.as_deref(),
        row.api_version.as_deref(),
        &row.model_ids,
        secret.as_ref().map(SecretString::expose),
        lm::WireApi::parse(&row.wire_api).unwrap_or_default(),
    )?;
    settings = settings
        .with_limits(
            row.max_output_tokens.and_then(|n| u32::try_from(n).ok()),
            row.context_window.and_then(|n| u32::try_from(n).ok()),
            row.capabilities,
        )
        .with_model_meta(&row.model_meta);
    // Accounting only: runs record the registry code as their provider.
    settings.params.insert(
        lm::PLATFORM_PROVIDER_CODE_PARAM.to_string(),
        row.code.clone(),
    );
    Ok((settings, secret))
}

/// The Copilot relay's upstream as the provider registry has it.
pub enum Upstream {
    /// No such row, or it holds no key: the caller may use its environment.
    NotConfigured,
    /// The row is disabled or its key cannot be read: refuse, never fall back
    /// (the environment may hold the very key that was just withdrawn).
    Refused,
    Row {
        base_url: String,
        api_key: SecretString,
        /// The provider's default model.
        model: Option<String>,
        /// The wire API the row is set to (the relay speaks one of them).
        wire: lm::WireApi,
    },
}

/// Read per call, so a replaced or disabled key takes effect at once.
pub async fn relay_upstream(registry: &DbRegistry, code: &str) -> Result<Upstream, AdminError> {
    let row = registry
        .catalog
        .query_one(sql::stmt(
            format!("SELECT {PROVIDER_COLUMNS} FROM global_catalog.ai_providers WHERE code = $1"),
            vec![Value::from(code.to_string())],
        ))
        .await?;
    let Some(row) = row else {
        return Ok(Upstream::NotConfigured);
    };
    let row = ProviderRow::from_row(&row)?;
    if !row.enabled {
        return Ok(Upstream::Refused);
    }
    let api_key = match open_secret(&row) {
        Ok(Some(key)) => key,
        Ok(None) => return Ok(Upstream::NotConfigured),
        Err(_) => {
            tracing::error!(provider = %row.code, "the stored provider key cannot be opened");
            return Ok(Upstream::Refused);
        }
    };
    let base_url = row.endpoint.as_deref().unwrap_or(DEFAULT_OPENAI_BASE);
    Ok(Upstream::Row {
        base_url: base_url.trim_end_matches('/').to_string(),
        api_key,
        wire: lm::WireApi::parse(&row.wire_api).unwrap_or_default(),
        model: row.deployment.or_else(|| row.model_ids.first().cloned()),
    })
}

/// After a master key rotation: re-seal every stored provider key that only a
/// retired key can open. Returns how many were re-sealed.
pub async fn reseal_with_current_key(registry: &DbRegistry) -> Result<usize, AdminError> {
    let secrets = SecretBox::from_env()?;
    let rows = registry
        .catalog
        .query_all(sql::stmt(
            format!(
                "SELECT {PROVIDER_COLUMNS} FROM global_catalog.ai_providers \
                 WHERE secret_ciphertext IS NOT NULL"
            ),
            vec![],
        ))
        .await?;
    let mut resealed = 0;
    for row in &rows {
        let row = ProviderRow::from_row(row)?;
        let (Some(ciphertext), Some(nonce)) = (&row.ciphertext, &row.nonce) else {
            continue;
        };
        if secrets.sealed_with_current(row.id.as_bytes(), ciphertext, nonce) {
            continue;
        }
        let Ok(plain) = secrets.open(row.id.as_bytes(), ciphertext, nonce) else {
            tracing::error!(provider = %row.code, "no configured key opens this provider key");
            continue;
        };
        let sealed = secrets.seal(row.id.as_bytes(), plain.expose())?;
        // Only if nobody replaced the key meanwhile.
        let done = registry
            .catalog
            .execute(sql::stmt(
                "UPDATE global_catalog.ai_providers SET secret_ciphertext = $2, secret_nonce = $3 \
                 WHERE id = $1::uuid AND secret_ciphertext = $4",
                vec![
                    Value::from(row.id.to_string()),
                    Value::from(sealed.ciphertext),
                    Value::from(sealed.nonce),
                    Value::from(ciphertext.clone()),
                ],
            ))
            .await?;
        resealed += usize::try_from(done.rows_affected()).unwrap_or(0);
    }
    Ok(resealed)
}

/// Change what `provider` publishes: its `model_ids`, in order, and (Azure)
/// its deployment. Called by the model catalogue under the provider's row
/// lock; the catalogue's `published` flags follow by trigger. The same checks
/// as a provider edit apply, and a default provider that could no longer be
/// built is refused before anything is written.
pub(super) async fn write_served<C: ConnectionTrait>(
    conn: &C,
    provider: &ProviderRow,
    model_ids: Vec<String>,
    deployment: Option<String>,
) -> Result<(), AdminError> {
    let fields = normalize(
        &provider.kind,
        provider.endpoint.as_deref(),
        deployment.as_deref(),
        provider.api_version.as_deref(),
        &model_ids,
    )?;
    if provider.is_default {
        let key = if provider.kind == "mock" {
            None
        } else {
            open_secret(provider)?
        };
        let settings = lm_settings_for(
            &provider.kind,
            fields.endpoint.as_deref(),
            fields.deployment.as_deref(),
            fields.api_version.as_deref(),
            &fields.model_ids,
            key.as_ref().map(SecretString::expose),
            lm::WireApi::parse(&provider.wire_api).unwrap_or_default(),
        )?;
        lm::build_lm(&settings).await.map_err(|_| {
            AdminError::invalid("the resulting provider configuration cannot be built")
        })?;
    }
    conn.execute(sql::stmt(
        "UPDATE global_catalog.ai_providers SET model_ids = $2::text[], deployment = $3, \
         updated_at = NOW() WHERE id = $1::uuid",
        vec![
            Value::from(provider.id.to_string()),
            Value::from(fields.model_ids),
            Value::from(fields.deployment),
        ],
    ))
    .await?;
    Ok(())
}

/// Mark the provider changed so every process re-reads it (`lm_sync` compares
/// `updated_at`): used when a published model's own limits change.
pub(super) async fn touch<C: ConnectionTrait>(conn: &C, id: Uuid) -> Result<(), AdminError> {
    conn.execute(sql::stmt(
        "UPDATE global_catalog.ai_providers SET updated_at = NOW() WHERE id = $1::uuid",
        vec![Value::from(id.to_string())],
    ))
    .await?;
    Ok(())
}

/// After a committed change to what `row` serves: bind it in this process when
/// it is the default. Never fails the request; other processes follow through
/// `lm_sync`.
pub(super) async fn rebind_if_default(row: &ProviderRow) {
    if !row.is_default || !row.enabled {
        return;
    }
    match settings_from_row(row) {
        Ok((settings, _)) => {
            if !apply_default(settings).await {
                tracing::warn!(code = %row.code, "the default provider did not bind after a model change");
            }
        }
        Err(error) => {
            tracing::warn!(code = %row.code, %error, "the default provider could not be rebuilt after a model change");
        }
    }
}

/// Make `settings` the process-wide default. Returns whether the LM bound.
pub async fn apply_default(settings: LMSettings) -> bool {
    lm::set_platform_lm_settings(Some(settings.clone()));
    lm::configure_lm(&settings).await
}

// --- handlers ----------------------------------------------------------------

/// `GET /ai/providers`
pub async fn list(
    State(state): State<AppState>,
    _admin: AdminPrincipal,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let rows = registry
        .catalog
        .query_all(sql::stmt(
            format!(
                "SELECT {PROVIDER_COLUMNS} FROM global_catalog.ai_providers \
                 ORDER BY created_at ASC, id ASC"
            ),
            vec![],
        ))
        .await?;
    let mut items = Vec::with_capacity(rows.len());
    for row in &rows {
        items.push(ProviderRow::from_row(row)?.json());
    }
    Ok(Json(json!({ "items": items })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateProvider {
    code: String,
    kind: String,
    label: String,
    #[serde(default)]
    endpoint: Option<String>,
    #[serde(default)]
    deployment: Option<String>,
    #[serde(default)]
    api_version: Option<String>,
    #[serde(default)]
    model_ids: Vec<String>,
    #[serde(default)]
    api_key: Option<String>,
    /// Additive to the contract: defaults to true.
    #[serde(default)]
    enabled: Option<bool>,
    /// `chat_completions` (default) or `responses`.
    #[serde(default)]
    wire_api: Option<String>,
    /// Informational: the preset the provider was created from.
    #[serde(default)]
    preset: Option<String>,
    /// Longest answer one call may produce. Unset uses the platform default.
    #[serde(default)]
    max_output_tokens: Option<i32>,
    /// The model's context window, used to size what Copilot sends.
    #[serde(default)]
    context_window: Option<i32>,
    /// What the provider supports; unset flags keep their defaults.
    #[serde(default)]
    capabilities: Option<lm::ProviderCapabilities>,
    /// Credits per 1,000 prompt tokens, a decimal string; unset means unpriced.
    #[serde(default)]
    input_credits_per_1k: Option<String>,
    /// Credits per 1,000 completion tokens, a decimal string.
    #[serde(default)]
    output_credits_per_1k: Option<String>,
    /// Multiplies the whole cost; a decimal string, default "1".
    #[serde(default)]
    credit_multiplier: Option<String>,
    /// Why, for the audit log.
    #[serde(default)]
    reason: Option<String>,
}

/// `POST /ai/providers`
pub async fn create(
    State(state): State<AppState>,
    admin: AdminPrincipal,
    AdminJson(body): AdminJson<CreateProvider>,
) -> Result<(StatusCode, Json<JsonValue>), AdminError> {
    let registry = registry(&state)?;
    let reason = reason::clean(body.reason.as_deref())?;
    let code = validate::require_code(&body.code)?;
    let label = validate::clean_text("label", &body.label, 120, false)?;
    let kind = body.kind.trim().to_string();
    let fields = normalize(
        &kind,
        body.endpoint.as_deref(),
        body.deployment.as_deref(),
        body.api_version.as_deref(),
        &body.model_ids,
    )?;
    let api_key = body.api_key.as_deref().map(clean_api_key).transpose()?;
    if kind == "mock" && api_key.is_some() {
        return Err(AdminError::invalid("mock providers do not take an api_key"));
    }
    let preset = validate_preset(body.preset.as_deref())?;
    let wire = validate_wire_api(
        &kind,
        body.wire_api
            .as_deref()
            .unwrap_or(lm::WireApi::default().as_str()),
        fields.endpoint.as_deref(),
        preset.as_deref(),
    )?;
    let (max_output_tokens, context_window) =
        validate_limits(body.max_output_tokens, body.context_window)?;
    let capabilities = body.capabilities.unwrap_or_default();
    let rates = validate_credit_rates(
        body.input_credits_per_1k.as_deref(),
        body.output_credits_per_1k.as_deref(),
        body.credit_multiplier.as_deref(),
    )?;
    let enabled = body.enabled.unwrap_or(true);
    let id = Uuid::new_v4();
    // Fail closed before touching the database when a key is supplied but
    // secret storage is not configured.
    let sealed = match api_key.as_deref() {
        Some(key) => Some((
            SecretBox::from_env()?.seal(id.as_bytes(), key)?,
            crypto::hint_for(key),
        )),
        None => None,
    };

    let tx = registry.catalog.begin().await?;
    let exists = tx
        .query_one(sql::stmt(
            "SELECT 1 AS one FROM global_catalog.ai_providers WHERE code = $1",
            vec![Value::from(code.clone())],
        ))
        .await?;
    if exists.is_some() {
        return Err(AdminError::conflict(
            "an AI provider with this code already exists",
        ));
    }
    let (ciphertext, nonce, hint) = match &sealed {
        Some((sealed, hint)) => (
            Some(sealed.ciphertext.clone()),
            Some(sealed.nonce.clone()),
            hint.clone(),
        ),
        None => (None, None, None),
    };
    tx.execute(sql::stmt(
        "INSERT INTO global_catalog.ai_providers \
         (id, code, kind, label, endpoint, deployment, api_version, model_ids, enabled, \
          secret_ciphertext, secret_nonce, secret_hint, wire_api, preset, \
          max_output_tokens, context_window, capabilities, input_credits_per_1k, \
          output_credits_per_1k, credit_multiplier) \
         VALUES ($1::uuid, $2, $3, $4, $5, $6, $7, $8::text[], $9, $10, $11, $12, $13, $14, \
                 $15, $16, $17::jsonb, $18::numeric, $19::numeric, $20::numeric)",
        vec![
            Value::from(id.to_string()),
            Value::from(code.clone()),
            Value::from(kind.clone()),
            Value::from(label.clone()),
            Value::from(fields.endpoint.clone()),
            Value::from(fields.deployment.clone()),
            Value::from(fields.api_version.clone()),
            Value::from(fields.model_ids.clone()),
            Value::from(enabled),
            Value::from(ciphertext),
            Value::from(nonce),
            Value::from(hint),
            Value::from(wire.as_str().to_string()),
            Value::from(preset.clone()),
            Value::from(max_output_tokens),
            Value::from(context_window),
            Value::from(serde_json::to_string(&capabilities).unwrap_or_else(|_| "{}".into())),
            Value::from(rate_text(rates.input_per_1k)),
            Value::from(rate_text(rates.output_per_1k)),
            Value::from(rates.multiplier.to_string()),
        ],
    ))
    .await?;
    audit::record(
        &tx,
        &admin,
        "ai_provider.create",
        "ai_provider",
        &id.to_string(),
        noted(
            json!({
                "code": code,
                "kind": kind,
                "label": label,
                "endpoint": fields.endpoint,
                "deployment": fields.deployment,
                "model_ids": fields.model_ids,
                "enabled": enabled,
                "wire_api": wire.as_str(),
                "preset": preset,
                "max_output_tokens": max_output_tokens,
                "context_window": context_window,
                "capabilities": capabilities,
                "input_credits_per_1k": rate_text(rates.input_per_1k),
                "output_credits_per_1k": rate_text(rates.output_per_1k),
                "credit_multiplier": rates.multiplier.normalize().to_string(),
                "key_stored": sealed.is_some(),
            }),
            &reason,
        ),
    )
    .await?;
    let row = fetch(&tx, id, false).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(row.json())))
}

/// Distinguishes an absent field (`None`) from an explicit `null` (`Some(None)`).
fn present<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateProvider {
    /// Accepted for contract parity; must equal the stored value.
    #[serde(default)]
    code: Option<String>,
    /// Accepted for contract parity; must equal the stored value.
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    label: Option<String>,
    #[serde(default, deserialize_with = "present")]
    endpoint: Option<Option<String>>,
    #[serde(default, deserialize_with = "present")]
    deployment: Option<Option<String>>,
    #[serde(default, deserialize_with = "present")]
    api_version: Option<Option<String>>,
    #[serde(default)]
    model_ids: Option<Vec<String>>,
    /// `null` is rejected: use DELETE to remove a provider.
    #[serde(default, deserialize_with = "present")]
    api_key: Option<Option<String>>,
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    wire_api: Option<String>,
    /// `null` clears the (informational) preset.
    #[serde(default, deserialize_with = "present")]
    preset: Option<Option<String>>,
    /// `null` clears the limit so the platform default applies again.
    #[serde(default, deserialize_with = "present")]
    max_output_tokens: Option<Option<i32>>,
    #[serde(default, deserialize_with = "present")]
    context_window: Option<Option<i32>>,
    #[serde(default)]
    capabilities: Option<lm::ProviderCapabilities>,
    /// `null` clears the rate (the provider becomes unpriced on that side).
    #[serde(default, deserialize_with = "present")]
    input_credits_per_1k: Option<Option<String>>,
    #[serde(default, deserialize_with = "present")]
    output_credits_per_1k: Option<Option<String>>,
    #[serde(default)]
    credit_multiplier: Option<String>,
    /// Why, for the audit log.
    #[serde(default)]
    reason: Option<String>,
}

/// `PATCH /ai/providers/{id}`
pub async fn update(
    State(state): State<AppState>,
    admin: AdminPrincipal,
    Path(id): Path<String>,
    AdminJson(body): AdminJson<UpdateProvider>,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let provider_id = sql::parse_uuid(&id, "provider id")?;
    let reason = reason::clean(body.reason.as_deref())?;
    let new_key = match &body.api_key {
        None => None,
        Some(None) => {
            return Err(AdminError::invalid(
                "api_key cannot be null; use DELETE to remove a provider",
            ))
        }
        Some(Some(raw)) => Some(clean_api_key(raw)?),
    };

    let tx = registry.catalog.begin().await?;
    let current = fetch(&tx, provider_id, true).await?;
    if let Some(code) = body.code.as_deref() {
        if code.trim() != current.code {
            return Err(AdminError::invalid("code is immutable"));
        }
    }
    if let Some(kind) = body.kind.as_deref() {
        if kind.trim() != current.kind {
            return Err(AdminError::invalid("kind is immutable"));
        }
    }
    if current.kind == "mock" && new_key.is_some() {
        return Err(AdminError::invalid("mock providers do not take an api_key"));
    }
    let label = match body.label.as_deref() {
        Some(value) => validate::clean_text("label", value, 120, false)?,
        None => current.label.clone(),
    };
    let endpoint = match &body.endpoint {
        Some(value) => value.clone(),
        None => current.endpoint.clone(),
    };
    let deployment = match &body.deployment {
        Some(value) => value.clone(),
        None => current.deployment.clone(),
    };
    let api_version = match &body.api_version {
        Some(value) => value.clone(),
        None => current.api_version.clone(),
    };
    let model_ids = body
        .model_ids
        .clone()
        .unwrap_or_else(|| current.model_ids.clone());
    let enabled = body.enabled.unwrap_or(current.enabled);
    if current.is_default && !enabled {
        return Err(AdminError::conflict(
            "the default provider cannot be disabled; choose another default first",
        ));
    }
    let fields = normalize(
        &current.kind,
        endpoint.as_deref(),
        deployment.as_deref(),
        api_version.as_deref(),
        &model_ids,
    )?;
    super::models::refuse_retired(
        &tx,
        provider_id,
        fields
            .model_ids
            .iter()
            .filter(|id| !current.model_ids.contains(id))
            .cloned()
            .collect(),
    )
    .await?;
    let preset = match &body.preset {
        Some(value) => validate_preset(value.as_deref())?,
        None => current.preset.clone(),
    };
    let wire = validate_wire_api(
        &current.kind,
        body.wire_api.as_deref().unwrap_or(&current.wire_api),
        fields.endpoint.as_deref(),
        preset.as_deref(),
    )?;

    let (max_output_tokens, context_window) = validate_limits(
        match body.max_output_tokens {
            Some(value) => value,
            None => current.max_output_tokens,
        },
        match body.context_window {
            Some(value) => value,
            None => current.context_window,
        },
    )?;
    let capabilities = body.capabilities.unwrap_or(current.capabilities);
    let rates = {
        let input = match &body.input_credits_per_1k {
            Some(value) => value.clone(),
            None => rate_text(current.rates.input_per_1k),
        };
        let output = match &body.output_credits_per_1k {
            Some(value) => value.clone(),
            None => rate_text(current.rates.output_per_1k),
        };
        let multiplier = match &body.credit_multiplier {
            Some(value) => Some(value.clone()),
            None => Some(current.rates.multiplier.normalize().to_string()),
        };
        validate_credit_rates(input.as_deref(), output.as_deref(), multiplier.as_deref())?
    };

    // The default provider is live: refuse an edit that would leave it unable
    // to build, before anything is written.
    if current.is_default {
        let key = match new_key.clone() {
            Some(key) => Some(SecretString::new(key)),
            None if current.kind == "mock" => None,
            None => open_secret(&current)?,
        };
        let settings = lm_settings_for(
            &current.kind,
            fields.endpoint.as_deref(),
            fields.deployment.as_deref(),
            fields.api_version.as_deref(),
            &fields.model_ids,
            key.as_ref().map(SecretString::expose),
            wire,
        )?
        .with_limits(
            max_output_tokens.and_then(|n| u32::try_from(n).ok()),
            context_window.and_then(|n| u32::try_from(n).ok()),
            capabilities,
        );
        lm::build_lm(&settings).await.map_err(|_| {
            AdminError::invalid("the resulting provider configuration cannot be built")
        })?;
    }

    let sealed = match new_key.as_deref() {
        Some(key) => Some((
            SecretBox::from_env()?.seal(provider_id.as_bytes(), key)?,
            crypto::hint_for(key),
        )),
        None => None,
    };
    tx.execute(sql::stmt(
        "UPDATE global_catalog.ai_providers SET label = $2, endpoint = $3, deployment = $4, \
         api_version = $5, model_ids = $6::text[], enabled = $7, wire_api = $8, \
         preset = $9, max_output_tokens = $10, context_window = $11, \
         capabilities = $12::jsonb, input_credits_per_1k = $13::numeric, \
         output_credits_per_1k = $14::numeric, credit_multiplier = $15::numeric, \
         updated_at = NOW() \
         WHERE id = $1::uuid",
        vec![
            Value::from(provider_id.to_string()),
            Value::from(label.clone()),
            Value::from(fields.endpoint.clone()),
            Value::from(fields.deployment.clone()),
            Value::from(fields.api_version.clone()),
            Value::from(fields.model_ids.clone()),
            Value::from(enabled),
            Value::from(wire.as_str().to_string()),
            Value::from(preset.clone()),
            Value::from(max_output_tokens),
            Value::from(context_window),
            Value::from(serde_json::to_string(&capabilities).unwrap_or_else(|_| "{}".into())),
            Value::from(rate_text(rates.input_per_1k)),
            Value::from(rate_text(rates.output_per_1k)),
            Value::from(rates.multiplier.to_string()),
        ],
    ))
    .await?;
    if let Some((sealed, hint)) = &sealed {
        tx.execute(sql::stmt(
            "UPDATE global_catalog.ai_providers SET secret_ciphertext = $2, \
             secret_nonce = $3, secret_hint = $4 WHERE id = $1::uuid",
            vec![
                Value::from(provider_id.to_string()),
                Value::from(sealed.ciphertext.clone()),
                Value::from(sealed.nonce.clone()),
                Value::from(hint.clone()),
            ],
        ))
        .await?;
    }
    audit::record(
        &tx,
        &admin,
        "ai_provider.update",
        "ai_provider",
        &provider_id.to_string(),
        noted(
            json!({
                "code": current.code,
                "label": label,
                "endpoint": fields.endpoint,
                "deployment": fields.deployment,
                "api_version": fields.api_version,
                "model_ids": fields.model_ids,
                "enabled": enabled,
                "wire_api": wire.as_str(),
                "preset": preset,
                "max_output_tokens": max_output_tokens,
                "context_window": context_window,
                "capabilities": capabilities,
                "input_credits_per_1k": rate_text(rates.input_per_1k),
                "output_credits_per_1k": rate_text(rates.output_per_1k),
                "credit_multiplier": rates.multiplier.normalize().to_string(),
                "key_replaced": sealed.is_some(),
            }),
            &reason,
        ),
    )
    .await?;
    let updated = fetch(&tx, provider_id, false).await?;
    tx.commit().await?;

    if updated.is_default {
        let (settings, _) = settings_from_row(&updated)?;
        if !apply_default(settings).await {
            tracing::warn!(code = %updated.code, "updated default provider did not bind");
        }
    }
    Ok(Json(updated.json()))
}

/// `POST /ai/providers/{id}/set-default`
pub async fn set_default(
    State(state): State<AppState>,
    admin: AdminPrincipal,
    Path(id): Path<String>,
    OptionalReason(reason): OptionalReason,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let provider_id = sql::parse_uuid(&id, "provider id")?;

    // Validate everything that can fail BEFORE the commit so the stored
    // default and the running process cannot diverge.
    let preview = fetch(&registry.catalog, provider_id, false).await?;
    if !preview.enabled {
        return Err(AdminError::conflict("provider is disabled"));
    }
    let (settings, _) = settings_from_row(&preview)?;
    lm::build_lm(&settings)
        .await
        .map_err(|_| AdminError::invalid("the provider configuration cannot be built"))?;

    let tx = registry.catalog.begin().await?;
    let locked = fetch(&tx, provider_id, true).await?;
    if !locked.enabled {
        return Err(AdminError::conflict("provider is disabled"));
    }
    let previous = tx
        .query_one(sql::stmt(
            "SELECT code FROM global_catalog.ai_providers WHERE is_default AND id <> $1::uuid",
            vec![Value::from(provider_id.to_string())],
        ))
        .await?;
    let previous_code: Option<String> = match previous {
        Some(row) => Some(sql::get(&row, "code")?),
        None => None,
    };
    tx.execute(sql::stmt(
        "UPDATE global_catalog.ai_providers SET is_default = FALSE, updated_at = NOW() \
         WHERE is_default AND id <> $1::uuid",
        vec![Value::from(provider_id.to_string())],
    ))
    .await?;
    tx.execute(sql::stmt(
        "UPDATE global_catalog.ai_providers SET is_default = TRUE, updated_at = NOW() \
         WHERE id = $1::uuid",
        vec![Value::from(provider_id.to_string())],
    ))
    .await?;
    audit::record(
        &tx,
        &admin,
        "ai_provider.set_default",
        "ai_provider",
        &provider_id.to_string(),
        noted(
            json!({ "code": locked.code, "previous_default": previous_code }),
            &reason,
        ),
    )
    .await?;
    let updated = fetch(&tx, provider_id, false).await?;
    tx.commit().await?;

    if !apply_default(settings).await {
        return Err(AdminError::Internal(
            "default provider saved but the running process could not bind it".to_string(),
        ));
    }
    Ok(Json(updated.json()))
}

/// `POST /ai/providers/{id}/test` — one minimal completion, short timeout.
pub async fn test(
    State(state): State<AppState>,
    _admin: AdminPrincipal,
    Path(id): Path<String>,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let provider_id = sql::parse_uuid(&id, "provider id")?;
    let row = fetch(&registry.catalog, provider_id, false).await?;
    if row.kind == "mock" {
        return Ok(Json(json!({
            "ok": true,
            "latency_ms": 0,
            "detail": "mock provider: no network call is made",
        })));
    }
    let (settings, secret) = match settings_from_row(&row) {
        Ok(pair) => pair,
        Err(AdminError::Internal(_)) => {
            return Ok(Json(json!({
                "ok": false,
                "latency_ms": 0,
                "detail": "stored secret could not be decrypted",
            })))
        }
        Err(error) => {
            return Ok(Json(json!({
                "ok": false,
                "latency_ms": 0,
                "detail": error_text(&error),
            })))
        }
    };
    let key = secret.as_ref().map(SecretString::expose);
    let started = Instant::now();
    let outcome = match lm::build_lm(&settings).await {
        Err(_) => Err("provider configuration cannot be built".to_string()),
        Ok(model) => {
            let chat = dsir::Chat::new(vec![
                dsir::Message::system("You are a connectivity probe. Answer with one word."),
                dsir::Message::user("Reply with the single word: ok"),
            ]);
            // Our own fixed words, nobody's content: not a call to record.
            let asked = crate::ai_records::attributed(
                crate::ai_records::Caller::probe(),
                model.call(chat, vec![]),
            );
            match tokio::time::timeout(TEST_TIMEOUT, asked).await {
                Err(_) => Err(format!("timed out after {}s", TEST_TIMEOUT.as_secs())),
                Ok(Err(error)) => Err(crypto::redact_detail(&error.to_string(), key)),
                Ok(Ok(_)) => Ok(()),
            }
        }
    };
    let wire = settings.wire_api();
    let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let body = match outcome {
        Ok(()) => json!({
            "ok": true,
            "latency_ms": latency_ms,
            "detail": format!("completion succeeded ({})", wire.as_str()),
        }),
        Err(detail) => json!({ "ok": false, "latency_ms": latency_ms, "detail": detail }),
    };
    Ok(Json(body))
}

fn error_text(error: &AdminError) -> String {
    match error {
        AdminError::Invalid(m) | AdminError::Conflict(m) | AdminError::NotFound(m) => m.clone(),
        _ => "provider is not usable".to_string(),
    }
}

/// `DELETE /ai/providers/{id}` — 409 for the default provider.
pub async fn remove(
    State(state): State<AppState>,
    admin: AdminPrincipal,
    Path(id): Path<String>,
    OptionalReason(reason): OptionalReason,
) -> Result<StatusCode, AdminError> {
    let registry = registry(&state)?;
    let provider_id = sql::parse_uuid(&id, "provider id")?;
    let tx = registry.catalog.begin().await?;
    let row = fetch(&tx, provider_id, true).await?;
    if row.is_default {
        return Err(AdminError::conflict(
            "the default provider cannot be deleted; choose another default first",
        ));
    }
    tx.execute(sql::stmt(
        "DELETE FROM global_catalog.ai_providers WHERE id = $1::uuid",
        vec![Value::from(provider_id.to_string())],
    ))
    .await?;
    audit::record(
        &tx,
        &admin,
        "ai_provider.delete",
        "ai_provider",
        &provider_id.to_string(),
        noted(json!({ "code": row.code, "kind": row.kind }), &reason),
    )
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn endpoint_rules() {
        assert!(validate_endpoint("https://acct.openai.azure.com/openai/v1").is_ok());
        assert!(validate_endpoint("http://localhost:11434/v1").is_ok());
        assert!(validate_endpoint("http://127.0.0.1:9/v1").is_ok());
        for bad in [
            "http://example.com/v1",
            "ftp://example.com",
            "https://user:pw@example.com",
            "example.com",
            "https://exa mple.com",
            "",
            "javascript:alert(1)",
        ] {
            assert!(validate_endpoint(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn model_ids_are_trimmed_deduped_and_bounded() {
        assert_eq!(
            clean_model_ids(&ids(&[" a ", "b", "a"])).unwrap(),
            ids(&["a", "b"])
        );
        assert!(clean_model_ids(&ids(&[""])).is_err());
        assert!(clean_model_ids(&ids(&["has space"])).is_err());
        let too_many: Vec<String> = (0..51).map(|_| "x".to_string()).collect();
        assert!(clean_model_ids(&too_many).is_err());
    }

    #[test]
    fn api_key_validation_never_echoes_the_key() {
        assert_eq!(clean_api_key("  sk-123  ").unwrap(), "sk-123");
        for bad in ["", "   ", "has space", "tab\tkey"] {
            let err = clean_api_key(bad).unwrap_err();
            assert!(!err.to_string().contains("tab"), "{err}");
        }
    }

    #[test]
    fn normalize_enforces_per_kind_requirements() {
        assert!(normalize("azure_openai", None, Some("dep"), None, &[]).is_err());
        assert!(normalize(
            "azure_openai",
            Some("https://a.example/v1"),
            None,
            None,
            &[]
        )
        .is_err());
        let azure = normalize(
            "azure_openai",
            Some("https://a.example/v1"),
            Some("gpt-4o"),
            Some(" 2024-10-21 "),
            &ids(&["gpt-4o-mini"]),
        )
        .unwrap();
        assert_eq!(azure.model_ids, ids(&["gpt-4o", "gpt-4o-mini"]));
        assert_eq!(azure.api_version.as_deref(), Some("2024-10-21"));

        assert!(normalize("openai", None, None, None, &[]).is_err());
        let openai = normalize("openai", None, Some("ignored"), None, &ids(&["gpt-4o"])).unwrap();
        assert_eq!(openai.endpoint, None);
        assert_eq!(openai.deployment, None);

        let mock = normalize("mock", Some("https://x.example"), Some("d"), None, &[]).unwrap();
        assert_eq!(
            mock,
            Fields {
                endpoint: None,
                deployment: None,
                api_version: None,
                model_ids: vec![]
            }
        );
        assert!(normalize("gemini", None, None, None, &[]).is_err());
    }

    #[test]
    fn azure_settings_carry_the_four_params_and_hide_the_key_in_debug() {
        let settings = lm_settings_for(
            "azure_openai",
            Some("https://a.example/openai/v1"),
            Some("gpt-4o"),
            None,
            &ids(&["gpt-4o", "gpt-4o-mini"]),
            Some("sk-super-secret"),
            lm::WireApi::ChatCompletions,
        )
        .unwrap();
        assert_eq!(settings.provider, lm::PROVIDER_AZURE_OPENAI);
        assert_eq!(
            settings.param(lm::AZURE_OPENAI_DEPLOYMENT_ENV),
            Some("gpt-4o")
        );
        assert_eq!(
            settings.param(lm::AZURE_OPENAI_API_VERSION_ENV),
            Some(DEFAULT_AZURE_API_VERSION)
        );
        assert_eq!(
            lm::catalog_model_ids(&settings),
            ids(&["gpt-4o", "gpt-4o-mini"])
        );
        assert!(!format!("{settings:?}").contains("sk-super-secret"));
    }

    #[test]
    fn openai_maps_onto_the_hosted_openai_compatible_provider() {
        let settings = lm_settings_for(
            "openai",
            None,
            None,
            None,
            &ids(&["gpt-4.1", "gpt-4.1-mini"]),
            Some("sk-key"),
            lm::WireApi::ChatCompletions,
        )
        .unwrap();
        assert_eq!(settings.provider, lm::PROVIDER_HOSTED);
        assert_eq!(
            settings.param(lm::HOSTED_BASE_URL),
            Some(DEFAULT_OPENAI_BASE)
        );
        assert_eq!(settings.param(lm::HOSTED_MODEL), Some("gpt-4.1"));
        assert_eq!(
            lm::catalog_model_ids(&settings),
            ids(&["gpt-4.1", "gpt-4.1-mini"])
        );
    }

    #[test]
    fn missing_key_is_a_conflict_and_mock_needs_none() {
        let chat = lm::WireApi::ChatCompletions;
        let err =
            lm_settings_for("openai", None, None, None, &ids(&["m"]), None, chat).unwrap_err();
        assert!(matches!(err, AdminError::Conflict(_)));
        let mock = lm_settings_for("mock", None, None, None, &[], None, chat).unwrap();
        assert_eq!(mock.provider, lm::PROVIDER_MOCK);
        assert!(mock.params.is_empty());
    }

    #[test]
    fn update_body_distinguishes_null_from_absent_and_rejects_unknown_fields() {
        let absent: UpdateProvider = serde_json::from_str(r#"{"label":"x"}"#).unwrap();
        assert!(absent.api_key.is_none());
        let null: UpdateProvider = serde_json::from_str(r#"{"api_key":null}"#).unwrap();
        assert!(matches!(null.api_key, Some(None)));
        let set: UpdateProvider = serde_json::from_str(r#"{"api_key":"k"}"#).unwrap();
        assert!(matches!(set.api_key, Some(Some(_))));
        assert!(serde_json::from_str::<UpdateProvider>(r#"{"secret":"x"}"#).is_err());
        assert!(serde_json::from_str::<CreateProvider>(
            r#"{"code":"a1","kind":"mock","label":"L","is_default":true}"#
        )
        .is_err());
    }

    #[test]
    fn settings_from_row_carry_the_provider_code_and_debug_prints_only_names() {
        let row = ProviderRow {
            id: Uuid::nil(),
            code: "platform-mock".into(),
            kind: "mock".into(),
            label: "Mock".into(),
            endpoint: None,
            deployment: None,
            api_version: None,
            model_ids: vec![],
            enabled: true,
            is_default: true,
            secret_hint: None,
            ciphertext: None,
            nonce: None,
            created_at: Utc::now(),
            updated_at: Utc::now(),
            wire_api: "chat_completions".into(),
            preset: None,
            max_output_tokens: None,
            context_window: None,
            rates: Rates::UNPRICED,
            model_meta: BTreeMap::new(),
            capabilities: lm::ProviderCapabilities::default(),
        };
        let (settings, secret) = settings_from_row(&row).unwrap();
        assert!(secret.is_none());
        assert_eq!(
            settings.param(lm::PLATFORM_PROVIDER_CODE_PARAM),
            Some("platform-mock")
        );
        assert_eq!(lm::provider_label(&settings), "platform-mock");
        // The code does not change what the provider serves.
        assert_eq!(settings.provider, lm::PROVIDER_MOCK);
        assert_eq!(
            lm::catalog_model_ids(&settings),
            ["openai:gpt-4o-mini".to_string()]
        );
        let rendered = format!("{settings:?}");
        assert!(
            rendered.contains(lm::PLATFORM_PROVIDER_CODE_PARAM),
            "{rendered}"
        );
        assert!(!rendered.contains("platform-mock"), "{rendered}");
    }

    #[test]
    fn provider_row_json_never_exposes_secret_material() {
        let row = ProviderRow {
            id: Uuid::nil(),
            code: "azure-main".into(),
            kind: "azure_openai".into(),
            label: "Azure".into(),
            endpoint: Some("https://a.example/v1".into()),
            deployment: Some("gpt-4o".into()),
            api_version: None,
            model_ids: ids(&["gpt-4o"]),
            enabled: true,
            is_default: false,
            secret_hint: Some("abcd".into()),
            ciphertext: Some(vec![1, 2, 3]),
            nonce: Some(vec![4, 5, 6]),
            created_at: Utc::now(),
            updated_at: Utc::now(),
            wire_api: "responses".into(),
            preset: Some("azure-openai".into()),
            max_output_tokens: Some(8192),
            context_window: Some(128_000),
            rates: Rates::UNPRICED,
            model_meta: BTreeMap::new(),
            capabilities: lm::ProviderCapabilities {
                vision: Some(true),
                ..Default::default()
            },
        };
        let rendered = row.json().to_string();
        assert!(rendered.contains("\"max_output_tokens\":8192"));
        assert!(rendered.contains("\"context_window\":128000"));
        assert!(rendered.contains("\"vision\":true"));
        assert!(rendered.contains("\"has_secret\":true"));
        assert!(rendered.contains("\"secret_hint\":\"abcd\""));
        assert!(rendered.contains("\"wire_api\":\"responses\""));
        assert!(rendered.contains("\"preset\":\"azure-openai\""));
        assert!(!rendered.contains("ciphertext"));
        assert!(!rendered.contains("nonce"));
        assert!(!format!("{row:?}").contains("ciphertext"));
    }
    #[test]
    fn limits_are_bounded_and_the_output_limit_fits_the_context() {
        assert_eq!(validate_limits(None, None).unwrap(), (None, None));
        assert_eq!(
            validate_limits(Some(4096), Some(200_000)).unwrap(),
            (Some(4096), Some(200_000))
        );
        assert!(validate_limits(Some(15), None).is_err());
        assert!(validate_limits(Some(1_000_001), None).is_err());
        assert!(validate_limits(None, Some(1_023)).is_err());
        assert!(validate_limits(None, Some(10_000_001)).is_err());
        assert!(validate_limits(Some(8192), Some(4096)).is_err());
        assert!(validate_limits(Some(4096), Some(4096)).is_ok());
    }

    #[test]
    fn settings_from_row_carry_the_limits_and_capabilities() {
        let row = ProviderRow {
            id: Uuid::nil(),
            code: "kiro".into(),
            kind: "mock".into(),
            label: "Kiro".into(),
            endpoint: None,
            deployment: None,
            api_version: None,
            model_ids: vec![],
            enabled: true,
            is_default: false,
            secret_hint: None,
            ciphertext: None,
            nonce: None,
            created_at: Utc::now(),
            updated_at: Utc::now(),
            wire_api: "chat_completions".into(),
            preset: None,
            max_output_tokens: Some(16_000),
            context_window: Some(200_000),
            rates: Rates::UNPRICED,
            model_meta: BTreeMap::new(),
            capabilities: lm::ProviderCapabilities {
                vision: Some(true),
                documents: Some(true),
                ..Default::default()
            },
        };
        let (settings, _) = settings_from_row(&row).unwrap();
        assert_eq!(settings.max_output_tokens(), Some(16_000));
        assert_eq!(settings.context_window(), Some(200_000));
        assert_eq!(settings.capabilities().vision, Some(true));
        assert_eq!(settings.capabilities().documents, Some(true));
        assert_eq!(settings.capabilities().tools, None);
    }

    #[test]
    fn wire_api_validation_per_kind() {
        let ok = |kind, wire, endpoint, preset| validate_wire_api(kind, wire, endpoint, preset);
        assert_eq!(
            ok("openai", "chat_completions", None, None).unwrap(),
            lm::WireApi::ChatCompletions
        );
        assert_eq!(
            ok(
                "openai",
                "responses",
                Some("https://api.openai.com/v1"),
                None
            )
            .unwrap(),
            lm::WireApi::Responses
        );
        assert_eq!(
            ok(
                "azure_openai",
                "responses",
                Some("https://r.openai.azure.com/openai/v1"),
                Some("azure-openai")
            )
            .unwrap(),
            lm::WireApi::Responses
        );
        // Mock is always chat_completions.
        assert!(ok("mock", "chat_completions", None, None).is_ok());
        assert!(ok("mock", "responses", None, None).is_err());
        // Unknown values.
        assert!(ok("openai", "completions", None, None).is_err());
        assert!(ok("openai", "", None, None).is_err());
        // Anthropic has no Responses API: by endpoint host and by preset.
        assert!(ok(
            "openai",
            "responses",
            Some("https://api.anthropic.com/v1"),
            None
        )
        .is_err());
        assert!(ok(
            "openai",
            "responses",
            Some("https://API.ANTHROPIC.COM/v1"),
            None
        )
        .is_err());
        assert!(ok("openai", "responses", None, Some("anthropic")).is_err());
        // The native Messages wire is allowed for the anthropic preset and for
        // a custom openai-kind provider, never for azure or mock.
        assert_eq!(
            ok("openai", "anthropic_messages", None, Some("anthropic")).unwrap(),
            lm::WireApi::AnthropicMessages
        );
        assert_eq!(
            ok(
                "openai",
                "anthropic_messages",
                Some("http://host:8080/claude/v1"),
                None
            )
            .unwrap(),
            lm::WireApi::AnthropicMessages
        );
        assert!(ok("openai", "anthropic_messages", None, Some("openai")).is_err());
        assert!(ok("azure_openai", "anthropic_messages", None, None).is_err());
        assert!(ok("mock", "anthropic_messages", None, None).is_err());
        assert!(ok(
            "openai",
            "chat_completions",
            Some("https://api.anthropic.com/v1"),
            None
        )
        .is_ok());
        // A look-alike host is not Anthropic.
        assert!(ok(
            "openai",
            "responses",
            Some("https://notanthropic.com/v1"),
            None
        )
        .is_ok());
        // Presets that are chat-only refuse responses; unknown presets 422.
        assert!(ok("openai", "responses", None, Some("mistral")).is_err());
        assert!(ok("openai", "responses", None, Some("nope")).is_err());
        assert!(ok("openai", "responses", None, Some("groq")).is_ok());
    }

    #[test]
    fn preset_ids_must_exist() {
        assert_eq!(validate_preset(None).unwrap(), None);
        assert_eq!(validate_preset(Some("  ")).unwrap(), None);
        assert_eq!(
            validate_preset(Some("openai")).unwrap().as_deref(),
            Some("openai")
        );
        assert!(validate_preset(Some("not-a-preset")).is_err());
    }

    #[test]
    fn wire_api_travels_in_the_lm_settings() {
        let responses = lm_settings_for(
            "openai",
            Some("https://api.openai.com/v1"),
            None,
            None,
            &ids(&["gpt-4.1"]),
            Some("sk-key"),
            lm::WireApi::Responses,
        )
        .unwrap();
        assert_eq!(responses.wire_api(), lm::WireApi::Responses);
        let azure = lm_settings_for(
            "azure_openai",
            Some("https://a.example/openai/v1"),
            Some("dep"),
            None,
            &ids(&["dep"]),
            Some("sk-key"),
            lm::WireApi::Responses,
        )
        .unwrap();
        assert_eq!(azure.wire_api(), lm::WireApi::Responses);
        assert!(!format!("{azure:?}").contains("sk-key"));
        // chat_completions leaves no extra param (existing settings unchanged).
        let chat = lm_settings_for(
            "openai",
            None,
            None,
            None,
            &ids(&["m"]),
            Some("k"),
            lm::WireApi::ChatCompletions,
        )
        .unwrap();
        assert!(chat.param(lm::WIRE_API_PARAM).is_none());
        // Mock ignores the wire API entirely.
        let mock =
            lm_settings_for("mock", None, None, None, &[], None, lm::WireApi::Responses).unwrap();
        assert!(mock.params.is_empty());
    }

    #[test]
    fn keyless_openai_providers_are_limited_to_local_servers() {
        let chat = lm::WireApi::ChatCompletions;
        let local = lm_settings_for(
            "openai",
            Some("http://host.docker.internal:11434/v1"),
            None,
            None,
            &ids(&["llama3.2"]),
            None,
            chat,
        )
        .unwrap();
        assert_eq!(local.param(lm::HOSTED_TOKEN), Some(KEYLESS_PLACEHOLDER));
        for remote in [
            Some("https://api.openai.com/v1"),
            Some("http://127.0.0.2:11434/v1"),
            None,
        ] {
            let err = lm_settings_for("openai", remote, None, None, &ids(&["m"]), None, chat)
                .unwrap_err();
            assert!(matches!(err, AdminError::Conflict(_)), "{remote:?}");
        }
        // A stored key always wins over the placeholder.
        let keyed = lm_settings_for(
            "openai",
            Some("http://localhost:1234/v1"),
            None,
            None,
            &ids(&["m"]),
            Some("tok"),
            chat,
        )
        .unwrap();
        assert_eq!(keyed.param(lm::HOSTED_TOKEN), Some("tok"));
    }

    #[test]
    fn create_and_update_bodies_accept_wire_api_and_preset() {
        let create: CreateProvider = serde_json::from_str(
            r#"{"code":"a1","kind":"openai","label":"L","model_ids":["m"],
                "wire_api":"responses","preset":"openai"}"#,
        )
        .unwrap();
        assert_eq!(create.wire_api.as_deref(), Some("responses"));
        assert_eq!(create.preset.as_deref(), Some("openai"));
        let clear: UpdateProvider = serde_json::from_str(r#"{"preset":null}"#).unwrap();
        assert!(matches!(clear.preset, Some(None)));
        let absent: UpdateProvider = serde_json::from_str(r#"{"label":"x"}"#).unwrap();
        assert!(absent.preset.is_none() && absent.wire_api.is_none());
    }
    #[test]
    fn credit_rates_validate_decimal_strings_and_default_the_multiplier() {
        let unpriced = validate_credit_rates(None, None, None).unwrap();
        assert!(!unpriced.priced());
        assert_eq!(unpriced.multiplier, Decimal::ONE);
        let blank = validate_credit_rates(Some(" "), Some(""), Some("")).unwrap();
        assert!(!blank.priced());

        let priced = validate_credit_rates(Some("2.5"), Some("10"), Some("1.25")).unwrap();
        assert_eq!(priced.input_per_1k, Some(Decimal::from_str("2.5").unwrap()));
        assert_eq!(priced.output_per_1k, Some(Decimal::from(10)));
        assert_eq!(priced.multiplier, Decimal::from_str("1.25").unwrap());
        // One side alone is enough to be priced.
        assert!(validate_credit_rates(Some("0"), None, None)
            .unwrap()
            .priced());

        for (input, output, multiplier) in [
            (Some("-1"), None, None),
            (None, Some("1e3"), None),
            (Some("1000000.5"), None, None),
            (None, None, Some("0")),
            (None, None, Some("1000.01")),
            (None, None, Some("-2")),
            (None, None, Some("abc")),
        ] {
            assert!(
                validate_credit_rates(input, output, multiplier).is_err(),
                "{input:?} {output:?} {multiplier:?}"
            );
        }
    }
}
