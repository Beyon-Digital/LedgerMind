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

/// Optional env var selecting the wire API of the env-configured provider:
/// `chat_completions` (default) or `responses`. Ignored by `mock`.
pub const COPILOT_LM_WIRE_API_ENV: &str = "COPILOT_LM_WIRE_API";
/// [`LMSettings::params`] key carrying the wire API (not a credential).
pub const WIRE_API_PARAM: &str = "LEDGERMIND_WIRE_API";

/// Which OpenAI wire protocol an OpenAI-compatible provider is spoken to with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WireApi {
    /// `POST {base}/chat/completions` (the original behaviour).
    #[default]
    ChatCompletions,
    /// `POST {base}/responses` (OpenAI Responses API).
    Responses,
    /// `POST {base}/v1/messages` (Anthropic Messages API). The stored endpoint
    /// is the `/v1` base, as for the other wires; the trailing `/v1` is
    /// dropped when the client is built because the Messages path carries it.
    AnthropicMessages,
}

impl WireApi {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "chat_completions" => Some(WireApi::ChatCompletions),
            "responses" => Some(WireApi::Responses),
            "anthropic_messages" => Some(WireApi::AnthropicMessages),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            WireApi::ChatCompletions => "chat_completions",
            WireApi::Responses => "responses",
            WireApi::AnthropicMessages => "anthropic_messages",
        }
    }
}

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
/// `params` mixes credentials with a few non-credential keys
/// ([`WIRE_API_PARAM`], [`PLATFORM_MODEL_IDS_PARAM`],
/// [`PLATFORM_PROVIDER_CODE_PARAM`]). The Debug rendering lists parameter
/// NAMES only, so no value of either kind can reach a log, trace, or record
/// through an accidental format (Requirement 2.5).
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

    /// The wire API (`chat_completions` unless the settings say otherwise).
    pub fn wire_api(&self) -> WireApi {
        self.param(WIRE_API_PARAM)
            .and_then(WireApi::parse)
            .unwrap_or_default()
    }

    /// Record the wire API; `chat_completions` is the absent default so
    /// existing settings (and their equality) are unchanged.
    pub fn with_wire_api(mut self, wire: WireApi) -> Self {
        if wire != WireApi::ChatCompletions {
            self.params
                .insert(WIRE_API_PARAM.to_string(), wire.as_str().to_string());
        } else {
            self.params.remove(WIRE_API_PARAM);
        }
        self
    }
}

/// Read the optional `COPILOT_LM_WIRE_API` override. Unset/blank = default;
/// an unrecognised value names the variable (fail fast, no value echoed).
fn env_wire_api() -> Result<WireApi, CopilotConfigError> {
    match std::env::var(COPILOT_LM_WIRE_API_ENV) {
        Ok(raw) if !raw.trim().is_empty() => {
            WireApi::parse(&raw).ok_or_else(|| CopilotConfigError::new(COPILOT_LM_WIRE_API_ENV))
        }
        _ => Ok(WireApi::default()),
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
        }
        .with_wire_api(env_wire_api()?));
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
        )
        .with_wire_api(env_wire_api()?));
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
    let mut lm = build_lm_unlimited(settings).await?;
    if settings.provider != PROVIDER_MOCK {
        lm.max_tokens = settings
            .max_output_tokens()
            .unwrap_or(DEFAULT_MAX_OUTPUT_TOKENS);
    }
    Ok(lm)
}

async fn build_lm_unlimited(settings: &LMSettings) -> Result<dsir::LM, CopilotConfigError> {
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
            build_openai_compatible(endpoint, api_key, deployment, settings.wire_api()).await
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
            build_openai_compatible(endpoint, token, model, settings.wire_api()).await
        }
        _ => Err(CopilotConfigError::new(COPILOT_LM_PROVIDER_ENV)),
    }
}

/// Build an OpenAI-compatible LM speaking `wire`. Chat Completions is dsir's
/// own case-1 build; Responses swaps in the Responses model (vendored dsir
/// patch, `LMClient::from_openai_responses`) behind the same `LM`, so every
/// consumer of the global binding is unaffected. No network I/O here.
async fn build_openai_compatible(
    endpoint: &str,
    api_key: &str,
    model: &str,
    wire: WireApi,
) -> Result<dsir::LM, CopilotConfigError> {
    // rig joins `{base}/{path}`; a trailing slash would produce `//`.
    let base = endpoint.trim().trim_end_matches('/');
    let fail = |_| CopilotConfigError::new(COPILOT_LM_PROVIDER_ENV);
    let lm = dsir::LM::builder()
        .base_url(base.to_string())
        .api_key(api_key.to_string())
        .model(model.to_string())
        .build()
        .await
        .map_err(fail)?;
    match wire {
        WireApi::ChatCompletions => Ok(lm),
        WireApi::Responses => {
            let client =
                dsir::LMClient::from_openai_responses(base, api_key, model).map_err(fail)?;
            lm.with_client(client).await.map_err(fail)
        }
        WireApi::AnthropicMessages => {
            // rig posts `{base}/v1/messages`, so the stored `/v1` base loses its suffix.
            let anthropic_base = base.strip_suffix("/v1").unwrap_or(base);
            let client = dsir::LMClient::from_anthropic_compatible(anthropic_base, api_key, model)
                .map_err(fail)?;
            lm.with_client(client).await.map_err(fail)
        }
    }
}

/// The model ids this provider advertises — the same list `GET
/// /api/v1/copilot/models` returns, and the allowlist a run's `model_id`
/// must belong to (otherwise a caller could point inference at an arbitrary
/// azure deployment / hosted model by name).
pub fn catalog_model_ids(settings: &LMSettings) -> Vec<String> {
    // A platform-managed provider (admin console) may advertise several
    // models; the list travels as a JSON array in one non-credential param.
    if let Some(raw) = settings.param(PLATFORM_MODEL_IDS_PARAM) {
        if let Ok(ids) = serde_json::from_str::<Vec<String>>(raw) {
            if !ids.is_empty() {
                return ids;
            }
        }
    }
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

/// The provider kind a client sees: the `provider_id` `GET
/// /api/v1/copilot/models` publishes (`mock`, `azure_openai`, `hosted`; an
/// admin console provider of kind openai is `hosted`). `None` for a provider
/// the catalog does not advertise. The admin console's provider code is not a
/// kind: it is used only for accounting ([`provider_label`]).
pub fn provider_kind(settings: &LMSettings) -> Option<&'static str> {
    match settings.provider.as_str() {
        PROVIDER_MOCK => Some(PROVIDER_MOCK),
        PROVIDER_AZURE_OPENAI => Some(PROVIDER_AZURE_OPENAI),
        PROVIDER_HOSTED => Some(PROVIDER_HOSTED),
        _ => None,
    }
}

/// The model a run gets when it names none: the Azure deployment, the hosted
/// model, or the mock model.
pub fn default_model_id(settings: &LMSettings) -> Option<String> {
    let kind = provider_kind(settings)?;
    Some(
        match kind {
            PROVIDER_AZURE_OPENAI => settings
                .param(AZURE_OPENAI_DEPLOYMENT_ENV)
                .unwrap_or("deployment"),
            PROVIDER_HOSTED => settings.param(HOSTED_MODEL).unwrap_or("ledgermind-copilot"),
            _ => "openai:gpt-4o-mini",
        }
        .to_string(),
    )
}

