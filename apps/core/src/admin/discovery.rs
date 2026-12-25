//! `POST /ai/models/discover` — list the models a provider offers, so the
//! admin console can offer a checklist instead of free-typed ids.
//!
//! This is an outbound request to an admin-supplied URL: it goes through
//! [`super::net`] (https unless local, link-local/metadata refused, pinned
//! DNS, no redirects, 10 s, 2 MiB). The API key is read server-side (typed
//! once or taken from a stored provider), sent only in the request header,
//! and never logged, audited or echoed; failures return sanitised reasons,
//! never the upstream body. The call is audited as
//! `ai_provider.discover_models` with the host and kind only.

use axum::{extract::State, Json};
use chrono::{DateTime, TimeZone, Utc};
use serde::Deserialize;
use serde_json::{json, Value as JsonValue};

use super::{
    audit,
    auth::AdminPrincipal,
    error::AdminError,
    net::{self, NetError},
    providers::{self, endpoint_host, is_anthropic_host, validate_endpoint},
    registry, sql, AdminJson,
};
use crate::AppState;

/// Most models returned; more sets `truncated`.
pub const MAX_MODELS: usize = 1000;
const MAX_ID_LEN: usize = 200;
const DEFAULT_OPENAI_BASE: &str = "https://api.openai.com/v1";
/// Long-standing Anthropic API version; Anthropic documents that existing
/// versions keep working.
const ANTHROPIC_VERSION: &str = "2023-06-01";
const DEFAULT_AZURE_API_VERSION: &str = "2024-10-21";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiscoverBody {
    kind: String,
    #[serde(default)]
    endpoint: Option<String>,
    #[serde(default)]
    api_version: Option<String>,
    #[serde(default)]
    api_key: Option<String>,
    #[serde(default)]
    provider_id: Option<String>,
}

/// How the model list is requested and authenticated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    /// `GET {endpoint}/models` with `Authorization: Bearer` (OpenAI and every
    /// OpenAI-compatible vendor, Ollama, LM Studio, OpenRouter).
    Bearer,
    /// Anthropic native `GET /v1/models` with `x-api-key` + `anthropic-version`.
    Anthropic,
    /// Azure OpenAI with the `api-key` header.
    AzureKey,
}

/// A prepared model-list request. `Debug` hides header values (the key).
pub struct ListRequest {
    pub url: reqwest::Url,
    pub headers: Vec<(&'static str, String)>,
    pub style: Style,
}

impl std::fmt::Debug for ListRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ListRequest")
            .field("url", &self.url.as_str())
            .field(
                "header_names",
                &self.headers.iter().map(|(n, _)| *n).collect::<Vec<_>>(),
            )
            .field("style", &self.style)
            .finish()
    }
}

/// Pick the request style for a provider kind and endpoint host.
pub fn style_for(kind: &str, host: &str) -> Style {
    if kind == "azure_openai" {
        Style::AzureKey
    } else if is_anthropic_host(host) {
        Style::Anthropic
    } else {
        Style::Bearer
    }
}

/// Build the model-list request. Pure: no I/O.
pub fn build_request(
    kind: &str,
    endpoint: &reqwest::Url,
    api_version: Option<&str>,
    key: Option<&str>,
) -> ListRequest {
    let host = endpoint.host_str().unwrap_or_default().to_ascii_lowercase();
    let style = style_for(kind, &host);
    let mut url = endpoint.clone();
    url.set_query(None);
    url.set_fragment(None);
    let base = url.path().trim_end_matches('/').to_string();
    match style {
        Style::AzureKey => {
            if base.ends_with("/v1") || base.ends_with("/openai") {
                url.set_path(&format!("{base}/models"));
            } else {
                // Resource root (legacy, dated API): /openai/models?api-version=.
                url.set_path(&format!("{base}/openai/models"));
                url.query_pairs_mut().append_pair(
                    "api-version",
                    api_version.unwrap_or(DEFAULT_AZURE_API_VERSION),
                );
            }
        }
        Style::Anthropic => {
            url.set_path(&format!("{base}/models"));
            url.query_pairs_mut().append_pair("limit", "1000");
        }
        Style::Bearer => url.set_path(&format!("{base}/models")),
    }
    let mut headers: Vec<(&'static str, String)> = vec![("accept", "application/json".into())];
    if let Some(key) = key.filter(|k| !k.is_empty()) {
        match style {
            Style::Bearer => headers.push(("authorization", format!("Bearer {key}"))),
            Style::Anthropic => {
                headers.push(("x-api-key", key.to_string()));
                headers.push(("anthropic-version", ANTHROPIC_VERSION.to_string()));
            }
            Style::AzureKey => headers.push(("api-key", key.to_string())),
        }
    } else if style == Style::Anthropic {
        headers.push(("anthropic-version", ANTHROPIC_VERSION.to_string()));
    }
    ListRequest {
        url,
        headers,
        style,
    }
}

/// One discovered model, in the contract's shape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Model {
    pub id: String,
    pub label: String,
    pub owned_by: Option<String>,
    pub created: Option<String>,
}

