//! The metered AI relay: `POST /api/v2/relay/chat/completions`.
//!
//! The one place model inference crosses to LedgerMind's servers, for Local and
//! Cloud workspaces alike. It speaks the plain OpenAI-compatible chat-completion
//! shape the `hosted` provider already uses, so the local runtime needs no
//! special client. For each call it:
//!
//! 1. verifies the person's token (canonical issuer; dev HS256 only under
//!    `CORE_DEV_AUTH=1`) and counts the request against per-account limits;
//! 2. refuses non-allowlisted models and streaming, and an account below the
//!    minimum credit reserve (HTTP 402);
//! 3. clamps `max_tokens` to the ceiling and forwards to the configured upstream;
//! 4. settles the credits once from the upstream's reported usage, at the price
//!    of the upstream model (its own, else the provider row's rates), cached
//!    input tokens at their own rate when the upstream reports them.
//!
//! Each allowed name runs on one upstream model ([`upstream_model_for`]): the
//! one the `relay` setting's `model_map` names for it, else the provider's
//! catalogue model of the same name, else the provider's default model. A
//! catalogue model that is hidden or retired is refused by name.
//!
//! The relay passes the chat-completions request and answer through unchanged,
//! so it speaks that wire API only: a provider row set to another one is
//! refused (`relay_wire_unsupported`) instead of being called the wrong way.
//!
//! Nothing held in flight (see `ai-credits.md`): overspend from parallel calls is
//! bounded by the per-account concurrency limit.
//!
//! **Every call is recorded: the request and the answer are stored, encrypted,
//! under the account that made the call** (`global_catalog.relay_call_records`,
//! see [`crate::ai_records`]). That includes calls from apps whose books stay on
//! the person's own computer: the books do, but what they ask the hosted AI, and
//! what it answers, is kept here for the platform's retention period. A call
//! that cannot be recorded is refused before it is forwarded. The credit ledger
//! still holds only the account, token counts and credits, and no text is ever
//! written to a log.
//!
//! The upstream address, key and model come from the `ai_providers` row named by
//! `RELAY_PROVIDER_CODE`, read per request, so a key is replaced without a
//! restart. Environment (read per request): `RELAY_UPSTREAM_BASE_URL`,
//! `RELAY_UPSTREAM_API_KEY`, `RELAY_UPSTREAM_MODEL` (optional rename),
//! `RELAY_MODEL_ALLOWLIST` (CSV, default `ledgermind-copilot`),
//! `RELAY_MAX_TOKENS` (default 8192), `RELAY_RATE_PER_MIN` (default 60),
//! `RELAY_CONCURRENCY` (default 2), `RELAY_PROVIDER_CODE` (the provider row whose
//! credit rates price relay calls; default `relay`). Rate and concurrency
//! limits are per process.