/// The model ids `GET /api/v1/copilot/models` lists: every published model
/// ([`catalog_model_ids`]) once, the default model first.
pub fn advertised_model_ids(settings: &LMSettings) -> Vec<String> {
    let Some(default) = default_model_id(settings) else {
        return Vec::new();
    };
    let mut ids = vec![default];
    for id in catalog_model_ids(settings) {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    ids
}

/// The models `GET /api/v1/copilot/models` lists for `settings`: every
/// published model, the default first and marked `auto_default`, each with its
/// own label, limits and capabilities when the model catalogue has them
/// ([`LMSettings::for_model`]) and the provider's otherwise. Live evals compare
/// a run's provider with the same [`provider_kind`], so a tenant can queue what
/// this list shows.
pub fn advertised_models(settings: &LMSettings) -> Vec<serde_json::Value> {
    let Some(kind) = provider_kind(settings) else {
        return Vec::new();
    };
    let meta = settings.model_meta();
    advertised_model_ids(settings)
        .into_iter()
        .enumerate()
        .map(|(index, model_id)| {
            let own = settings.for_model(Some(&model_id));
            let caps = own.capabilities();
            let label = meta
                .get(&model_id)
                .and_then(|m| m.label.clone())
                .unwrap_or_else(|| model_id.clone());
            serde_json::json!({
                "provider_id": kind, "model_id": model_id, "label": label,
                "tools": caps.tools.unwrap_or(true),
                "structured_output": caps.structured_output.unwrap_or(true),
                "vision": caps.vision.unwrap_or(false),
                "documents": caps.documents.unwrap_or(false),
                "streaming": caps.streaming.unwrap_or(true),
                "max_output_tokens": own.max_output_tokens().unwrap_or(DEFAULT_MAX_OUTPUT_TOKENS),
                "context_window": own.context_window(),
                "available": true, "auto_default": index == 0,
            })
        })
        .collect()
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
    // The model's own output limit, when the catalogue has one.
    let own = settings.for_model(model_id.or(default_model_id(settings).as_deref()));
    let settings = &own;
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

/// Optional [`LMSettings::params`] key carrying the advertised model ids of a
/// platform-managed provider as a JSON array (not a credential).
pub const PLATFORM_MODEL_IDS_PARAM: &str = "LEDGERMIND_PLATFORM_MODEL_IDS";

/// Optional [`LMSettings::params`] key carrying the admin console's code of a
/// platform-managed provider (not a credential). It is used only for
/// accounting: a run records it as its effective provider.
pub const PLATFORM_PROVIDER_CODE_PARAM: &str = "LEDGERMIND_PLATFORM_PROVIDER_CODE";

/// Optional [`LMSettings::params`] keys for a platform-managed provider's
/// limits (decimal strings) and capabilities (a JSON object). Not credentials.
pub const PLATFORM_MAX_OUTPUT_TOKENS_PARAM: &str = "LEDGERMIND_PLATFORM_MAX_OUTPUT_TOKENS";
pub const PLATFORM_CONTEXT_WINDOW_PARAM: &str = "LEDGERMIND_PLATFORM_CONTEXT_WINDOW";
pub const PLATFORM_CAPABILITIES_PARAM: &str = "LEDGERMIND_PLATFORM_CAPABILITIES";

/// Optional [`LMSettings::params`] key carrying what the model catalogue
/// records per published model (label, limits, capabilities) as a JSON object
/// keyed by model id. Not a credential.
pub const PLATFORM_MODEL_META_PARAM: &str = "LEDGERMIND_PLATFORM_MODEL_META";

/// What the model catalogue records for one published model beyond its id.
/// Every field is optional: `None` means "as the provider".
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct ModelMeta {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<ProviderCapabilities>,
}

impl ProviderCapabilities {
    /// These flags over `base`: a flag set here wins, an unset one keeps
    /// `base`'s.
    pub fn over(self, base: ProviderCapabilities) -> ProviderCapabilities {
        ProviderCapabilities {
            tools: self.tools.or(base.tools),
            structured_output: self.structured_output.or(base.structured_output),
            vision: self.vision.or(base.vision),
            documents: self.documents.or(base.documents),
            streaming: self.streaming.or(base.streaming),
        }
    }
}

/// Output tokens a model call may produce when the provider sets no limit.
/// Long answers and tool-heavy turns need far more than dsir's 512 default.
pub const DEFAULT_MAX_OUTPUT_TOKENS: u32 = 4096;

/// What a provider can do, as the admin console records it. Every flag is
/// optional: `None` means the console never said, which reads as the
/// historical default for that flag.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct ProviderCapabilities {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub structured_output: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vision: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub documents: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub streaming: Option<bool>,
}

impl LMSettings {
    /// The provider's output-token limit, if one was recorded.
    pub fn max_output_tokens(&self) -> Option<u32> {
        self.param(PLATFORM_MAX_OUTPUT_TOKENS_PARAM)
            .and_then(|raw| raw.parse::<u32>().ok())
            .filter(|n| *n > 0)
    }

    /// The provider's context window in tokens, if one was recorded.
    pub fn context_window(&self) -> Option<u32> {
        self.param(PLATFORM_CONTEXT_WINDOW_PARAM)
            .and_then(|raw| raw.parse::<u32>().ok())
            .filter(|n| *n > 0)
    }

    /// The recorded capabilities; a missing or malformed value is "unknown".
    pub fn capabilities(&self) -> ProviderCapabilities {
        self.param(PLATFORM_CAPABILITIES_PARAM)
            .and_then(|raw| serde_json::from_str(raw).ok())
            .unwrap_or_default()
    }

    /// What the model catalogue records per published model; a missing or
    /// malformed value is "nothing recorded".
    pub fn model_meta(&self) -> BTreeMap<String, ModelMeta> {
        self.param(PLATFORM_MODEL_META_PARAM)
            .and_then(|raw| serde_json::from_str(raw).ok())
            .unwrap_or_default()
    }

    /// Record per-model labels, limits and capabilities as one non-credential
    /// param; an empty map is the absent default, so settings that never had
    /// any are unchanged.
    pub fn with_model_meta(mut self, meta: &BTreeMap<String, ModelMeta>) -> Self {
        match serde_json::to_string(meta) {
            Ok(raw) if !meta.is_empty() => {
                self.params
                    .insert(PLATFORM_MODEL_META_PARAM.to_string(), raw);
            }
            _ => {
                self.params.remove(PLATFORM_MODEL_META_PARAM);
            }
        }
        self
    }

    /// These settings as they apply to one model: its own limits and
    /// capability flags over the provider's. A model the catalogue records
    /// nothing for, or no model, gives the settings unchanged.
    pub fn for_model(&self, model_id: Option<&str>) -> LMSettings {
        let Some(meta) = model_id.and_then(|id| self.model_meta().remove(id)) else {
            return self.clone();
        };
        self.clone().with_limits(
            meta.max_output_tokens.or(self.max_output_tokens()),
            meta.context_window.or(self.context_window()),
            meta.capabilities
                .unwrap_or_default()
                .over(self.capabilities()),
        )
    }

    /// Record limits and capabilities as non-credential params.
    pub fn with_limits(
        mut self,
        max_output_tokens: Option<u32>,
        context_window: Option<u32>,
        capabilities: ProviderCapabilities,
    ) -> Self {
        match max_output_tokens {
            Some(n) => {
                self.params
                    .insert(PLATFORM_MAX_OUTPUT_TOKENS_PARAM.to_string(), n.to_string());
            }
            None => {
                self.params.remove(PLATFORM_MAX_OUTPUT_TOKENS_PARAM);
            }
        }
        match context_window {
            Some(n) => {
                self.params
                    .insert(PLATFORM_CONTEXT_WINDOW_PARAM.to_string(), n.to_string());
            }
            None => {
                self.params.remove(PLATFORM_CONTEXT_WINDOW_PARAM);
            }
        }
        if capabilities == ProviderCapabilities::default() {
            self.params.remove(PLATFORM_CAPABILITIES_PARAM);
        } else if let Ok(raw) = serde_json::to_string(&capabilities) {
            self.params
                .insert(PLATFORM_CAPABILITIES_PARAM.to_string(), raw);
        }
        self
    }
}

/// The effective provider recorded for a run whose engine was given an LM
/// directly (`RunnerEngine::with_lm`), not resolved from settings.
pub const PROVIDER_OVERRIDE: &str = "override";
/// The effective provider recorded for a run that found no LM settings.
pub const PROVIDER_NONE: &str = "none";

/// Widest recorded provider label (`ai_runs.effective_provider_id`).
pub const PROVIDER_LABEL_MAX: usize = 63;
/// Widest recorded model label (`ai_runs.effective_model_id`, `ai_messages.model_id`).
pub const MODEL_LABEL_MAX: usize = 127;

/// `raw` cut to at most `max` characters, never inside a character.
fn bounded_label(raw: &str, max: usize) -> String {
    match raw.char_indices().nth(max) {
        Some((end, _)) => raw[..end].to_string(),
        None => raw.to_string(),
    }
}

/// The provider a run records: the admin console's provider code when the
/// settings came from the platform registry, otherwise the provider kind
/// (`mock`, `azure_openai`, `hosted`). At most 63 characters.
pub fn provider_label(settings: &LMSettings) -> String {
    let raw = settings
        .param(PLATFORM_PROVIDER_CODE_PARAM)
        .filter(|code| !code.trim().is_empty())
        .unwrap_or(settings.provider.as_str());
    bounded_label(raw, PROVIDER_LABEL_MAX)
}

/// The model a built LM actually serves (`lm.model`), at most 127 characters.
pub fn model_label(lm: &dsir::LM) -> String {
    bounded_label(&lm.model, MODEL_LABEL_MAX)
}

/// Whether a run's selector is servable by `settings`: no selector always is
/// (the provider's default model); a chosen one must be in the catalog.
pub fn model_offered(settings: &LMSettings, model_id: Option<&str>) -> bool {
    model_id.is_none_or(|m| catalog_model_ids(settings).iter().any(|c| c == m))
}

/// Why a run could not get a model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolveFailure {
    /// No LM settings resolve (no platform default and no valid environment).
    NoSettings,
    /// The run's chosen `model_id` is not in the current catalog.
    ModelNotOffered,
    /// Settings resolve and the model is offered, but the LM cannot be built.
    BuildFailed,
}

/// Classify one model resolution: `settings` as resolved (`None` when they
/// did not), the run's selector, and whether building the LM succeeded.
/// `None` means the run has a model. The checks run in the order `execute`
/// performs them, so a missing provider wins over a missing model.
pub fn classify_resolution(
    settings: Option<&LMSettings>,
    model_id: Option<&str>,
    built: bool,
) -> Option<ResolveFailure> {
    match settings {
        None => Some(ResolveFailure::NoSettings),
        Some(settings) if !model_offered(settings, model_id) => {
            Some(ResolveFailure::ModelNotOffered)
        }
        Some(_) if !built => Some(ResolveFailure::BuildFailed),
        Some(_) => None,
    }
}