impl Model {
    fn json(&self) -> JsonValue {
        json!({
            "id": self.id,
            "label": self.label,
            "owned_by": self.owned_by,
            "created": self.created,
        })
    }
}

fn clean_str(value: Option<&JsonValue>, max: usize) -> Option<String> {
    let text = value?.as_str()?.trim();
    if text.is_empty() || text.chars().count() > max || text.chars().any(char::is_control) {
        None
    } else {
        Some(text.to_string())
    }
}

/// Unix seconds (int or float) or an RFC 3339 string -> ISO-8601 `+00:00`.
fn created_of(item: &JsonValue) -> Option<String> {
    let from_secs = |secs: i64| -> Option<String> {
        if secs <= 0 {
            return None;
        }
        // Tolerate millisecond timestamps.
        let secs = if secs > 100_000_000_000 {
            secs / 1000
        } else {
            secs
        };
        Utc.timestamp_opt(secs, 0)
            .single()
            .map(crate::render::format_utc_isoformat)
    };
    if let Some(number) = item.get("created") {
        if let Some(secs) = number.as_i64() {
            return from_secs(secs);
        }
        if let Some(secs) = number.as_f64() {
            return from_secs(secs as i64);
        }
        if let Some(text) = number.as_str() {
            return parse_rfc3339(text);
        }
    }
    item.get("created_at")
        .and_then(JsonValue::as_str)
        .and_then(parse_rfc3339)
}

fn parse_rfc3339(text: &str) -> Option<String> {
    let parsed = DateTime::parse_from_rfc3339(text.trim()).ok()?;
    let utc = parsed.with_timezone(&Utc);
    if utc.timestamp() <= 0 {
        return None;
    }
    Some(crate::render::format_utc_isoformat(utc))
}

/// Normalise any of the supported list shapes into `{id,label,owned_by,created}`:
///
/// - OpenAI and compatibles: `{"object":"list","data":[{"id",...}]}`;
/// - Anthropic: `{"data":[{"id","display_name","created_at"}],"has_more"}`;
/// - a bare array (some gateways), or `{"models":[...]}` with `id`/`name`.
///
/// Sorted by id, de-duplicated, at most [`MAX_MODELS`]; the flag says the
/// list was cut (or the provider reports `has_more`). Gemini's `models/`
/// id prefix is stripped.
pub fn normalize_models(body: &JsonValue) -> Result<(Vec<Model>, bool), &'static str> {
    let items = match body {
        JsonValue::Array(items) => items,
        JsonValue::Object(map) => map
            .get("data")
            .or_else(|| map.get("models"))
            .and_then(JsonValue::as_array)
            .ok_or("the provider's model list has an unexpected shape")?,
        _ => return Err("the provider's model list has an unexpected shape"),
    };
    let mut models: Vec<Model> = Vec::with_capacity(items.len().min(MAX_MODELS));
    for item in items {
        let raw_id = match item {
            JsonValue::String(text) => {
                clean_str(Some(&JsonValue::String(text.clone())), MAX_ID_LEN)
            }
            JsonValue::Object(_) => clean_str(item.get("id"), MAX_ID_LEN)
                .or_else(|| clean_str(item.get("name"), MAX_ID_LEN)),
            _ => None,
        };
        let Some(raw_id) = raw_id else { continue };
        let id = raw_id
            .strip_prefix("models/")
            .unwrap_or(&raw_id)
            .to_string();
        if id.is_empty() || id.chars().any(char::is_whitespace) {
            continue;
        }
        let label = clean_str(item.get("display_name"), 200)
            .or_else(|| {
                clean_str(item.get("name"), 200)
                    .filter(|name| name.strip_prefix("models/").unwrap_or(name) != id)
            })
            .unwrap_or_else(|| id.clone());
        models.push(Model {
            owned_by: clean_str(item.get("owned_by"), 120),
            created: created_of(item),
            label,
            id,
        });
    }
    models.sort_by(|a, b| a.id.cmp(&b.id));
    models.dedup_by(|a, b| a.id == b.id);
    let has_more = body
        .get("has_more")
        .and_then(JsonValue::as_bool)
        .unwrap_or(false);
    let truncated = has_more || models.len() > MAX_MODELS;
    models.truncate(MAX_MODELS);
    Ok((models, truncated))
}