use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::{
    extract::{rejection::JsonRejection, DefaultBodyLimit, State},
    http::{header::AUTHORIZATION, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::admin::{
    models::{self, NotOffered},
    providers::{self, Upstream},
    settings,
};

use crate::ai_records::{self, Refusal, Tokens};

use super::lm::WireApi;
use super::metering::{self, Pricing, RunUsage, PURPOSE_RELAY};
use crate::{auth, errors::AuthError, AppState};

const DEFAULT_MODEL: &str = "ledgermind-copilot";
const DEFAULT_MAX_TOKENS: u64 = 8192;
const DEFAULT_RATE_PER_MIN: usize = 60;
const DEFAULT_CONCURRENCY: usize = 2;
const DEFAULT_PROVIDER: &str = "relay";
const UPSTREAM_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Debug)]
pub(crate) enum RelayError {
    Unauthorized(&'static str),
    Forbidden(&'static str),
    Invalid(String),
    InsufficientCredits,
    TooMany(&'static str),
    Unconfigured,
    /// The call could not be recorded, or was stopped.
    Refused(Refusal),
    /// The name maps to a catalogue model that is hidden or retired.
    ModelNotOffered(NotOffered),
    /// The provider row is set to a wire API the relay does not speak.
    WireUnsupported(&'static str),
    /// No billing service is configured (the buy-credits link).
    BillingUnavailable,
    Upstream,
    Internal,
}

impl IntoResponse for RelayError {
    fn into_response(self) -> Response {
        let (status, code, message) = match self {
            RelayError::Unauthorized(m) => {
                (StatusCode::UNAUTHORIZED, "unauthenticated", m.to_string())
            }
            RelayError::Forbidden(m) => (StatusCode::FORBIDDEN, "forbidden", m.to_string()),
            RelayError::Invalid(m) => (StatusCode::UNPROCESSABLE_ENTITY, "invalid_request", m),
            RelayError::InsufficientCredits => (
                StatusCode::PAYMENT_REQUIRED,
                "insufficient_credits",
                metering::INSUFFICIENT_MESSAGE.to_string(),
            ),
            RelayError::TooMany(m) => {
                (StatusCode::TOO_MANY_REQUESTS, "rate_limited", m.to_string())
            }
            RelayError::Unconfigured => (
                StatusCode::SERVICE_UNAVAILABLE,
                "relay_unconfigured",
                "The AI relay is not configured.".to_string(),
            ),
            RelayError::Refused(refusal) => (
                match refusal {
                    Refusal::PersonBlocked | Refusal::ContentBlocked => StatusCode::FORBIDDEN,
                    Refusal::NotRecorded | Refusal::NotChecked => StatusCode::SERVICE_UNAVAILABLE,
                },
                refusal.code(),
                refusal.message().to_string(),
            ),
            RelayError::ModelNotOffered(why) => (
                StatusCode::UNPROCESSABLE_ENTITY,
                match why {
                    NotOffered::Retired => "model_retired",
                    _ => "model_not_published",
                },
                why.message().to_string(),
            ),
            RelayError::WireUnsupported(wire) => (
                StatusCode::SERVICE_UNAVAILABLE,
                "relay_wire_unsupported",
                format!(
                    "The AI relay speaks chat_completions only; its provider is set to {wire}."
                ),
            ),
            RelayError::BillingUnavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                "billing_unavailable",
                "Buying credits is not available right now.".to_string(),
            ),
            RelayError::Upstream => (
                StatusCode::BAD_GATEWAY,
                "upstream_error",
                "The model provider did not answer.".to_string(),
            ),
            RelayError::Internal => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal_error",
                "Something went wrong.".to_string(),
            ),
        };
        (
            status,
            Json(json!({"error": {"message": message, "type": "relay_error", "code": code}})),
        )
            .into_response()
    }
}

struct Config {
    base_url: Option<String>,
    api_key: Option<String>,
    upstream_model: Option<String>,
    allowlist: Vec<String>,
    max_tokens: u64,
    rate_per_min: usize,
    concurrency: usize,
    provider_code: String,
    /// Allowed name to upstream model id (the `relay` setting only).
    model_map: HashMap<String, String>,
}

fn env_text(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn env_number<T: std::str::FromStr>(name: &str, default: T) -> T {
    env_text(name)
        .and_then(|v| v.parse::<T>().ok())
        .unwrap_or(default)
}

impl Config {
    /// Values a platform admin set override the environment's.
    fn apply(&mut self, value: &Value) {
        let number = |name: &str| value.get(name).and_then(Value::as_u64);
        if let Some(n) = number("max_tokens") {
            self.max_tokens = n;
        }
        if let Some(n) = number("rate_per_min").and_then(|n| n.try_into().ok()) {
            self.rate_per_min = n;
        }
        if let Some(n) = number("concurrency").and_then(|n| n.try_into().ok()) {
            self.concurrency = n;
        }
        if let Some(code) = value.get("provider_code").and_then(Value::as_str) {
            self.provider_code = code.to_string();
        }
        if let Some(names) = value.get("model_allowlist").and_then(Value::as_array) {
            self.allowlist = names
                .iter()
                .filter_map(|n| n.as_str().map(|n| n.trim().to_string()))
                .collect();
        }
        if let Some(map) = value.get("model_map").and_then(Value::as_object) {
            self.model_map = map
                .iter()
                .filter_map(|(name, model)| Some((name.clone(), model.as_str()?.to_string())))
                .collect();
        }
    }

    fn from_env() -> Result<Config, RelayError> {
        // Only used when the provider row holds no key (see `relay_upstream`).
        let base_url = env_text("RELAY_UPSTREAM_BASE_URL");
        let api_key = env_text("RELAY_UPSTREAM_API_KEY");
        let allowlist = env_text("RELAY_MODEL_ALLOWLIST")
            .unwrap_or_else(|| DEFAULT_MODEL.to_string())
            .split(',')
            .map(|m| m.trim().to_string())
            .filter(|m| !m.is_empty())
            .collect();
        Ok(Config {
            base_url: base_url.map(|url| url.trim_end_matches('/').to_string()),
            api_key,
            upstream_model: env_text("RELAY_UPSTREAM_MODEL"),
            allowlist,
            max_tokens: env_number("RELAY_MAX_TOKENS", DEFAULT_MAX_TOKENS).max(1),
            rate_per_min: env_number("RELAY_RATE_PER_MIN", DEFAULT_RATE_PER_MIN).max(1),
            concurrency: env_number("RELAY_CONCURRENCY", DEFAULT_CONCURRENCY).max(1),
            provider_code: env_text("RELAY_PROVIDER_CODE")
                .unwrap_or_else(|| DEFAULT_PROVIDER.to_string()),
            model_map: HashMap::new(),
        })
    }
}

// ---------------------------------------------------------------------------
// Per-account limits (per process)
// ---------------------------------------------------------------------------

#[derive(Default)]
struct AccountLimits {
    recent: VecDeque<Instant>,
    in_flight: usize,
}

fn limits() -> &'static Mutex<HashMap<Uuid, AccountLimits>> {
    static LIMITS: OnceLock<Mutex<HashMap<Uuid, AccountLimits>>> = OnceLock::new();
    LIMITS.get_or_init(Default::default)
}

/// Holds one in-flight slot; releases it when dropped.
struct Slot(Uuid);

impl Drop for Slot {
    fn drop(&mut self) {
        if let Ok(mut map) = limits().lock() {
            if let Some(account) = map.get_mut(&self.0) {
                account.in_flight = account.in_flight.saturating_sub(1);
            }
        }
    }
}

/// Count the request against the account's rate window and take a slot.
fn admit(user: Uuid, rate_per_min: usize, concurrency: usize) -> Result<Slot, RelayError> {
    let mut map = limits().lock().map_err(|_| RelayError::Internal)?;
    let account = map.entry(user).or_default();
    let now = Instant::now();
    while account
        .recent
        .front()
        .is_some_and(|at| now.duration_since(*at) >= Duration::from_secs(60))
    {
        account.recent.pop_front();
    }
    if account.recent.len() >= rate_per_min {
        return Err(RelayError::TooMany("Too many requests; try again shortly."));
    }
    account.recent.push_back(now);
    if account.in_flight >= concurrency {
        return Err(RelayError::TooMany("Too many requests at once."));
    }
    account.in_flight += 1;
    Ok(Slot(user))
}

// ---------------------------------------------------------------------------
// Authentication
// ---------------------------------------------------------------------------

fn bearer(headers: &HeaderMap) -> Option<String> {
    headers
        .get(AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
}

fn auth_error(error: AuthError) -> RelayError {
    match error {
        AuthError::Unauthorized(detail) => RelayError::Unauthorized(detail),
        AuthError::Forbidden(detail) => RelayError::Forbidden(detail),
        AuthError::ServerMisconfiguration(_) => RelayError::Internal,
    }
}

/// The account (user id) behind the bearer token.
pub(crate) async fn authenticate(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<Uuid, RelayError> {
    if state.local.is_some() {
        return Err(RelayError::Forbidden(
            "the relay runs on the hosted service",
        ));
    }
    let token = bearer(headers).ok_or(RelayError::Unauthorized("missing bearer token"))?;
    let registry = state.registry.as_ref().ok_or(RelayError::Internal)?;
    if let Some(verifier) = state.auth_verifier.as_ref() {
        let user = verifier
            .verify(&token)
            .await
            .map_err(|_| RelayError::Unauthorized("invalid or expired token"))?;
        auth::ensure_not_revoked(registry, &user)
            .await
            .map_err(auth_error)?;
        let account = auth::ensure_account(registry, user.central_identity_id())
            .await
            .map_err(auth_error)?;
        auth::ensure_account_active(registry, account)
            .await
            .map_err(auth_error)?;
        return Ok(account);
    }
    if std::env::var("CORE_DEV_AUTH").as_deref() != Ok("1") {
        return Err(RelayError::Forbidden(
            "the relay requires canonical authentication",
        ));
    }
    let secret = env_text(auth::JWT_SIGNING_SECRET_ENV).ok_or(RelayError::Internal)?;
    let claims = auth::resolve_claims_payload(&token, &secret).map_err(auth_error)?;
    let account = claims
        .get("sub")
        .and_then(Value::as_str)
        .and_then(|sub| Uuid::parse_str(sub.trim()).ok())
        .ok_or(RelayError::Unauthorized("token subject is missing"))?;
    auth::ensure_account_active(registry, account)
        .await
        .map_err(auth_error)?;
    Ok(account)
}

// ---------------------------------------------------------------------------
// The call
// ---------------------------------------------------------------------------

fn token_count(usage: &Value, key: &str) -> i64 {
    usage.get(key).and_then(Value::as_i64).unwrap_or(0).max(0)
}

/// The cached part of the prompt tokens, as OpenAI-compatible vendors report
/// it (`prompt_tokens_details.cached_tokens`, or `prompt_cache_hit_tokens`).
fn cached_token_count(usage: &Value) -> i64 {
    match usage.get("prompt_tokens_details") {
        Some(details) if details.get("cached_tokens").is_some() => {
            token_count(details, "cached_tokens")
        }
        _ => token_count(usage, "prompt_cache_hit_tokens"),
    }
}

/// The upstream model an allowed name runs on: the one mapped for it, else the
/// catalogue model of that name, else the provider's default, else the name
/// itself.
fn upstream_model_for(
    name: &str,
    map: &HashMap<String, String>,
    in_catalogue: bool,
    default: Option<&str>,
) -> String {
    match map.get(name) {
        Some(model) => model.clone(),
        None if in_catalogue => name.to_string(),
        None => default.unwrap_or(name).to_string(),
    }
}

/// The only fields a person's call may send upstream. Anything else (`n`,
/// provider extensions such as data sources, unknown fields) is dropped, and
/// the answer is always a single choice, so one call cannot cost many.
const FORWARDED_FIELDS: [&str; 13] = [
    "model",
    "messages",
    "temperature",
    "top_p",
    "stop",
    "max_tokens",
    "max_completion_tokens",
    "tools",
    "tool_choice",
    "parallel_tool_calls",
    "response_format",
    "seed",
    "presence_penalty",
];

fn upstream_body(request: &Value) -> Value {
    let mut out = serde_json::Map::new();
    for field in FORWARDED_FIELDS {
        if let Some(value) = request.get(field) {
            out.insert(field.to_string(), value.clone());
        }
    }
    if let Some(value) = request.get("frequency_penalty") {
        out.insert("frequency_penalty".to_string(), value.clone());
    }
    out.insert("n".to_string(), json!(1));
    Value::Object(out)
}

/// Clamp the token ceiling in place: over-large values come down, absent ones
/// are filled in.
fn clamp_max_tokens(body: &mut Value, ceiling: u64) {
    let mut found = false;
    for key in ["max_tokens", "max_completion_tokens"] {
        if let Some(value) = body.get_mut(key) {
            found = true;
            if value.as_u64().is_none_or(|n| n > ceiling) {
                *value = json!(ceiling);
            }
        }
    }
    if !found {
        body["max_tokens"] = json!(ceiling);
    }
}

/// The largest request the relay reads. A chat request carries text, not
/// files; anything bigger is refused before it is parsed.
const MAX_REQUEST_BYTES: usize = 1024 * 1024;

/// A request that passed the shape checks.
struct ChatRequest {
    model: String,
    /// The whole request, `model` included, for `upstream_body`.
    body: Value,
}

/// Check the shape of a request body the framework already read within
/// [`MAX_REQUEST_BYTES`].
fn parse_request(value: Value) -> Result<ChatRequest, RelayError> {
    let Value::Object(mut body) = value else {
        return Err(RelayError::Invalid(
            "the body must be a JSON object".to_string(),
        ));
    };
    let model = body
        .get("model")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| RelayError::Invalid("model is required".to_string()))?;
    if body.get("stream").and_then(Value::as_bool) == Some(true) {
        return Err(RelayError::Invalid(
            "streaming is not supported".to_string(),
        ));
    }
    body.insert("model".to_string(), Value::String(model.clone()));
    Ok(ChatRequest {
        model,
        body: Value::Object(body),
    })
}

/// Why the framework could not read the body.
fn rejection_error(rejection: &JsonRejection) -> RelayError {
    if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE {
        RelayError::Invalid("the request is too large".to_string())
    } else {
        RelayError::Invalid("the body must be a JSON object".to_string())
    }
}

async fn chat_completions(
    State(state): State<AppState>,
    headers: HeaderMap,
    payload: Result<Json<Value>, JsonRejection>,
) -> Result<Json<Value>, RelayError> {
    let user = authenticate(&state, &headers).await?;
    let Json(value) = payload.map_err(|rejection| rejection_error(&rejection))?;
    let registry = state.registry.as_ref().ok_or(RelayError::Internal)?;
    let mut config = Config::from_env()?;
    if let Some(setting) = settings::load(registry, settings::RELAY)
        .await
        .map_err(|_| RelayError::Internal)?
    {
        config.apply(&setting.value);
    }
    let _slot = admit(user, config.rate_per_min, config.concurrency)?;

    let request = parse_request(value)?;
    let model = request.model;
    let body = request.body;
    if !config.allowlist.contains(&model) {
        return Err(RelayError::Invalid("model is not available".to_string()));
    }

    // Which upstream model the name runs on, and that it is offered.
    let upstream = providers::relay_upstream(registry, &config.provider_code)
        .await
        .map_err(|_| RelayError::Internal)?;
    let row_default = match &upstream {
        Upstream::Row { model, wire, .. } => {
            if *wire != WireApi::ChatCompletions {
                tracing::error!(
                    wire = wire.as_str(),
                    "relay provider is set to a wire API the relay does not speak"
                );
                return Err(RelayError::WireUnsupported(wire.as_str()));
            }
            model.clone()
        }
        Upstream::NotConfigured | Upstream::Refused => None,
    };
    let code = config.provider_code.as_str();
    let state_of = |model: String| async move {
        models::catalogue_state(registry, code, &model)
            .await
            .map_err(|_| RelayError::Internal)
    };
    let named = if config.model_map.contains_key(&model) {
        None
    } else {
        state_of(model.clone()).await?
    };
    let upstream_model = upstream_model_for(
        &model,
        &config.model_map,
        named.is_some(),
        row_default.as_deref().or(config.upstream_model.as_deref()),
    );
    let state = if upstream_model == model && named.is_some() {
        named
    } else {
        state_of(upstream_model.clone()).await?
    };
    if let Some((published, retired)) = state {
        if !published || retired {
            return Err(RelayError::ModelNotOffered(models::classify_not_offered(
                state,
            )));
        }
    }

    // An unpriced relay would forward every call for free and never refuse a
    // person with no credits: refuse to run until the model or the provider
    // row has rates.
    let tariff = metering::tariff_for(
        registry,
        &config.provider_code,
        Some(&upstream_model),
        chrono::Utc::now(),
    )
    .await
    .map_err(|_| RelayError::Internal)?;
    if !tariff.priced() {
        tracing::error!("relay model has no credit rates; refusing calls");
        return Err(RelayError::Unconfigured);
    }
    metering::ensure_account(registry, user)
        .await
        .map_err(|_| RelayError::Internal)?;
    metering::preflight(
        registry,
        user,
        None,
        Some(&config.provider_code),
        Some(&upstream_model),
    )
    .await
    .map_err(|_| RelayError::InsufficientCredits)?;

    let (base_url, api_key) = match upstream {
        Upstream::Row {
            base_url, api_key, ..
        } => (base_url, api_key.expose().to_string()),
        Upstream::NotConfigured => (
            config.base_url.clone().ok_or(RelayError::Unconfigured)?,
            config.api_key.clone().ok_or(RelayError::Unconfigured)?,
        ),
        Upstream::Refused => return Err(RelayError::Unconfigured),
    };

    let mut body = upstream_body(&body);
    clamp_max_tokens(&mut body, config.max_tokens);
    body["model"] = json!(upstream_model);

    // Recorded before it is sent: a call that cannot be recorded is not made.
    let call = ai_records::relay_begin(registry, user, &upstream_model, &body)
        .await
        .map_err(RelayError::Refused)?;
    let answer = match forward(&base_url, &api_key, &body).await {
        Ok(answer) => answer,
        Err(why) => {
            call.failed(&why).await;
            return Err(RelayError::Upstream);
        }
    };

    let usage = answer.get("usage").cloned().unwrap_or(Value::Null);
    // The provider was paid whether or not the answer may be handed on, so the
    // call is settled first.
    metering::settle_call_priced_logged(
        registry,
        &RunUsage {
            run_id: Uuid::new_v4(),
            user_id: user,
            tenant_id: None,
            conversation_id: None,
            purpose: PURPOSE_RELAY,
            provider: Some(config.provider_code.clone()),
            model: Some(model),
            prompt_tokens: token_count(&usage, "prompt_tokens"),
            completion_tokens: token_count(&usage, "completion_tokens"),
        },
        &Pricing {
            cached_prompt_tokens: cached_token_count(&usage),
            at: None,
            // The ledger keeps the name the person asked for; the price is the
            // upstream model's.
            price_model: Some(upstream_model),
        },
    )
    .await;
    let tokens = Tokens {
        prompt: token_count(&usage, "prompt_tokens"),
        completion: token_count(&usage, "completion_tokens"),
    };
    call.answered(&answer, &answer_text(&answer), tokens)
        .await
        .map_err(RelayError::Refused)?;
    Ok(Json(answer))
}

/// Forward a call. An error says what went wrong, never what was asked.
async fn forward(base_url: &str, api_key: &str, body: &Value) -> Result<Value, String> {
    let response = reqwest::Client::new()
        .post(format!("{base_url}/chat/completions"))
        .bearer_auth(api_key)
        .timeout(UPSTREAM_TIMEOUT)
        .json(body)
        .send()
        .await
        .map_err(|_| "the upstream did not answer".to_string())?;
    if !response.status().is_success() {
        tracing::warn!(status = %response.status(), "relay upstream refused the call");
        return Err(format!("the upstream answered {}", response.status()));
    }
    response
        .json()
        .await
        .map_err(|_| "the upstream's answer is not JSON".to_string())
}

/// What a person would read of an answer, for a content check.
fn answer_text(answer: &Value) -> String {
    ai_records::texts_of(answer.pointer("/choices/0/message/content"))
}

pub fn relay_router() -> Router<AppState> {
    Router::new().route(
        "/api/v2/relay/chat/completions",
        post(chat_completions).layer(DefaultBodyLimit::max(MAX_REQUEST_BYTES)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn invalid(value: Value) -> String {
        match parse_request(value) {
            Err(RelayError::Invalid(message)) => message,
            Ok(_) => panic!("accepted a bad request"),
            Err(_) => panic!("wrong error kind"),
        }
    }

    #[test]
    fn a_well_formed_request_keeps_its_fields() {
        let request =
            parse_request(json!({"model": "m", "messages": [], "temperature": 0.2})).unwrap();
        assert_eq!(request.model, "m");
        assert_eq!(request.body["messages"], json!([]));
        assert_eq!(request.body["temperature"], json!(0.2));
    }

    #[test]
    fn bad_shapes_are_refused_with_a_reason() {
        assert!(invalid(json!([1, 2])).contains("JSON object"));
        assert!(invalid(json!({"messages": []})).contains("model is required"));
        assert!(invalid(json!({"model": 7})).contains("model is required"));
        assert!(invalid(json!({"model": "m", "stream": true})).contains("streaming"));
    }

    #[test]
    fn cached_tokens_are_read_in_either_vendor_shape() {
        let usage = json!({"prompt_tokens": 10, "prompt_tokens_details": {"cached_tokens": 4}});
        assert_eq!(cached_token_count(&usage), 4);
        assert_eq!(
            cached_token_count(&json!({"prompt_cache_hit_tokens": 3})),
            3
        );
        assert_eq!(cached_token_count(&json!({"prompt_tokens": 10})), 0);
        assert_eq!(cached_token_count(&Value::Null), 0);
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig {
            cases: 256,
            ..proptest::prelude::ProptestConfig::default()
        })]

        /// Property 9: an allowed name maps to the setting's model, else the
        /// catalogue model of that name, else the provider's default; the same
        /// inputs always give the same model.
        /// Validates: Requirements 5.1
        #[test]
        fn property_9_each_name_has_one_upstream_model(
            name in "[a-d]",
            map in proptest::collection::hash_map("[a-d]", "[m-p]{1,3}", 0..4),
            in_catalogue in proptest::bool::ANY,
            default in proptest::option::of("[x-z]{1,3}"),
        ) {
            let got = upstream_model_for(&name, &map, in_catalogue, default.as_deref());
            let expected = if let Some(mapped) = map.get(&name) {
                mapped.clone()
            } else if in_catalogue {
                name.clone()
            } else {
                default.clone().unwrap_or_else(|| name.clone())
            };
            proptest::prop_assert_eq!(&got, &expected);
            proptest::prop_assert_eq!(
                got,
                upstream_model_for(&name, &map, in_catalogue, default.as_deref())
            );
        }
    }
}