/// What a person reads when the local app has no provider. The control that
/// connects one is the AI model card's "Connect AI model" button under
/// Settings, Connections (`apps/web/src/features/settings/AiModelCard.tsx`);
/// AI settings only lists models. The words name the computer running
/// LedgerMind because a paired phone shows them too and has no such control.
pub const NO_PROVIDER_DETAIL_LOCAL: &str = "No AI provider is configured. On the computer running LedgerMind, open Settings, then Connections, and choose Connect AI model.";
/// The labels [`NO_PROVIDER_DETAIL_LOCAL`] walks through, in order, as the web
/// settings page renders them. `SettingsPage.test.tsx` checks the page against
/// the same labels.
pub const NO_PROVIDER_LOCAL_PATH: [&str; 3] = ["Settings", "Connections", "Connect AI model"];
/// What a person reads when a server has no provider: only a platform
/// administrator can choose one, in the admin console.
pub const NO_PROVIDER_DETAIL_SERVER: &str = "No AI provider is configured. A platform administrator sets one in the admin console under AI providers.";
/// What a person reads when the model their run chose has left the catalog.
/// Only a run whose client chose a model can see it: an automatic run keeps
/// its selector empty and follows the current default.
pub const MODEL_NOT_OFFERED_DETAIL: &str =
    "The model chosen for this run is no longer offered. Pick another model.";

/// Whether the value of [`crate::local::LOCAL_MODE_ENV`] marks the local app:
/// set and neither empty, `0` nor `false`.
fn is_local_mode(local: Option<&str>) -> bool {
    local
        .map(str::trim)
        .is_some_and(|v| !v.is_empty() && v != "0" && !v.eq_ignore_ascii_case("false"))
}

/// The no-provider wording for a process whose
/// [`crate::local::LOCAL_MODE_ENV`] holds `local`: the local app names its
/// own AI settings, a server names the admin console.
pub fn no_provider_detail_for(local: Option<&str>) -> &'static str {
    if is_local_mode(local) {
        NO_PROVIDER_DETAIL_LOCAL
    } else {
        NO_PROVIDER_DETAIL_SERVER
    }
}

/// [`no_provider_detail_for`] for this process.
pub fn no_provider_detail() -> &'static str {
    no_provider_detail_for(std::env::var(crate::local::LOCAL_MODE_ENV).ok().as_deref())
}

/// The wording a run stops with when it could not get a model, for a process
/// whose [`crate::local::LOCAL_MODE_ENV`] holds `local`. A missing provider and
/// a provider that cannot be built both name where to set one; a model that is
/// no longer offered asks for another.
pub fn resolve_failure_detail_for(failure: ResolveFailure, local: Option<&str>) -> &'static str {
    match failure {
        ResolveFailure::NoSettings | ResolveFailure::BuildFailed => no_provider_detail_for(local),
        ResolveFailure::ModelNotOffered => MODEL_NOT_OFFERED_DETAIL,
    }
}

/// Settings of the platform default provider chosen in the admin console.
/// When present they take precedence over the environment-derived settings.
static PLATFORM_LM_SETTINGS: std::sync::RwLock<Option<LMSettings>> = std::sync::RwLock::new(None);

/// Install (or clear, with `None`) the platform default provider settings.
pub fn set_platform_lm_settings(settings: Option<LMSettings>) {
    *PLATFORM_LM_SETTINGS
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = settings;
}

/// The platform default provider settings, when an operator selected one.
pub fn platform_lm_settings() -> Option<LMSettings> {
    PLATFORM_LM_SETTINGS
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
}