/// Sanitised reason for a non-2xx upstream status (no body, no key).
pub fn status_reason(status: u16) -> String {
    match status {
        401 | 403 => format!("the provider rejected the API key ({status})"),
        404 => "the provider has no model list at this URL (404)".to_string(),
        429 => "the provider rate limited the request (429)".to_string(),
        400..=499 => format!("the provider rejected the request ({status})"),
        500..=599 => format!("the provider returned an error ({status})"),
        _ => format!("the provider answered with an unexpected status ({status})"),
    }
}

/// Map a transport-level failure to the admin error contract.
pub fn map_net_error(error: NetError) -> AdminError {
    match error {
        NetError::InvalidUrl(message) => AdminError::invalid(message),
        NetError::Refused(message) => AdminError::invalid(message),
        NetError::Resolve => AdminError::Upstream("the provider host could not be resolved".into()),
        NetError::Timeout => {
            AdminError::UpstreamTimeout("the provider did not answer within 10 seconds".into())
        }
        NetError::Connect => AdminError::Upstream("could not connect to the provider".into()),
        NetError::Redirect => AdminError::Upstream(
            "the provider answered with a redirect; redirects are not followed".into(),
        ),
        NetError::TooLarge => {
            AdminError::Upstream("the provider response is larger than 2 MiB".into())
        }
        NetError::Transport => AdminError::Upstream("the provider request failed".into()),
    }
}

/// True when both URLs address the same service: identical scheme, host and effective port.
/// Paths and queries may differ (an admin fixing `/v1`), but a stored key never follows a
/// request to another host, another port or a downgraded scheme.
pub(super) fn same_endpoint_host(a: &str, b: &str) -> bool {
    let (Ok(a), Ok(b)) = (reqwest::Url::parse(a.trim()), reqwest::Url::parse(b.trim())) else {
        return false;
    };
    a.scheme() == b.scheme()
        && a.host_str().map(str::to_ascii_lowercase) == b.host_str().map(str::to_ascii_lowercase)
        && a.port_or_known_default() == b.port_or_known_default()
}

/// `POST /ai/models/discover`
pub async fn discover(
    State(state): State<AppState>,
    admin: AdminPrincipal,
    AdminJson(body): AdminJson<DiscoverBody>,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let kind = body.kind.trim().to_string();
    match kind.as_str() {
        "openai" | "azure_openai" => {}
        "mock" => {
            return Err(AdminError::invalid(
                "mock providers have no models to discover",
            ))
        }
        _ => return Err(AdminError::invalid("kind must be azure_openai or openai")),
    }
    if body.api_key.is_some() && body.provider_id.is_some() {
        return Err(AdminError::invalid(
            "send either api_key or provider_id, not both",
        ));
    }

    // Credentials: a typed key, or the stored key of an existing provider.
    let mut endpoint = body
        .endpoint
        .as_deref()
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .map(str::to_string);
    let mut api_version = body.api_version.clone();
    let mut api_key: Option<String> = body
        .api_key
        .as_deref()
        .map(providers::clean_api_key)
        .transpose()?;
    let mut target_id = "ad-hoc".to_string();
    if let Some(raw_id) = body.provider_id.as_deref() {
        let provider_id = sql::parse_uuid(raw_id, "provider_id")?;
        let row = providers::fetch_row(&registry.catalog, provider_id).await?;
        if row.kind != kind {
            return Err(AdminError::invalid(
                "kind does not match the stored provider",
            ));
        }
        // The stored key may only ever be sent to the host it was saved for. A request-supplied
        // endpoint is accepted when it names the SAME host (a path correction), never another:
        // otherwise a caller could aim the decrypted key at a server of their choosing.
        let stored_endpoint = row
            .endpoint
            .clone()
            .or_else(|| (kind == "openai").then(|| DEFAULT_OPENAI_BASE.to_string()));
        if let (Some(requested), Some(stored)) = (endpoint.as_deref(), stored_endpoint.as_deref()) {
            if !same_endpoint_host(requested, stored) {
                return Err(AdminError::invalid(
                    "the endpoint host differs from the stored provider; enter the key again to try another host",
                ));
            }
        }
        endpoint = endpoint.or(stored_endpoint);
        api_version = api_version.or_else(|| row.api_version.clone());
        api_key = providers::open_secret(&row)?.map(|s| s.expose().to_string());
        target_id = provider_id.to_string();
    }
    let endpoint = match (endpoint, kind.as_str()) {
        (Some(endpoint), _) => endpoint,
        (None, "openai") => DEFAULT_OPENAI_BASE.to_string(),
        (None, _) => return Err(AdminError::invalid("azure_openai requires an endpoint")),
    };
    let endpoint = validate_endpoint(&endpoint)?;
    let endpoint_url = reqwest::Url::parse(&endpoint)
        .map_err(|_| AdminError::invalid("endpoint must be an absolute URL"))?;
    let host = endpoint_host(&endpoint).unwrap_or_default();
    if api_key.is_none() && !net::is_local_host(&host) {
        return Err(AdminError::invalid(
            "an api_key or a provider_id with a stored key is required for this endpoint",
        ));
    }

    // Audited on every attempt, including refused ones; host and kind only.
    audit::record(
        &registry.catalog,
        &admin,
        "ai_provider.discover_models",
        "ai_provider",
        &target_id,
        json!({ "host": host, "kind": kind }),
    )
    .await?;

    let (models, truncated) = fetch_models(
        &kind,
        &endpoint_url,
        api_version.as_deref(),
        api_key.as_deref(),
    )
    .await?;
    Ok(Json(json!({
        "models": models.iter().map(Model::json).collect::<Vec<_>>(),
        "host": host,
        "truncated": truncated,
    })))
}

/// Ask the provider for its model list and normalise it. The key travels only
/// in the request header; a failure is a sanitised reason, never the body.
async fn fetch_models(
    kind: &str,
    endpoint: &reqwest::Url,
    api_version: Option<&str>,
    api_key: Option<&str>,
) -> Result<(Vec<Model>, bool), AdminError> {
    let request = build_request(kind, endpoint, api_version, api_key);
    let target = net::resolve_target(&request.url)
        .await
        .map_err(map_net_error)?;
    let fetched = net::get(&target, &request.headers)
        .await
        .map_err(map_net_error)?;
    if !(200..300).contains(&fetched.status) {
        return Err(AdminError::Upstream(status_reason(fetched.status)));
    }
    let parsed: JsonValue = serde_json::from_slice(&fetched.body).map_err(|_| {
        AdminError::Upstream("the provider answered with a response that is not JSON".into())
    })?;
    normalize_models(&parsed).map_err(|reason| AdminError::Upstream(reason.to_string()))
}

/// A stored provider's model list, as the vendor answers now.
pub struct Listing {
    pub models: Vec<Model>,
    /// The list was cut short (or the vendor says there is more).
    pub truncated: bool,
    pub host: String,
}