/// The settings every per-run LM construction must use: the admin-selected
/// platform default when one exists, otherwise the environment (unchanged
/// legacy behaviour).
pub fn effective_lm_settings() -> Result<LMSettings, CopilotConfigError> {
    match platform_lm_settings() {
        Some(settings) => Ok(settings),
        None => load_lm_settings(),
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
    fn wire_api_parses_and_round_trips_through_settings() {
        assert_eq!(WireApi::parse("responses"), Some(WireApi::Responses));
        assert_eq!(
            WireApi::parse(" chat_completions "),
            Some(WireApi::ChatCompletions)
        );
        assert_eq!(WireApi::parse("chat"), None);
        assert_eq!(WireApi::parse(""), None);
        let base = hosted_settings("https://x.example/v1", "m", "k");
        assert_eq!(base.wire_api(), WireApi::ChatCompletions);
        let responses = base.clone().with_wire_api(WireApi::Responses);
        assert_eq!(responses.wire_api(), WireApi::Responses);
        assert_ne!(base, responses);
        // chat_completions is the absent default: settings equal the original.
        assert_eq!(responses.with_wire_api(WireApi::ChatCompletions), base);
    }

    #[test]
    fn env_wire_api_override_is_validated() {
        let _guard = env_lock();
        clear_env();
        std::env::set_var(COPILOT_LM_WIRE_API_ENV, "responses");
        assert_eq!(env_wire_api().unwrap(), WireApi::Responses);
        std::env::set_var(COPILOT_LM_WIRE_API_ENV, "  ");
        assert_eq!(env_wire_api().unwrap(), WireApi::ChatCompletions);
        std::env::set_var(COPILOT_LM_WIRE_API_ENV, "bogus");
        let err = env_wire_api().unwrap_err();
        assert_eq!(err.variable_name, COPILOT_LM_WIRE_API_ENV);
        assert!(!err.to_string().contains("bogus"));
        std::env::remove_var(COPILOT_LM_WIRE_API_ENV);
    }

    /// What the fake OpenAI server answers: `parts` are the assistant text
    /// pieces (streamed as one delta each; the non-streaming reply carries the
    /// same text), `tool` an optional `(name, arguments)` call instead.
    #[derive(Clone, Default)]
    struct Script {
        parts: Vec<String>,
        tool: Option<(String, String)>,
        fault: Fault,
    }

    /// How the fake server misbehaves on a streaming request.
    #[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
    enum Fault {
        #[default]
        None,
        /// The streaming request is answered with HTTP 500.
        ServerError,
        /// The text deltas arrive, then the connection ends with no finish
        /// chunk, usage chunk, `[DONE]` or `response.completed`.
        Truncated,
        /// Responses wire only: the text deltas arrive, then `response.failed`
        /// instead of `response.completed`.
        ResponseFailed,
    }

    const FAKE_PROMPT_TOKENS: u64 = 7;
    const FAKE_COMPLETION_TOKENS: u64 = 5;

    fn sse_body(events: Vec<serde_json::Value>, terminate: bool) -> axum::response::Response {
        use axum::response::IntoResponse;
        let frames = events
            .into_iter()
            .map(|event| Ok::<_, std::convert::Infallible>(format!("data: {event}\n\n")))
            .chain(terminate.then(|| Ok("data: [DONE]\n\n".to_string())));
        (
            [(axum::http::header::CONTENT_TYPE, "text/event-stream")],
            axum::body::Body::from_stream(futures::stream::iter(frames)),
        )
            .into_response()
    }

    fn chat_reply(script: &Script, stream: bool) -> axum::response::Response {
        use axum::{response::IntoResponse, Json};
        use serde_json::json;
        let usage = json!({
            "prompt_tokens": FAKE_PROMPT_TOKENS,
            "completion_tokens": FAKE_COMPLETION_TOKENS,
            "total_tokens": FAKE_PROMPT_TOKENS + FAKE_COMPLETION_TOKENS,
        });
        if !stream {
            let message = match &script.tool {
                Some((name, args)) => json!({"role": "assistant", "content": null,
                    "tool_calls": [{"id": "call_1", "type": "function",
                        "function": {"name": name, "arguments": args}}]}),
                None => json!({"role": "assistant", "content": script.parts.concat()}),
            };
            let finish = if script.tool.is_some() {
                "tool_calls"
            } else {
                "stop"
            };
            return Json(json!({
                "id": "c1", "object": "chat.completion", "created": 1, "model": "m",
                "choices": [{"index": 0, "finish_reason": finish, "message": message}],
                "usage": usage
            }))
            .into_response();
        }
        let chunk = |delta: serde_json::Value, finish: serde_json::Value| {
            json!({"id": "c1", "object": "chat.completion.chunk", "created": 1, "model": "m",
                "choices": [{"index": 0, "delta": delta, "finish_reason": finish}]})
        };
        let mut events: Vec<serde_json::Value> = script
            .parts
            .iter()
            .map(|part| chunk(json!({"content": part}), json!(null)))
            .collect();
        if script.fault == Fault::Truncated {
            return sse_body(events, false);
        }
        if let Some((name, args)) = &script.tool {
            events.push(chunk(
                json!({"tool_calls": [{"index": 0, "id": "call_1", "type": "function",
                    "function": {"name": name, "arguments": args}}]}),
                json!(null),
            ));
            events.push(chunk(json!({}), json!("tool_calls")));
        } else {
            events.push(chunk(json!({}), json!("stop")));
        }
        events.push(
            json!({"id": "c1", "object": "chat.completion.chunk", "created": 1,
            "model": "m", "choices": [], "usage": usage}),
        );
        sse_body(events, true)
    }

    fn responses_reply(script: &Script, stream: bool) -> axum::response::Response {
        use axum::{response::IntoResponse, Json};
        use serde_json::json;
        let content: Vec<_> = script
            .parts
            .iter()
            .map(|part| json!({"type": "output_text", "text": part, "annotations": []}))
            .collect();
        let response = json!({
            "id": "resp_1", "object": "response", "created_at": 1,
            "status": "completed", "error": null, "incomplete_details": null,
            "instructions": null, "max_output_tokens": null, "model": "m",
            "usage": {"input_tokens": FAKE_PROMPT_TOKENS, "output_tokens": FAKE_COMPLETION_TOKENS,
                "total_tokens": FAKE_PROMPT_TOKENS + FAKE_COMPLETION_TOKENS,
                "input_tokens_details": {"cached_tokens": 0},
                "output_tokens_details": {"reasoning_tokens": 0}},
            "output": [{"type": "message", "id": "msg_1", "role": "assistant",
                "status": "completed", "content": content}],
            "tools": []
        });
        if !stream {
            return Json(response).into_response();
        }
        let mut events: Vec<serde_json::Value> = script
            .parts
            .iter()
            .enumerate()
            .map(|(index, part)| {
                json!({"type": "response.output_text.delta", "item_id": "msg_1",
                    "output_index": 0, "content_index": 0,
                    "sequence_number": index + 1, "delta": part})
            })
            .collect();
        let sequence_number = script.parts.len() + 1;
        match script.fault {
            Fault::Truncated => return sse_body(events, false),
            Fault::ResponseFailed => {
                let mut failed = response;
                failed["status"] = json!("failed");
                failed["error"] = json!({"code": "content_filter", "message": "blocked"});
                failed["usage"] = json!(null);
                events.push(json!({"type": "response.failed",
                    "sequence_number": sequence_number, "response": failed}));
            }
            Fault::None | Fault::ServerError => {
                events.push(json!({"type": "response.completed",
                    "sequence_number": sequence_number, "response": response}));
            }
        }
        sse_body(events, true)
    }

    /// A local OpenAI-shaped server recording which paths were hit and
    /// answering `script` (streaming when the request says `stream: true`).
    async fn fake_openai_with(
        script: std::sync::Arc<std::sync::Mutex<Script>>,
    ) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        use axum::{response::IntoResponse, routing::post, Json, Router};
        let hits = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let chat_hits = hits.clone();
        let resp_hits = hits.clone();
        let chat_script = script.clone();
        let app = Router::new()
            .route(
                "/v1/chat/completions",
                post(move |Json(body): Json<serde_json::Value>| {
                    let hits = chat_hits.clone();
                    let script = chat_script.lock().unwrap().clone();
                    async move {
                        hits.lock().unwrap().push("/v1/chat/completions".into());
                        if script.fault == Fault::ServerError && body["stream"] == true {
                            return axum::http::StatusCode::INTERNAL_SERVER_ERROR.into_response();
                        }
                        chat_reply(&script, body["stream"] == true)
                    }
                }),
            )
            .route(
                "/v1/responses",
                post(move |Json(body): Json<serde_json::Value>| {
                    let hits = resp_hits.clone();
                    let script = script.lock().unwrap().clone();
                    async move {
                        hits.lock().unwrap().push("/v1/responses".into());
                        if script.fault == Fault::ServerError && body["stream"] == true {
                            return axum::http::StatusCode::INTERNAL_SERVER_ERROR.into_response();
                        }
                        responses_reply(&script, body["stream"] == true)
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (format!("http://{addr}/v1"), hits)
    }

    async fn fake_openai() -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        let script = Script {
            parts: vec!["ok".to_string()],
            ..Script::default()
        };
        fake_openai_with(std::sync::Arc::new(std::sync::Mutex::new(script))).await
    }

    async fn probe(settings: &LMSettings) -> Result<(), String> {
        let lm = build_lm(settings).await.map_err(|e| e.to_string())?;
        let chat = dsir::Chat::new(vec![dsir::Message::user("ping")]);
        lm.call(chat, vec![])
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// The Anthropic Messages wire posts to `{base}/v1/messages` with the
    /// `x-api-key` and `anthropic-version` headers, given the stored `/v1` base.
    #[tokio::test]
    async fn anthropic_messages_wire_posts_to_v1_messages_with_anthropic_headers() {
        use axum::{http::HeaderMap, routing::post, Json, Router};
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<(String, String)>::new()));
        let recorder = seen.clone();
        let sent = std::sync::Arc::new(std::sync::Mutex::new(Vec::<serde_json::Value>::new()));
        let bodies = sent.clone();
        let app = Router::new().route(
            "/claude/v1/messages",
            post(
                move |headers: HeaderMap, Json(body): Json<serde_json::Value>| {
                    let recorder = recorder.clone();
                    bodies.lock().unwrap().push(body);
                    async move {
                        let header = |name: &str| {
                            headers
                                .get(name)
                                .and_then(|v| v.to_str().ok())
                                .unwrap_or_default()
                                .to_string()
                        };
                        recorder
                            .lock()
                            .unwrap()
                            .push((header("x-api-key"), header("anthropic-version")));
                        Json(serde_json::json!({
                            "id": "msg_1", "type": "message", "role": "assistant", "model": "m",
                            "content": [{"type": "text", "text": "ok"}],
                            "stop_reason": "end_turn", "stop_sequence": null,
                            "usage": {"input_tokens": 3, "output_tokens": 1}
                        }))
                    }
                },
            ),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let settings = hosted_settings(format!("http://{addr}/claude/v1"), "m", "test-key")
            .with_wire_api(WireApi::AnthropicMessages);
        assert_eq!(settings.wire_api(), WireApi::AnthropicMessages);
        probe(&settings).await.expect("anthropic messages probe");
        assert_eq!(
            seen.lock().unwrap().as_slice(),
            [("test-key".to_string(), "2023-06-01".to_string())]
        );
        // Newer Claude models answer 400 to a `temperature`, so none is sent.
        let sent = sent.lock().unwrap();
        assert!(sent[0].get("temperature").is_none(), "{}", sent[0]);
    }

    /// A dotted tool name reaches the Messages server in its wire-safe form,
    /// and a `tool_use` answer under that wire name comes back as the original.
    #[tokio::test]
    async fn anthropic_messages_wire_maps_dotted_tool_names_both_ways() {
        use axum::{response::IntoResponse, routing::post, Json, Router};
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let recorder = seen.clone();
        let app = Router::new().route(
            "/claude/v1/messages",
            post(move |Json(body): Json<serde_json::Value>| {
                let recorder = recorder.clone();
                async move {
                    let names: Vec<String> = body["tools"]
                        .as_array()
                        .map(|tools| {
                            tools
                                .iter()
                                .filter_map(|t| t["name"].as_str().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default();
                    let rejected = names.iter().any(|n| {
                        !n.chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                    });
                    *recorder.lock().unwrap() = names;
                    if rejected {
                        return (
                            axum::http::StatusCode::BAD_REQUEST,
                            Json(serde_json::json!({"error": {"type": "invalid_request_error"}})),
                        )
                            .into_response();
                    }
                    Json(serde_json::json!({
                        "id": "msg_1", "type": "message", "role": "assistant", "model": "m",
                        "content": [{"type": "tool_use", "id": "toolu_1",
                            "name": "sme_cash_movement", "input": {}}],
                        "stop_reason": "tool_use", "stop_sequence": null,
                        "usage": {"input_tokens": 3, "output_tokens": 1}
                    }))
                    .into_response()
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let settings = hosted_settings(format!("http://{addr}/claude/v1"), "m", "test-key")
            .with_wire_api(WireApi::AnthropicMessages);
        let lm = build_lm(&settings).await.expect("lm builds");

        struct DottedTool;
        impl rig::tool::ToolDyn for DottedTool {
            fn name(&self) -> String {
                "sme.cash_movement".to_string()
            }
            fn definition<'a>(
                &'a self,
                _prompt: String,
            ) -> rig::wasm_compat::WasmBoxedFuture<'a, rig::completion::ToolDefinition>
            {
                Box::pin(async {
                    rig::completion::ToolDefinition {
                        name: "sme.cash_movement".to_string(),
                        description: "d".to_string(),
                        parameters: serde_json::json!({"type": "object", "properties": {}}),
                    }
                })
            }
            fn call<'a>(
                &'a self,
                _args: String,
            ) -> rig::wasm_compat::WasmBoxedFuture<'a, Result<String, rig::tool::ToolError>>
            {
                Box::pin(async { Ok(String::new()) })
            }
        }
        let tools: Vec<std::sync::Arc<dyn rig::tool::ToolDyn>> =
            vec![std::sync::Arc::new(DottedTool)];
        let response = lm
            .call_with_tool_loop_mode(one_user_chat(), tools, dsir::ToolLoopMode::CallerManaged)
            .await
            .expect("the wire-safe name is accepted and the call succeeds");

        assert_eq!(seen.lock().unwrap().as_slice(), ["sme_cash_movement"]);
        assert_eq!(response.tool_calls.len(), 1);
        assert_eq!(response.tool_calls[0].function.name, "sme.cash_movement");
    }

    /// A Claude model that thinks by default opens a streamed tool step with a
    /// signed thinking block. The next step must still be accepted: no thinking
    /// block is replayed without its signature (rig loses it), so none is sent.
    #[tokio::test]
    async fn anthropic_messages_wire_continues_a_tool_step_that_started_with_thinking() {
        use axum::{response::IntoResponse, routing::post, Json, Router};

        // Haiku 5.5 sends empty thinking text by default; summaries are not.
        for thinking in ["", "weighing the invoices"] {
            let sent = std::sync::Arc::new(std::sync::Mutex::new(Vec::<serde_json::Value>::new()));
            let recorder = sent.clone();
            let app = Router::new().route(
                "/claude/v1/messages",
                post(move |Json(body): Json<serde_json::Value>| {
                    let recorder = recorder.clone();
                    async move {
                        let unsigned = body["messages"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|m| m["content"].as_array())
                            .flatten()
                            .any(|b| b["type"] == "thinking" && !b["signature"].is_string());
                        recorder.lock().unwrap().push(body);
                        if unsigned {
                            return (
                                axum::http::StatusCode::BAD_REQUEST,
                                "thinking.signature: Field required",
                            )
                                .into_response();
                        }
                        let events = [
                            serde_json::json!({"type": "message_start", "message": {
                                "id": "msg_1", "type": "message", "role": "assistant",
                                "model": "m", "content": [], "stop_reason": null,
                                "stop_sequence": null,
                                "usage": {"input_tokens": 3, "output_tokens": 1}}}),
                            serde_json::json!({"type": "content_block_start", "index": 0,
                                "content_block": {"type": "thinking", "thinking": "",
                                    "signature": ""}}),
                            serde_json::json!({"type": "content_block_delta", "index": 0,
                                "delta": {"type": "thinking_delta", "thinking": thinking}}),
                            serde_json::json!({"type": "content_block_delta", "index": 0,
                                "delta": {"type": "signature_delta", "signature": "sig"}}),
                            serde_json::json!({"type": "content_block_stop", "index": 0}),
                            serde_json::json!({"type": "content_block_start", "index": 1,
                                "content_block": {"type": "tool_use", "id": "toolu_1",
                                    "name": "app_reads", "input": {}}}),
                            serde_json::json!({"type": "content_block_delta", "index": 1,
                                "delta": {"type": "input_json_delta", "partial_json": "{}"}}),
                            serde_json::json!({"type": "content_block_stop", "index": 1}),
                            serde_json::json!({"type": "message_delta",
                                "delta": {"stop_reason": "tool_use", "stop_sequence": null},
                                "usage": {"output_tokens": 5}}),
                            serde_json::json!({"type": "message_stop"}),
                        ];
                        let stream: String = events
                            .iter()
                            .map(|e| {
                                format!(
                                    "event: {}\ndata: {e}\n\n",
                                    e["type"].as_str().unwrap_or_default()
                                )
                            })
                            .collect();
                        (
                            [(axum::http::header::CONTENT_TYPE, "text/event-stream")],
                            stream,
                        )
                            .into_response()
                    }
                }),
            );
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            tokio::spawn(async move {
                let _ = axum::serve(listener, app).await;
            });
            let settings = hosted_settings(format!("http://{addr}/claude/v1"), "m", "test-key")
                .with_wire_api(WireApi::AnthropicMessages);
            let lm = build_lm(&settings).await.expect("lm builds");

            let step = |chat: dsir::Chat| {
                let (tx, mut rx) = tokio::sync::mpsc::channel::<String>(8);
                let lm = &lm;
                async move {
                    let drain = async { while rx.recv().await.is_some() {} };
                    let call = lm.stream_with_tool_loop_mode(
                        chat,
                        vec![],
                        dsir::ToolLoopMode::CallerManaged,
                        tx,
                    );
                    tokio::join!(call, drain).0
                }
            };
            let first = step(one_user_chat()).await.expect("first step");
            let call = first.tool_calls[0].clone();
            let mut chat = first.chat;
            chat.push_message(dsir::Message::tool_result(
                rig::completion::message::ToolResult {
                    id: call.id.clone(),
                    call_id: call.call_id.clone(),
                    content: rig::OneOrMany::one(
                        rig::completion::message::ToolResultContent::text("[]"),
                    ),
                },
            ));
            step(chat)
                .await
                .unwrap_or_else(|e| panic!("second step with thinking {thinking:?}: {e}"));

            let sent = sent.lock().unwrap();
            let replayed = &sent[1]["messages"][1]["content"];
            assert_eq!(replayed.as_array().map(Vec::len), Some(1), "{replayed}");
            assert_eq!(replayed[0]["type"], "tool_use", "{replayed}");
        }
    }

    #[tokio::test]
    async fn responses_wire_posts_to_responses_and_chat_wire_to_chat_completions() {
        let (base, hits) = fake_openai().await;
        let hosted = hosted_settings(format!("{base}/"), "m", "test-key");

        // Default (and explicit) chat_completions: the original path.
        probe(&hosted).await.expect("chat completions probe");
        assert_eq!(hits.lock().unwrap().as_slice(), ["/v1/chat/completions"]);

        // Responses: same provider config, different endpoint and parser.
        hits.lock().unwrap().clear();
        probe(&hosted.clone().with_wire_api(WireApi::Responses))
            .await
            .expect("responses probe");
        assert_eq!(hits.lock().unwrap().as_slice(), ["/v1/responses"]);

        // Azure v1 base URLs go through the same switch.
        hits.lock().unwrap().clear();
        let azure = LMSettings {
            provider: PROVIDER_AZURE_OPENAI.to_string(),
            params: BTreeMap::from([
                (AZURE_OPENAI_ENDPOINT_ENV.to_string(), base.clone()),
                (AZURE_OPENAI_API_KEY_ENV.to_string(), "k".to_string()),
                (AZURE_OPENAI_DEPLOYMENT_ENV.to_string(), "dep".to_string()),
                (AZURE_OPENAI_API_VERSION_ENV.to_string(), "v1".to_string()),
            ]),
        }
        .with_wire_api(WireApi::Responses);
        probe(&azure).await.expect("azure responses probe");
        assert_eq!(hits.lock().unwrap().as_slice(), ["/v1/responses"]);
    }

    async fn lm_for(base: &str, wire: WireApi) -> dsir::LM {
        let settings = hosted_settings(format!("{base}/"), "m", "test-key").with_wire_api(wire);
        build_lm(&settings).await.expect("lm builds")
    }

    fn one_user_chat() -> dsir::Chat {
        dsir::Chat::new(vec![dsir::Message::user("ping")])
    }

    /// Run a streaming call through a capacity-1 channel (so every chunk waits
    /// for the consumer) and return the chunks in arrival order plus the
    /// response.
    async fn stream_collect(lm: &dsir::LM) -> (Vec<String>, Result<dsir::LMResponse, String>) {
        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        let consumer = tokio::spawn(async move {
            let mut chunks = Vec::new();
            while let Some(chunk) = rx.recv().await {
                chunks.push(chunk);
            }
            chunks
        });
        let response = lm
            .stream_with_tool_loop_mode(
                one_user_chat(),
                vec![],
                dsir::ToolLoopMode::CallerManaged,
                tx,
            )
            .await
            .map_err(|err| err.to_string());
        (consumer.await.expect("consumer ends"), response)
    }

    async fn plain_call(lm: &dsir::LM) -> dsir::LMResponse {
        lm.call_with_tool_loop_mode(one_user_chat(), vec![], dsir::ToolLoopMode::CallerManaged)
            .await
            .expect("non-streaming call")
    }

    fn script_of(parts: &[&str]) -> std::sync::Arc<std::sync::Mutex<Script>> {
        std::sync::Arc::new(std::sync::Mutex::new(Script {
            parts: parts.iter().map(|part| part.to_string()).collect(),
            ..Script::default()
        }))
    }

    #[tokio::test]
    async fn both_wires_forward_chunks_in_order_and_match_the_non_streaming_result() {
        let parts = ["Hel", "lo, ", "wor", "ld"];
        let (base, hits) = fake_openai_with(script_of(&parts)).await;
        for wire in [WireApi::ChatCompletions, WireApi::Responses] {
            let lm = lm_for(&base, wire).await;
            let (chunks, response) = stream_collect(&lm).await;
            let response = response.expect("streaming call");
            assert_eq!(chunks, parts, "{wire:?} forwards each delta, in order");
            assert_eq!(response.output.content(), "Hello, world");
            assert!(response.tool_calls.is_empty());
            assert_eq!(
                response.usage.total_tokens,
                FAKE_PROMPT_TOKENS + FAKE_COMPLETION_TOKENS,
                "{wire:?} reports the provider's usage"
            );
            assert_eq!(response.usage.prompt_tokens, FAKE_PROMPT_TOKENS);

            let plain = plain_call(&lm).await;
            assert_eq!(plain.output.content(), response.output.content());
            assert_eq!(plain.usage.total_tokens, response.usage.total_tokens);
            assert_eq!(plain.chat.len(), response.chat.len());
        }
        assert_eq!(hits.lock().unwrap().len(), 4);
    }

    #[tokio::test]
    async fn two_text_blocks_in_a_non_streaming_response_are_joined_not_last_wins() {
        let (base, _) = fake_openai_with(script_of(&["first ", "second"])).await;
        let lm = lm_for(&base, WireApi::Responses).await;
        let plain = plain_call(&lm).await;
        assert_eq!(plain.output.content(), "first second");
    }

    #[tokio::test]
    async fn tool_call_responses_still_classify_as_tool_calls_and_forward_no_text() {
        let script = std::sync::Arc::new(std::sync::Mutex::new(Script {
            parts: Vec::new(),
            tool: Some(("lookup".to_string(), "{\"id\":42}".to_string())),
            ..Script::default()
        }));
        let (base, _) = fake_openai_with(script).await;
        let lm = lm_for(&base, WireApi::ChatCompletions).await;

        let (chunks, response) = stream_collect(&lm).await;
        let response = response.expect("streaming call");
        assert!(
            chunks.is_empty(),
            "tool-call deltas are not text: {chunks:?}"
        );
        assert_eq!(response.tool_calls.len(), 1);
        assert_eq!(response.tool_calls[0].function.name, "lookup");
        assert_eq!(
            response.tool_calls[0].function.arguments,
            serde_json::json!({"id": 42})
        );

        let plain = plain_call(&lm).await;
        assert_eq!(plain.tool_calls.len(), 1);
        assert_eq!(plain.tool_calls[0].function.name, "lookup");
        assert_eq!(
            plain.tool_calls[0].function.arguments,
            response.tool_calls[0].function.arguments
        );
    }

    fn faulty_script(fault: Fault) -> std::sync::Arc<std::sync::Mutex<Script>> {
        std::sync::Arc::new(std::sync::Mutex::new(Script {
            parts: vec!["par".to_string(), "tial".to_string()],
            fault,
            ..Script::default()
        }))
    }

    #[tokio::test]
    async fn a_provider_error_on_the_streaming_request_is_an_error_on_both_wires() {
        let (base, hits) = fake_openai_with(faulty_script(Fault::ServerError)).await;
        for wire in [WireApi::ChatCompletions, WireApi::Responses] {
            let lm = lm_for(&base, wire).await;
            let (chunks, response) = stream_collect(&lm).await;
            assert!(response.is_err(), "{wire:?} must surface the HTTP 500");
            assert!(chunks.is_empty(), "{wire:?} forwarded {chunks:?}");
        }
        assert_eq!(hits.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn a_stream_that_ends_without_completion_is_an_error_not_a_truncated_answer() {
        let cases = [
            (WireApi::ChatCompletions, Fault::Truncated),
            (WireApi::Responses, Fault::Truncated),
            (WireApi::Responses, Fault::ResponseFailed),
        ];
        for (wire, fault) in cases {
            let (base, _) = fake_openai_with(faulty_script(fault)).await;
            let lm = lm_for(&base, wire).await;
            let (chunks, response) = stream_collect(&lm).await;
            let err = response.expect_err(&format!("{wire:?} {fault:?} must not succeed"));
            assert!(err.contains("without reporting completion"), "{err}");
            // The text that did arrive was still forwarded, never dropped.
            assert_eq!(chunks.concat(), "partial", "{wire:?} {fault:?}");
        }
    }

    #[tokio::test]
    async fn a_stalled_consumer_stalls_the_provider_and_no_chunk_is_dropped() {
        let parts = ["a", "b", "c", "d", "e"];
        let (base, _) = fake_openai_with(script_of(&parts)).await;
        for wire in [WireApi::ChatCompletions, WireApi::Responses] {
            let lm = lm_for(&base, wire).await;
            let (tx, mut rx) = tokio::sync::mpsc::channel(1);
            let call = tokio::spawn(async move {
                lm.stream_with_tool_loop_mode(
                    one_user_chat(),
                    vec![],
                    dsir::ToolLoopMode::CallerManaged,
                    tx,
                )
                .await
                .map_err(|err| err.to_string())
            });

            // Nobody reads: the first chunk fills the channel and the next
            // `send().await` parks the call, so it cannot finish.
            let filled = async {
                while rx.is_empty() {
                    tokio::task::yield_now().await;
                }
            };
            tokio::time::timeout(std::time::Duration::from_secs(10), filled)
                .await
                .expect("the first chunk arrives");
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            assert!(!call.is_finished(), "{wire:?} must wait for the consumer");
            assert_eq!(rx.len(), 1, "{wire:?} holds one chunk, drops none");

            let mut chunks = Vec::new();
            while let Some(chunk) = rx.recv().await {
                chunks.push(chunk);
            }
            let response = call.await.expect("call joins").expect("call completes");
            assert_eq!(chunks, parts, "{wire:?} delivers every chunk in order");
            assert_eq!(response.output.content(), "abcde");
        }
    }

    async fn scripted_lm() -> (dsir::LM, dsir::TestCompletionModel) {
        let model = dsir::TestCompletionModel::new([]);
        let lm = build_lm(&LMSettings {
            provider: PROVIDER_MOCK.to_string(),
            params: BTreeMap::new(),
        })
        .await
        .expect("mock binds")
        .with_client(dsir::LMClient::Test(model.clone()))
        .await
        .expect("client swaps");
        (lm, model)
    }

    #[tokio::test]
    async fn test_model_push_stream_emits_chunks_in_order_with_the_delays() {
        let (lm, model) = scripted_lm().await;
        let delay = std::time::Duration::from_millis(30);
        let usage = {
            let mut usage = rig::completion::Usage::new();
            usage.input_tokens = 11;
            usage.output_tokens = 4;
            usage.total_tokens = 15;
            usage
        };
        model.push_stream(
            vec!["a".to_string(), "bc".to_string(), "d".to_string()],
            delay,
            usage,
        );

        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        let started = std::time::Instant::now();
        let consumer = tokio::spawn(async move {
            let mut seen = Vec::new();
            while let Some(chunk) = rx.recv().await {
                seen.push((chunk, started.elapsed()));
            }
            seen
        });
        let response = lm
            .stream_with_tool_loop_mode(
                one_user_chat(),
                vec![],
                dsir::ToolLoopMode::CallerManaged,
                tx,
            )
            .await
            .expect("scripted stream");
        let seen = consumer.await.unwrap();

        let texts: Vec<&str> = seen.iter().map(|(text, _)| text.as_str()).collect();
        assert_eq!(texts, ["a", "bc", "d"]);
        for (index, (_, at)) in seen.iter().enumerate() {
            assert!(
                *at >= delay * (index as u32 + 1),
                "chunk {index} arrived at {at:?}"
            );
        }
        assert_eq!(response.output.content(), "abcd");
        assert_eq!(response.usage.total_tokens, 15);
        assert_eq!(response.usage.prompt_tokens, 11);

        // The same script answered without streaming returns the joined text.
        model.push_stream(
            vec!["x".to_string(), "y".to_string()],
            delay,
            rig::completion::Usage::new(),
        );
        assert_eq!(plain_call(&lm).await.output.content(), "xy");
    }

    #[tokio::test]
    async fn test_model_push_response_streams_as_a_single_chunk_and_tool_calls_stay_silent() {
        let (lm, model) = scripted_lm().await;
        model.push_response(rig::completion::AssistantContent::text("whole answer"));
        let (chunks, response) = stream_collect(&lm).await;
        assert_eq!(chunks, ["whole answer"]);
        assert_eq!(response.unwrap().output.content(), "whole answer");

        model.push_response(rig::completion::AssistantContent::tool_call(
            "call_1",
            "lookup",
            serde_json::json!({"id": 1}),
        ));
        let (chunks, response) = stream_collect(&lm).await;
        assert!(chunks.is_empty());
        assert_eq!(response.unwrap().tool_calls.len(), 1);

        assert!(
            stream_collect(&lm).await.1.is_err(),
            "an empty queue is an error, not a hang"
        );
    }

    #[tokio::test]
    async fn test_model_push_stream_then_error_emits_its_chunks_and_then_fails() {
        let (lm, model) = scripted_lm().await;
        model.push_stream_then_error(
            vec!["par".to_string(), "tial".to_string()],
            std::time::Duration::ZERO,
            "provider dropped the stream",
        );
        let (chunks, response) = stream_collect(&lm).await;
        assert_eq!(chunks, ["par", "tial"]);
        let error = response.expect_err("the stream fails after its chunks");
        assert!(error.contains("provider dropped the stream"), "{error}");

        model.push_stream_then_error(
            vec!["x".to_string()],
            std::time::Duration::ZERO,
            "provider dropped the stream",
        );
        let plain = lm
            .call_with_tool_loop_mode(one_user_chat(), vec![], dsir::ToolLoopMode::CallerManaged)
            .await;
        assert!(plain.is_err(), "a non-streaming call fails the same way");
    }

    #[tokio::test]
    async fn test_model_streams_narration_then_returns_the_tool_call() {
        let (lm, model) = scripted_lm().await;
        model.push_stream_then_tool_call(
            vec!["Let me ".to_string(), "check.".to_string()],
            std::time::Duration::ZERO,
            rig::completion::AssistantContent::tool_call(
                "call_1",
                "lookup",
                serde_json::json!({"id": 1}),
            ),
            rig::completion::Usage::new(),
        );
        let (chunks, response) = stream_collect(&lm).await;
        assert_eq!(chunks, ["Let me ", "check."]);
        let response = response.unwrap();
        assert_eq!(response.tool_calls.len(), 1);
        assert_eq!(response.tool_calls[0].function.name, "lookup");
    }

    #[tokio::test]
    async fn streaming_rejects_the_auto_tool_loop_and_survives_a_hung_up_consumer() {
        let (lm, model) = scripted_lm().await;
        model.push_response(rig::completion::AssistantContent::text("x"));
        let (tx, _rx) = tokio::sync::mpsc::channel(1);
        let err = lm
            .stream_with_tool_loop_mode(one_user_chat(), vec![], dsir::ToolLoopMode::Auto, tx)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("CallerManaged"), "{err}");

        // A consumer that has gone away stops the forwarding, not the call.
        let (tx, rx) = tokio::sync::mpsc::channel(1);
        drop(rx);
        let response = lm
            .stream_with_tool_loop_mode(
                one_user_chat(),
                vec![],
                dsir::ToolLoopMode::CallerManaged,
                tx,
            )
            .await
            .expect("call completes");
        assert_eq!(response.output.content(), "x");
    }

    // Property 3.4a: streaming preserves text. For any split of any unicode
    // string into non-empty SSE chunks, the forwarded chunks concatenate to the
    // original and the final text equals it, on the Chat Completions and the
    // Responses wire, and equals the non-streaming result.
    // Validates: Requirements 3.4
    proptest! {
        #![proptest_config(config())]

        #[test]
        fn streamed_chunks_concatenate_to_the_final_text_on_both_wires(
            parts in proptest::collection::vec("\\PC{1,6}", 1..8),
        ) {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async {
                let original: String = parts.concat();
                let script = std::sync::Arc::new(std::sync::Mutex::new(Script {
                    parts: parts.clone(),
                    ..Script::default()
                }));
                let (base, _) = fake_openai_with(script).await;
                for wire in [WireApi::ChatCompletions, WireApi::Responses] {
                    let lm = lm_for(&base, wire).await;
                    let (chunks, response) = stream_collect(&lm).await;
                    let response = response.expect("streaming call");
                    prop_assert_eq!(&chunks.concat(), &original);
                    prop_assert_eq!(&response.output.content(), &original);
                    let plain = plain_call(&lm).await;
                    prop_assert_eq!(&plain.output.content(), &original);
                }
                Ok(())
            })?;
        }
    }

    #[test]
    fn provider_label_prefers_the_platform_code_and_cuts_on_a_char_boundary() {
        let mut settings = hosted_settings("https://x.example/v1", "m", "k");
        assert_eq!(provider_label(&settings), PROVIDER_HOSTED);
        settings.params.insert(
            PLATFORM_PROVIDER_CODE_PARAM.to_string(),
            "azure-main".into(),
        );
        assert_eq!(provider_label(&settings), "azure-main");
        // A blank code falls back to the kind.
        settings
            .params
            .insert(PLATFORM_PROVIDER_CODE_PARAM.to_string(), "  ".into());
        assert_eq!(provider_label(&settings), PROVIDER_HOSTED);
        // 70 two-byte characters: cut to 63 characters, not 63 bytes.
        let long = "é".repeat(70);
        settings
            .params
            .insert(PLATFORM_PROVIDER_CODE_PARAM.to_string(), long);
        let label = provider_label(&settings);
        assert_eq!(label.chars().count(), PROVIDER_LABEL_MAX);
        assert_eq!(label, "é".repeat(PROVIDER_LABEL_MAX));
    }

    /// The kind live evals compare with is exactly the `provider_id` the
    /// models endpoint publishes, for every kind, whatever the admin code.
    #[test]
    fn provider_kind_is_the_provider_id_the_models_endpoint_publishes() {
        let azure = LMSettings {
            provider: PROVIDER_AZURE_OPENAI.to_string(),
            params: BTreeMap::from([(AZURE_OPENAI_DEPLOYMENT_ENV.to_string(), "dep".to_string())]),
        };
        let mock = LMSettings {
            provider: PROVIDER_MOCK.to_string(),
            params: BTreeMap::new(),
        };
        let mut hosted = hosted_settings("https://x.example/v1", "m", "k");
        hosted.params.insert(
            PLATFORM_PROVIDER_CODE_PARAM.to_string(),
            "openai-main".into(),
        );
        for (settings, kind, model) in [
            (&mock, PROVIDER_MOCK, "openai:gpt-4o-mini"),
            (&azure, PROVIDER_AZURE_OPENAI, "dep"),
            (&hosted, PROVIDER_HOSTED, "m"),
        ] {
            let models = advertised_models(settings);
            assert_eq!(models.len(), 1);
            assert_eq!(provider_kind(settings), Some(kind));
            assert_eq!(models[0]["provider_id"], kind);
            assert_eq!(models[0]["model_id"], model);
            assert!(catalog_model_ids(settings).iter().any(|m| m == model));
        }
        let other = LMSettings {
            provider: "other".to_string(),
            params: BTreeMap::new(),
        };
        assert_eq!(provider_kind(&other), None);
        assert!(advertised_models(&other).is_empty());
    }

    #[tokio::test]
    async fn the_provider_output_limit_reaches_the_model_and_defaults_to_4096() {
        let plain = hosted_settings("https://x.example/v1", "m", "k");
        assert_eq!(
            build_lm(&plain).await.unwrap().max_tokens,
            DEFAULT_MAX_OUTPUT_TOKENS
        );
        let limited =
            plain.with_limits(Some(12_000), Some(200_000), ProviderCapabilities::default());
        assert_eq!(build_lm(&limited).await.unwrap().max_tokens, 12_000);
    }

    #[test]
    fn models_catalog_publishes_recorded_limits_and_capabilities() {
        let plain = hosted_settings("https://x.example/v1", "m", "k");
        let model = &advertised_models(&plain)[0];
        assert_eq!(model["vision"], false);
        assert_eq!(model["documents"], false);
        assert_eq!(model["max_output_tokens"], DEFAULT_MAX_OUTPUT_TOKENS);
        assert!(model["context_window"].is_null());

        let rich = plain.with_limits(
            Some(8192),
            Some(200_000),
            ProviderCapabilities {
                vision: Some(true),
                documents: Some(true),
                tools: Some(false),
                ..Default::default()
            },
        );
        let model = &advertised_models(&rich)[0];
        assert_eq!(model["vision"], true);
        assert_eq!(model["documents"], true);
        assert_eq!(model["tools"], false);
        assert_eq!(model["max_output_tokens"], 8192);
        assert_eq!(model["context_window"], 200_000);
        // Clearing the limits removes the params instead of storing zeros.
        let cleared = rich.with_limits(None, None, ProviderCapabilities::default());
        assert_eq!(cleared.max_output_tokens(), None);
        assert_eq!(cleared.context_window(), None);
        assert_eq!(cleared.capabilities(), ProviderCapabilities::default());
    }

    #[tokio::test]
    async fn model_label_is_the_served_model_bounded_to_127_chars() {
        let mut lm = build_lm(&LMSettings {
            provider: PROVIDER_MOCK.to_string(),
            params: BTreeMap::new(),
        })
        .await
        .expect("mock binds");
        assert_eq!(model_label(&lm), "openai:gpt-4o-mini");
        lm.model = "ü".repeat(200);
        assert_eq!(model_label(&lm), "ü".repeat(MODEL_LABEL_MAX));
    }

    fn catalog_settings(ids: &[&str]) -> LMSettings {
        let mut settings = hosted_settings("https://x.example/v1", ids[0], "k");
        settings.params.insert(
            PLATFORM_MODEL_IDS_PARAM.to_string(),
            serde_json::to_string(ids).unwrap(),
        );
        settings
    }

    #[test]
    fn classify_resolution_covers_every_outcome() {
        let settings = catalog_settings(&["gpt-4o", "gpt-4o-mini"]);
        assert_eq!(
            classify_resolution(None, Some("gpt-4o"), false),
            Some(ResolveFailure::NoSettings)
        );
        assert_eq!(
            classify_resolution(None, None, true),
            Some(ResolveFailure::NoSettings),
            "no settings wins even if something was built"
        );
        assert_eq!(
            classify_resolution(Some(&settings), Some("retired-model"), false),
            Some(ResolveFailure::ModelNotOffered)
        );
        assert_eq!(
            classify_resolution(Some(&settings), Some("gpt-4o"), false),
            Some(ResolveFailure::BuildFailed)
        );
        assert_eq!(
            classify_resolution(Some(&settings), None, false),
            Some(ResolveFailure::BuildFailed)
        );
        assert_eq!(
            classify_resolution(Some(&settings), Some("gpt-4o-mini"), true),
            None
        );
        // An auto run (no selector) is always offered the default model.
        assert_eq!(classify_resolution(Some(&settings), None, true), None);
    }

    #[test]
    fn no_provider_detail_names_the_local_or_server_place() {
        for local in [Some("1"), Some("true"), Some(" yes ")] {
            assert_eq!(no_provider_detail_for(local), NO_PROVIDER_DETAIL_LOCAL);
        }
        for server in [None, Some(""), Some("  "), Some("0"), Some("FALSE")] {
            assert_eq!(no_provider_detail_for(server), NO_PROVIDER_DETAIL_SERVER);
        }
        // The local words walk the settings page's own labels in order and
        // never send the person to AI settings, which cannot connect one.
        let mut rest = NO_PROVIDER_DETAIL_LOCAL;
        for label in NO_PROVIDER_LOCAL_PATH {
            let at = rest
                .find(label)
                .unwrap_or_else(|| panic!("local detail lacks {label:?} in order"));
            rest = &rest[at + label.len()..];
        }
        assert!(!NO_PROVIDER_DETAIL_LOCAL.contains("AI settings"));
        assert!(!NO_PROVIDER_DETAIL_LOCAL.contains("this app"));
        assert!(NO_PROVIDER_DETAIL_SERVER.contains("admin console"));
        assert!(NO_PROVIDER_DETAIL_SERVER.contains("AI providers"));
    }

    #[test]
    fn resolve_failure_detail_maps_each_failure() {
        for local in [None, Some("1")] {
            let place = no_provider_detail_for(local);
            assert_eq!(
                resolve_failure_detail_for(ResolveFailure::NoSettings, local),
                place
            );
            assert_eq!(
                resolve_failure_detail_for(ResolveFailure::BuildFailed, local),
                place
            );
            assert_eq!(
                resolve_failure_detail_for(ResolveFailure::ModelNotOffered, local),
                MODEL_NOT_OFFERED_DETAIL
            );
        }
    }

    #[tokio::test]
    async fn test_model_with_usage_reports_each_usage_in_order_and_new_reports_zero() {
        let usage = |input: u64, output: u64| {
            let mut usage = rig::completion::Usage::new();
            usage.input_tokens = input;
            usage.output_tokens = output;
            usage.total_tokens = input + output;
            usage
        };
        let model = dsir::TestCompletionModel::with_usage(
            [
                rig::completion::AssistantContent::text("first"),
                rig::completion::AssistantContent::text("second"),
                rig::completion::AssistantContent::text("third"),
            ],
            vec![usage(10, 2), usage(30, 4)],
        );
        let (lm, _) = scripted_lm().await;
        let lm = lm
            .with_client(dsir::LMClient::Test(model))
            .await
            .expect("client swaps");
        let first = plain_call(&lm).await;
        assert_eq!(first.output.content(), "first");
        assert_eq!(
            (first.usage.prompt_tokens, first.usage.completion_tokens),
            (10, 2)
        );
        let second = plain_call(&lm).await;
        assert_eq!(second.output.content(), "second");
        assert_eq!(
            (second.usage.prompt_tokens, second.usage.completion_tokens),
            (30, 4)
        );
        let third = plain_call(&lm).await;
        assert_eq!(third.output.content(), "third");
        assert_eq!(third.usage.total_tokens, 0, "no usage left reports zero");

        let (lm, _) = scripted_lm().await;
        let plain = dsir::TestCompletionModel::new([rig::completion::AssistantContent::text("x")]);
        let lm = lm
            .with_client(dsir::LMClient::Test(plain))
            .await
            .expect("client swaps");
        assert_eq!(plain_call(&lm).await.usage.total_tokens, 0);
    }

    /// The first-writer rule `record_run_effective` applies in SQL
    /// (`COALESCE(column, new)`), over one column.
    fn first_writer(current: Option<String>, new: Option<String>) -> Option<String> {
        current.or(new)
    }

    // Property 13: effective record and selector independence. Provider and
    // model labels are total and bounded (at most 63 and 127 characters,
    // valid UTF-8, a prefix of the source); the modelled first-writer record
    // keeps the first non-null value of each column under any interleaving of
    // writes; and model selection (catalog check and resolution class) is a
    // function of the run's selector and the current settings only: adding
    // the accounting provider code to the settings never changes it.
    // Validates: Requirements 5.1
    proptest! {
        #![proptest_config(config())]

        #[test]
        fn labels_are_bounded_records_keep_the_first_writer_and_selection_ignores_accounting(
            kind in prop_oneof![
                Just(PROVIDER_MOCK.to_string()),
                Just(PROVIDER_AZURE_OPENAI.to_string()),
                Just(PROVIDER_HOSTED.to_string()),
                "\\PC{0,80}",
            ],
            code in proptest::option::of("\\PC{0,90}"),
            model in "\\PC{0,200}",
            writes in proptest::collection::vec(
                ("\\PC{1,8}", proptest::option::of("\\PC{1,8}")),
                0..10,
            ),
            catalog in proptest::collection::vec("[a-z0-9-]{1,12}", 1..5),
            selector in proptest::option::of("[a-z0-9-]{1,12}"),
            built in proptest::bool::ANY,
        ) {
            // Labels.
            let mut settings = LMSettings { provider: kind.clone(), params: BTreeMap::new() };
            if let Some(code) = &code {
                settings.params.insert(PLATFORM_PROVIDER_CODE_PARAM.to_string(), code.clone());
            }
            let provider = provider_label(&settings);
            prop_assert!(provider.chars().count() <= PROVIDER_LABEL_MAX);
            let source = code
                .as_deref()
                .filter(|c| !c.trim().is_empty())
                .unwrap_or(kind.as_str());
            prop_assert!(source.starts_with(provider.as_str()));
            if source.chars().count() <= PROVIDER_LABEL_MAX {
                prop_assert_eq!(&provider, source);
            }
            let served = bounded_label(&model, MODEL_LABEL_MAX);
            prop_assert!(served.chars().count() <= MODEL_LABEL_MAX);
            prop_assert!(model.starts_with(served.as_str()));

            // First writer, per column, under this interleaving.
            let (mut provider_col, mut model_col) = (None::<String>, None::<String>);
            for (p, m) in &writes {
                provider_col = first_writer(provider_col, Some(p.clone()));
                model_col = first_writer(model_col, m.clone());
            }
            prop_assert_eq!(provider_col, writes.first().map(|(p, _)| p.clone()));
            prop_assert_eq!(model_col, writes.iter().find_map(|(_, m)| m.clone()));

            // Selection ignores the accounting code.
            let ids: Vec<&str> = catalog.iter().map(String::as_str).collect();
            let plain = catalog_settings(&ids);
            let mut accounted = plain.clone();
            accounted.params.insert(
                PLATFORM_PROVIDER_CODE_PARAM.to_string(),
                code.clone().unwrap_or_default(),
            );
            let selector = selector.as_deref();
            prop_assert_eq!(
                model_offered(&plain, selector),
                selector.is_none_or(|m| catalog.iter().any(|c| c == m))
            );
            prop_assert_eq!(model_offered(&plain, selector), model_offered(&accounted, selector));
            prop_assert_eq!(catalog_model_ids(&plain), catalog_model_ids(&accounted));
            prop_assert_eq!(
                classify_resolution(Some(&plain), selector, built),
                classify_resolution(Some(&accounted), selector, built)
            );
        }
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

    fn platform_settings(azure: bool, ids: &[String], default: usize) -> LMSettings {
        let mut settings = if azure {
            LMSettings {
                provider: PROVIDER_AZURE_OPENAI.to_string(),
                params: BTreeMap::from([(
                    AZURE_OPENAI_DEPLOYMENT_ENV.to_string(),
                    ids[default].clone(),
                )]),
            }
        } else {
            hosted_settings("https://x.example/v1", ids[0].clone(), "k")
        };
        settings.params.insert(
            PLATFORM_MODEL_IDS_PARAM.to_string(),
            serde_json::to_string(ids).unwrap(),
        );
        settings
    }

    #[tokio::test]
    async fn a_models_own_limits_win_over_the_providers() {
        let ids = ["a".to_string(), "b".to_string()];
        let provider = ProviderCapabilities {
            tools: Some(true),
            vision: Some(false),
            ..ProviderCapabilities::default()
        };
        let meta = BTreeMap::from([(
            "b".to_string(),
            ModelMeta {
                label: Some("Model B".into()),
                max_output_tokens: Some(9_000),
                context_window: None,
                capabilities: Some(ProviderCapabilities {
                    vision: Some(true),
                    ..ProviderCapabilities::default()
                }),
            },
        )]);
        let settings = platform_settings(false, &ids, 0)
            .with_limits(Some(2_000), Some(64_000), provider)
            .with_model_meta(&meta);
        // Nothing recorded for `a`, or no model at all: unchanged.
        assert_eq!(settings.for_model(Some("a")), settings);
        assert_eq!(settings.for_model(None), settings);
        let own = settings.for_model(Some("b"));
        assert_eq!(own.max_output_tokens(), Some(9_000));
        assert_eq!(own.context_window(), Some(64_000));
        assert_eq!(own.capabilities().vision, Some(true));
        assert_eq!(own.capabilities().tools, Some(true));
        // The run on each model gets that model's limit.
        let built = build_lm_for_model(&settings, Some("b")).await.unwrap();
        assert_eq!((built.model.as_str(), built.max_tokens), ("b", 9_000));
        let built = build_lm_for_model(&settings, None).await.unwrap();
        assert_eq!((built.model.as_str(), built.max_tokens), ("a", 2_000));
        // And the list says so.
        let listed = advertised_models(&settings);
        assert_eq!(listed[1]["label"], "Model B");
        assert_eq!(listed[1]["vision"], true);
        assert_eq!(listed[0]["label"], "a");
        // No per-model records leaves the settings as they always were.
        let bare = platform_settings(false, &ids, 0);
        assert_eq!(bare.clone().with_model_meta(&BTreeMap::new()), bare);
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 256, ..ProptestConfig::default() })]

        /// Property 8: the published list names every catalogue model once,
        /// exactly one is the default, it is first, and it is the model a run
        /// with no selector gets.
        /// Validates: Requirements 4.1
        #[test]
        fn property_8_the_published_list(
            ids in proptest::collection::btree_set("[a-z]{1,4}", 1..8),
            pick in 0_usize..8,
            azure in any::<bool>(),
        ) {
            let ids: Vec<String> = ids.into_iter().collect();
            let default = if azure { pick % ids.len() } else { 0 };
            let settings = platform_settings(azure, &ids, default);
            let models = advertised_models(&settings);

            let mut listed: Vec<&str> =
                models.iter().map(|m| m["model_id"].as_str().unwrap()).collect();
            prop_assert_eq!(listed[0], ids[default].as_str());
            prop_assert_eq!(default_model_id(&settings), Some(ids[default].clone()));
            listed.sort_unstable();
            prop_assert_eq!(listed, ids.iter().map(String::as_str).collect::<Vec<_>>());
            for (index, model) in models.iter().enumerate() {
                prop_assert_eq!(model["auto_default"].as_bool(), Some(index == 0));
                prop_assert_eq!(model["provider_id"].as_str(), provider_kind(&settings));
                // Whatever is listed can be run.
                prop_assert!(model_offered(&settings, model["model_id"].as_str()));
            }
        }
    }
}