/// List the models of a stored provider with its own endpoint and key (the
/// model catalogue's refresh). The key only ever goes to the host it was
/// saved for: nothing here takes an address from the request.
pub(super) async fn list_for_provider(row: &providers::ProviderRow) -> Result<Listing, AdminError> {
    let endpoint = match (row.endpoint.as_deref(), row.kind.as_str()) {
        (_, "mock") => {
            return Err(AdminError::invalid(
                "mock providers have no models to discover",
            ))
        }
        (Some(endpoint), _) => endpoint.to_string(),
        (None, "openai") => DEFAULT_OPENAI_BASE.to_string(),
        (None, _) => return Err(AdminError::invalid("azure_openai requires an endpoint")),
    };
    let endpoint = validate_endpoint(&endpoint)?;
    let endpoint_url = reqwest::Url::parse(&endpoint)
        .map_err(|_| AdminError::invalid("endpoint must be an absolute URL"))?;
    let host = endpoint_host(&endpoint).unwrap_or_default();
    let api_key = providers::open_secret(row)?.map(|secret| secret.expose().to_string());
    if api_key.is_none() && !net::is_local_host(&host) {
        return Err(AdminError::invalid(
            "the provider has no stored API key to list its models with",
        ));
    }
    let (models, truncated) = fetch_models(
        &row.kind,
        &endpoint_url,
        row.api_version.as_deref(),
        api_key.as_deref(),
    )
    .await?;
    Ok(Listing {
        models,
        truncated,
        host,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(raw: &str) -> reqwest::Url {
        reqwest::Url::parse(raw).unwrap()
    }

    fn header<'a>(request: &'a ListRequest, name: &str) -> Option<&'a str> {
        request
            .headers
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, v)| v.as_str())
    }

    #[test]
    fn openai_compatible_request_uses_bearer_on_models() {
        let r = build_request(
            "openai",
            &url("https://api.openai.com/v1"),
            None,
            Some("sk-1"),
        );
        assert_eq!(r.style, Style::Bearer);
        assert_eq!(r.url.as_str(), "https://api.openai.com/v1/models");
        assert_eq!(header(&r, "authorization"), Some("Bearer sk-1"));
        assert!(header(&r, "x-api-key").is_none());
        // A trailing slash does not double up.
        let r = build_request(
            "openai",
            &url("https://openrouter.ai/api/v1/"),
            None,
            Some("k"),
        );
        assert_eq!(r.url.as_str(), "https://openrouter.ai/api/v1/models");
        // Query and fragment on the endpoint are dropped.
        let r = build_request(
            "openai",
            &url("https://x.example/v1?token=zzz#f"),
            None,
            None,
        );
        assert_eq!(r.url.as_str(), "https://x.example/v1/models");
    }

    #[test]
    fn anthropic_host_uses_native_headers() {
        let r = build_request(
            "openai",
            &url("https://api.anthropic.com/v1"),
            None,
            Some("ak-1"),
        );
        assert_eq!(r.style, Style::Anthropic);
        assert_eq!(
            r.url.as_str(),
            "https://api.anthropic.com/v1/models?limit=1000"
        );
        assert_eq!(header(&r, "x-api-key"), Some("ak-1"));
        assert_eq!(header(&r, "anthropic-version"), Some(ANTHROPIC_VERSION));
        assert!(header(&r, "authorization").is_none());
    }

    #[test]
    fn azure_uses_api_key_header_and_the_v1_models_path() {
        let r = build_request(
            "azure_openai",
            &url("https://r.openai.azure.com/openai/v1"),
            None,
            Some("az-1"),
        );
        assert_eq!(r.style, Style::AzureKey);
        assert_eq!(
            r.url.as_str(),
            "https://r.openai.azure.com/openai/v1/models"
        );
        assert_eq!(header(&r, "api-key"), Some("az-1"));
        assert!(header(&r, "authorization").is_none());
        // Resource root (dated API) gets /openai/models?api-version=.
        let r = build_request(
            "azure_openai",
            &url("https://r.openai.azure.com"),
            Some("2024-10-21"),
            Some("az-1"),
        );
        assert_eq!(
            r.url.as_str(),
            "https://r.openai.azure.com/openai/models?api-version=2024-10-21"
        );
    }

    #[test]
    fn keyless_local_servers_send_no_credentials() {
        let r = build_request(
            "openai",
            &url("http://host.docker.internal:11434/v1"),
            None,
            None,
        );
        assert!(header(&r, "authorization").is_none());
        assert_eq!(
            r.url.as_str(),
            "http://host.docker.internal:11434/v1/models"
        );
    }

    #[test]
    fn a_stored_key_only_follows_the_same_scheme_host_and_port() {
        let stored = "https://api.openai.com/v1";
        // The same service with a corrected path is fine, case and default port included.
        assert!(same_endpoint_host(
            stored,
            "https://api.openai.com/v2/other"
        ));
        assert!(same_endpoint_host(stored, "HTTPS://API.OPENAI.COM:443/v1"));
        // Anything that would send the decrypted key elsewhere is refused.
        assert!(!same_endpoint_host(stored, "https://attacker.example/v1"));
        assert!(!same_endpoint_host(
            stored,
            "https://api.openai.com.evil.test/v1"
        ));
        assert!(!same_endpoint_host(
            stored,
            "https://evil.test/@api.openai.com/v1"
        ));
        assert!(!same_endpoint_host(
            stored,
            "https://api.openai.com:8443/v1"
        ));
        assert!(!same_endpoint_host(stored, "http://api.openai.com/v1"));
        assert!(!same_endpoint_host(stored, "not a url"));
        assert!(!same_endpoint_host("not a url", stored));
    }

    #[test]
    fn debug_never_shows_header_values() {
        let r = build_request(
            "openai",
            &url("https://api.openai.com/v1"),
            None,
            Some("sk-topsecret"),
        );
        let rendered = format!("{r:?}");
        assert!(!rendered.contains("topsecret"), "{rendered}");
        assert!(rendered.contains("authorization"));
    }

    #[test]
    fn normalises_the_openai_shape() {
        let body = json!({"object":"list","data":[
            {"id":"gpt-4o","object":"model","created":1715367049,"owned_by":"system"},
            {"id":"gpt-4.1","object":"model","created":1744316542,"owned_by":"system"},
            {"id":"gpt-4.1","object":"model","created":1744316542,"owned_by":"system"},
            {"object":"model"},
            {"id":"has space"}
        ]});
        let (models, truncated) = normalize_models(&body).unwrap();
        assert!(!truncated);
        let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["gpt-4.1", "gpt-4o"]);
        assert_eq!(models[1].label, "gpt-4o");
        assert_eq!(models[1].owned_by.as_deref(), Some("system"));
        assert_eq!(
            models[1].created.as_deref(),
            Some("2024-05-10T18:50:49+00:00")
        );
    }

    #[test]
    fn normalises_the_anthropic_shape() {
        let body = json!({"data":[
            {"type":"model","id":"claude-opus-5-5","display_name":"Claude Opus 5.5",
             "created_at":"2026-09-21T00:00:00Z","lifecycle":"active"},
            {"type":"model","id":"claude-old","display_name":"Claude Old",
             "created_at":"1970-01-01T00:00:00Z"}
        ],"first_id":"a","last_id":"b","has_more":true});
        let (models, truncated) = normalize_models(&body).unwrap();
        assert!(truncated, "has_more means the list was cut");
        assert_eq!(models[0].id, "claude-old");
        assert_eq!(models[0].created, None, "epoch means unknown");
        assert_eq!(models[1].label, "Claude Opus 5.5");
        assert_eq!(
            models[1].created.as_deref(),
            Some("2026-09-21T00:00:00+00:00")
        );
        assert_eq!(models[1].owned_by, None);
    }

    #[test]
    fn normalises_openrouter_groq_and_together_shapes() {
        // OpenRouter: name is the label, created is unix seconds.
        let (models, _) = normalize_models(&json!({"data":[
            {"id":"anthropic/claude-sonnet-5","name":"Anthropic: Claude Sonnet 5","created":1750000000}
        ]}))
        .unwrap();
        assert_eq!(models[0].label, "Anthropic: Claude Sonnet 5");
        assert_eq!(
            models[0].created.as_deref(),
            Some("2025-06-15T15:06:40+00:00")
        );
        // Groq: extra fields are ignored.
        let (models, _) = normalize_models(&json!({"object":"list","data":[
            {"id":"llama-3.1-8b-instant","object":"model","created":1693721698,
             "owned_by":"Meta","active":true,"context_window":131072}
        ]}))
        .unwrap();
        assert_eq!(models[0].owned_by.as_deref(), Some("Meta"));
        // Together-style bare array with display_name.
        let (models, _) = normalize_models(&json!([
            {"id":"meta-llama/Llama-3.3-70B-Instruct-Turbo","display_name":"Llama 3.3 70B","created":1733000000,"type":"chat"}
        ]))
        .unwrap();
        assert_eq!(models[0].label, "Llama 3.3 70B");
    }

    #[test]
    fn normalises_gemini_and_ollama_shapes() {
        let (models, _) = normalize_models(&json!({"object":"list","data":[
            {"id":"models/gemini-2.5-flash","object":"model","owned_by":"google"}
        ]}))
        .unwrap();
        assert_eq!(models[0].id, "gemini-2.5-flash");
        // Native-style {"models":[{"name":...}]}.
        let (models, _) = normalize_models(&json!({"models":[
            {"name":"models/gemini-2.5-pro","display_name":"Gemini 2.5 Pro"},
            {"name":"llama3.2:latest"}
        ]}))
        .unwrap();
        let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["gemini-2.5-pro", "llama3.2:latest"]);
        assert_eq!(models[0].label, "Gemini 2.5 Pro");
    }

    #[test]
    fn caps_at_one_thousand_and_reports_truncation() {
        let data: Vec<JsonValue> = (0..1200)
            .map(|n| json!({"id": format!("m-{n:04}")}))
            .collect();
        let (models, truncated) = normalize_models(&json!({ "data": data })).unwrap();
        assert_eq!(models.len(), MAX_MODELS);
        assert!(truncated);
        assert_eq!(models[0].id, "m-0000");
    }

    #[test]
    fn unexpected_shapes_are_rejected_without_echoing_the_body() {
        for body in [
            json!("text"),
            json!({"error":"nope"}),
            json!(42),
            json!({"data":"x"}),
        ] {
            let reason = normalize_models(&body).unwrap_err();
            assert!(!reason.contains("nope"));
        }
        // Control characters and oversize ids are skipped, not returned.
        let (models, _) = normalize_models(&json!({"data":[
            {"id":"bad\u{7}id"},{"id":"x".repeat(300)},{"id":"ok"}
        ]}))
        .unwrap();
        assert_eq!(models.len(), 1);
    }

    #[test]
    fn status_reasons_are_sanitised() {
        assert_eq!(
            status_reason(401),
            "the provider rejected the API key (401)"
        );
        assert_eq!(
            status_reason(403),
            "the provider rejected the API key (403)"
        );
        assert!(status_reason(404).contains("(404)"));
        assert!(status_reason(429).contains("rate limited"));
        assert!(status_reason(503).contains("(503)"));
        assert!(status_reason(418).contains("(418)"));
    }

    #[test]
    fn net_errors_map_to_the_contract_codes() {
        assert!(matches!(
            map_net_error(NetError::Refused("x".into())),
            AdminError::Invalid(_)
        ));
        assert!(matches!(
            map_net_error(NetError::InvalidUrl("x")),
            AdminError::Invalid(_)
        ));
        assert!(matches!(
            map_net_error(NetError::Timeout),
            AdminError::UpstreamTimeout(_)
        ));
        for error in [
            NetError::Resolve,
            NetError::Connect,
            NetError::Redirect,
            NetError::TooLarge,
            NetError::Transport,
        ] {
            assert!(matches!(map_net_error(error), AdminError::Upstream(_)));
        }
    }

    #[test]
    fn body_rejects_unknown_fields() {
        assert!(serde_json::from_str::<DiscoverBody>(r#"{"kind":"openai","token":"x"}"#).is_err());
        let ok: DiscoverBody =
            serde_json::from_str(r#"{"kind":"openai","endpoint":"https://x/v1","api_key":"k"}"#)
                .unwrap();
        assert_eq!(ok.kind, "openai");
    }
}
