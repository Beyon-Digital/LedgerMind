//! Shared plumbing for the typed `/api/v2/finance/*` surface (HC04).
//!
//! Every command handler resolves scope server-side (`tenant_context` +
//! `authorization::resolve_rest`), decodes a strictly-typed payload, enters
//! `uow::execute` through the canonical service fn, and renders the
//! recorded `Execution` (receipt + effects) byte-stably. Every read runs
//! inside a `REPEATABLE READ, READ ONLY` tenant transaction pinned before
//! the binding check — the same snapshot convention as reporting.
//!
//! Nothing here trusts the client: ids/keys/versions/money come as exact
//! strings; correlation fields arrive on `x-correlation-id` /
//! `x-causation-id`, scope on `x-entity-id` / `x-book-id`; the idempotency
//! key lives in the request body so a timed-out response can be retried
//! verbatim (or recovered through `GET .../commands/{operation}/{key}`).

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::str::FromStr;
use std::sync::Arc;

use axum::body::Bytes;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::de::DeserializeOwned;
use serde_json::{json, Map, Value};
use uuid::Uuid;

use sea_orm::{ConnectionTrait, DatabaseTransaction};

use crate::db::routing::{self, Target};
use crate::db::DbRegistry;
use crate::enterprise::api_keys;
use crate::errors::{AuthError, PersistenceError};
use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::authorization::{self, RequestSelection};
use crate::finance::commands::types::{CommandEffect, CommandReceipt, ReceiptState};
use crate::finance::commands::uow::Execution;
use crate::finance::context::values::AccountingDate;
use crate::render;
use crate::AppState;

// ---------------------------------------------------------------------------
// limits
// ---------------------------------------------------------------------------

/// Hard caps for the public surface — pagination and batch sizes are
/// bounded server-side regardless of what the caller asks for.
pub const MAX_PAGE_LIMIT: i64 = 200;
pub const DEFAULT_PAGE_LIMIT: i64 = 50;
pub const MAX_BATCH_ITEMS: usize = 100;
pub const MAX_IDEMPOTENCY_KEY_LEN: usize = 128;
pub const MAX_STRING_FIELD_LEN: usize = 512;
pub const MAX_REFERENCE_LEN: usize = 128;
/// A cursor carries the value a list was ordered by, which may be long text.
pub const MAX_CURSOR_LEN: usize = 4096;
pub const MAX_BODY_BYTES: usize = 256 * 1024;

// ---------------------------------------------------------------------------
// ApiErr — the v2 error envelope
// ---------------------------------------------------------------------------

/// One structured failure: `{error:{code,reason,next_action,field?}}`.
/// `code` uses the locked command vocabulary for execution results; request
/// decode failures surface as `INVALID_REQUEST` (they never reach a
/// command so they cannot claim an execution vocabulary code).
#[derive(Debug)]
pub struct ApiErr {
    pub status: StatusCode,
    pub code: String,
    pub reason: String,
    pub next_action: String,
    pub field: Option<String>,
    /// Seconds to wait before asking again; sent as `Retry-After` too.
    pub retry_after: Option<u64>,
}

impl ApiErr {
    pub fn new(
        code: impl Into<String>,
        reason: impl Into<String>,
        next: impl Into<String>,
    ) -> Self {
        let code = code.into();
        ApiErr {
            status: status_for_code(&code),
            code,
            reason: reason.into(),
            next_action: next.into(),
            field: None,
            retry_after: None,
        }
    }

    pub fn field(mut self, f: &str) -> Self {
        self.field = Some(f.to_string());
        self
    }

    pub fn invalid(reason: impl Into<String>) -> Self {
        ApiErr::new("INVALID_REQUEST", reason, "fix the request and retry")
    }

    pub fn invalid_field(field: &str, reason: impl Into<String>) -> Self {
        ApiErr::invalid(reason).field(field)
    }

    pub fn dependency(reason: impl Into<String>) -> Self {
        ApiErr::new(
            "DEPENDENCY_UNAVAILABLE",
            reason,
            "retry once the dependency recovers",
        )
    }
}

/// Locked vocabulary → HTTP status. Unknown codes fail closed to 400 for
/// request-side errors and keep the recorded code verbatim in the body.
pub fn status_for_code(code: &str) -> StatusCode {
    match code {
        "UNAUTHENTICATED" => StatusCode::UNAUTHORIZED,
        "RATE_LIMITED" => StatusCode::TOO_MANY_REQUESTS,
        "FORBIDDEN" => StatusCode::FORBIDDEN,
        "RESOURCE_NOT_FOUND" => StatusCode::NOT_FOUND,
        "VERSION_CONFLICT"
        | "IDEMPOTENCY_CONFLICT"
        | "WRITE_IN_PROGRESS"
        | "RETRYABLE_CONFLICT" => StatusCode::CONFLICT,
        "PERIOD_CLOSED"
        | "UNBALANCED_POSTING"
        | "INVALID_CURRENCY"
        | "RATE_REQUIRED"
        | "INSUFFICIENT_RESIDUAL"
        | "APPROVAL_REQUIRED"
        | "APPROVAL_STALE"
        | "OUTCOME_UNKNOWN" => StatusCode::UNPROCESSABLE_ENTITY,
        "FEATURE_UNAVAILABLE" => StatusCode::NOT_IMPLEMENTED,
        "DEPENDENCY_UNAVAILABLE" => StatusCode::SERVICE_UNAVAILABLE,
        "INVALID_REQUEST" => StatusCode::BAD_REQUEST,
        _ => StatusCode::BAD_REQUEST,
    }
}

impl IntoResponse for ApiErr {
    fn into_response(self) -> Response {
        let mut err = Map::new();
        err.insert("code".into(), Value::String(self.code));
        err.insert("reason".into(), Value::String(self.reason));
        err.insert("next_action".into(), Value::String(self.next_action));
        if let Some(f) = self.field {
            err.insert("field".into(), Value::String(f));
        }
        if let Some(seconds) = self.retry_after {
            err.insert("retry_after_seconds".into(), json!(seconds));
        }
        let mut response =
            (self.status, Json(json!({ "error": Value::Object(err) }))).into_response();
        if let Some(seconds) = self.retry_after {
            response
                .headers_mut()
                .insert(axum::http::header::RETRY_AFTER, seconds.into());
        }
        response
    }
}

impl From<PersistenceError> for ApiErr {
    fn from(e: PersistenceError) -> Self {
        ApiErr::dependency(format!("persistence:{e}"))
    }
}

impl From<AuthError> for ApiErr {
    fn from(e: AuthError) -> Self {
        match e {
            AuthError::Unauthorized(m) => {
                ApiErr::new("UNAUTHENTICATED", m, "supply a valid bearer token")
            }
            AuthError::Forbidden(m) => ApiErr::new("FORBIDDEN", m, "request access to the tenant"),
            AuthError::ServerMisconfiguration(m) => ApiErr::dependency(m),
        }
    }
}

/// Adapter for every canonical domain error: they all expose
/// `code()/reason()/next_action()`; this trait lets `?`/`.map_err(into)`
/// stay uniform across ~30 error types.
pub trait DomainErr {
    fn code(&self) -> String;
    fn reason(&self) -> String;
    fn next_action(&self) -> String;
}

impl<E: DomainErr> From<E> for ApiErr {
    fn from(e: E) -> Self {
        ApiErr::new(e.code(), e.reason(), e.next_action())
    }
}

macro_rules! domain_err {
    ($($t:ty),* $(,)?) => {
        $(impl crate::api::v2::wire::DomainErr for $t {
            fn code(&self) -> String { self.code().to_string() }
            fn reason(&self) -> String { self.reason().to_string() }
            fn next_action(&self) -> String { self.next_action().to_string() }
        })*
    };
}
pub(crate) use domain_err;

// ---------------------------------------------------------------------------
// request decode
// ---------------------------------------------------------------------------

/// The authenticated + scope-resolved call context handed to adapters.
pub struct Cmd<'a> {
    pub registry: &'a DbRegistry,
    pub ctx: &'a ResolvedExecutionContext,
    /// The `payload` object of the request body (empty object if absent).
    pub payload: &'a Value,
    pub idempotency_key: String,
    pub operation: &'static str,
    /// The media byte backend — `None` when the deployment has no bucket
    /// configured; ops that fetch evidence-anchored bytes fail closed then.
    pub media: Option<Arc<crate::media::MediaBackend>>,
}

impl<'a> Cmd<'a> {
    pub fn key(&self) -> &str {
        &self.idempotency_key
    }

    pub fn get(&self, field: &str) -> Option<&'a Value> {
        self.payload.get(field)
    }

    pub fn uuid(&self, field: &str) -> Result<Uuid, ApiErr> {
        uuid_field(self.payload, field)
    }
    pub fn opt_uuid(&self, field: &str) -> Result<Option<Uuid>, ApiErr> {
        opt_uuid_field(self.payload, field)
    }
    pub fn string(&self, field: &str) -> Result<String, ApiErr> {
        string_field(self.payload, field)
    }
    pub fn opt_string(&self, field: &str) -> Result<Option<String>, ApiErr> {
        opt_string_field(self.payload, field)
    }
    /// Exact money — accepts only a JSON string carrying a decimal literal
    /// representable at NUMERIC(28,4); numbers/floats are rejected.
    pub fn money(&self, field: &str) -> Result<Decimal, ApiErr> {
        money_field(self.payload, field)
    }
    pub fn opt_money(&self, field: &str) -> Result<Option<Decimal>, ApiErr> {
        opt_money_field(self.payload, field)
    }
    /// Exact decimal at NUMERIC(28,8)/higher precision — quantities, rates,
    /// unit prices. Same string-only rule, wider scale gate.
    pub fn decimal(&self, field: &str) -> Result<Decimal, ApiErr> {
        decimal_field(self.payload, field)
    }
    pub fn opt_decimal(&self, field: &str) -> Result<Option<Decimal>, ApiErr> {
        opt_decimal_field(self.payload, field)
    }
    pub fn date(&self, field: &str) -> Result<AccountingDate, ApiErr> {
        date_field(self.payload, field)
    }
    pub fn opt_date(&self, field: &str) -> Result<Option<AccountingDate>, ApiErr> {
        opt_date_field(self.payload, field)
    }
    pub fn naive_date(&self, field: &str) -> Result<NaiveDate, ApiErr> {
        naive_date_field(self.payload, field)
    }
    pub fn opt_naive_date(&self, field: &str) -> Result<Option<NaiveDate>, ApiErr> {
        opt_naive_date_field(self.payload, field)
    }
    pub fn datetime(&self, field: &str) -> Result<DateTime<Utc>, ApiErr> {
        datetime_field(self.payload, field)
    }
    pub fn opt_datetime(&self, field: &str) -> Result<Option<DateTime<Utc>>, ApiErr> {
        opt_datetime_field(self.payload, field)
    }
    pub fn i64(&self, field: &str) -> Result<i64, ApiErr> {
        i64_field(self.payload, field)
    }
    pub fn opt_i64(&self, field: &str) -> Result<Option<i64>, ApiErr> {
        opt_i64_field(self.payload, field)
    }
    pub fn i32(&self, field: &str) -> Result<i32, ApiErr> {
        i64_field(self.payload, field)
            .and_then(|v| i32::try_from(v).map_err(|_| ApiErr::invalid_field(field, "i32_range")))
    }
    pub fn opt_i32(&self, field: &str) -> Result<Option<i32>, ApiErr> {
        opt_i64_field(self.payload, field)?
            .map(|v| i32::try_from(v).map_err(|_| ApiErr::invalid_field(field, "i32_range")))
            .transpose()
    }
    pub fn bool(&self, field: &str) -> Result<bool, ApiErr> {
        bool_field(self.payload, field)
    }
    pub fn opt_bool(&self, field: &str) -> Result<Option<bool>, ApiErr> {
        opt_bool_field(self.payload, field)
    }
    pub fn parse_enum<T: ParseEnum>(&self, field: &str) -> Result<T, ApiErr> {
        enum_field::<T>(self.payload, field)
    }
    pub fn opt_enum<T: ParseEnum>(&self, field: &str) -> Result<Option<T>, ApiErr> {
        opt_enum_field::<T>(self.payload, field)
    }
    /// Raw JSON value passthrough for `serde_json::Value` spec fields.
    pub fn value(&self, field: &str) -> Result<Value, ApiErr> {
        value_field(self.payload, field)
    }
    pub fn opt_value(&self, field: &str) -> Result<Option<Value>, ApiErr> {
        Ok(self.get(field).filter(|v| !v.is_null()).cloned())
    }
    /// Typed list — the element decoder runs per item with `field[i]` paths.
    pub fn list<T>(
        &self,
        field: &str,
        d: impl Fn(&Value) -> Result<T, ApiErr>,
    ) -> Result<Vec<T>, ApiErr> {
        match self.get(field) {
            None | Some(Value::Null) => Ok(Vec::new()),
            Some(Value::Array(items)) => {
                if items.len() > MAX_BATCH_ITEMS {
                    return Err(ApiErr::invalid_field(
                        field,
                        format!("batch_too_large:max:{MAX_BATCH_ITEMS}"),
                    ));
                }
                items
                    .iter()
                    .map(|v| d(v).map_err(|e| e.field(field)))
                    .collect()
            }
            _ => Err(ApiErr::invalid_field(field, "expected_array")),
        }
    }
    /// Optional typed list — `None` when the field is absent/null.
    pub fn opt_list<T>(
        &self,
        field: &str,
        d: impl Fn(&Value) -> Result<T, ApiErr>,
    ) -> Result<Option<Vec<T>>, ApiErr> {
        match self.get(field) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Array(items)) => {
                if items.len() > MAX_BATCH_ITEMS {
                    return Err(ApiErr::invalid_field(
                        field,
                        format!("batch_too_large:max:{MAX_BATCH_ITEMS}"),
                    ));
                }
                items
                    .iter()
                    .map(|v| d(v).map_err(|e| e.field(field)))
                    .collect::<Result<Vec<_>, _>>()
                    .map(Some)
            }
            _ => Err(ApiErr::invalid_field(field, "expected_array")),
        }
    }
    /// uuid-keyed map (`BTreeMap<Uuid, T>`) — deterministic ordering.
    pub fn uuid_map<T>(
        &self,
        field: &str,
        d: impl Fn(&Value) -> Result<T, ApiErr>,
    ) -> Result<BTreeMap<Uuid, T>, ApiErr> {
        match self.get(field) {
            Some(Value::Object(m)) => {
                let mut out = BTreeMap::new();
                for (k, v) in m {
                    let key = Uuid::parse_str(k)
                        .map_err(|_| ApiErr::invalid_field(field, "uuid_map_key"))?;
                    out.insert(key, d(v).map_err(|e| e.field(field))?);
                }
                Ok(out)
            }
            _ => Err(ApiErr::invalid_field(field, "expected_object")),
        }
    }
}

/// An enum decodable from its `parse(&str) -> Option<Self>`.
pub trait ParseEnum: Sized {
    fn parse_wire(s: &str) -> Option<Self>;
}

// --- field decoders ---------------------------------------------------------

fn field<'a>(v: &'a Value, f: &str) -> Result<&'a Value, ApiErr> {
    v.get(f)
        .filter(|x| !x.is_null())
        .ok_or_else(|| ApiErr::invalid_field(f, "missing_required"))
}

pub fn uuid_field(v: &Value, f: &str) -> Result<Uuid, ApiErr> {
    match field(v, f)? {
        Value::String(s) => {
            Uuid::parse_str(s.trim()).map_err(|_| ApiErr::invalid_field(f, "invalid_uuid"))
        }
        _ => Err(ApiErr::invalid_field(f, "expected_string")),
    }
}

pub fn opt_uuid_field(v: &Value, f: &str) -> Result<Option<Uuid>, ApiErr> {
    v.get(f)
        .filter(|x| !x.is_null())
        .map(|_| uuid_field(v, f))
        .transpose()
}

pub fn string_field(v: &Value, f: &str) -> Result<String, ApiErr> {
    match field(v, f)? {
        Value::String(s) => {
            if s.len() > MAX_STRING_FIELD_LEN {
                return Err(ApiErr::invalid_field(f, "string_too_long"));
            }
            Ok(s.clone())
        }
        _ => Err(ApiErr::invalid_field(f, "expected_string")),
    }
}

pub fn opt_string_field(v: &Value, f: &str) -> Result<Option<String>, ApiErr> {
    v.get(f)
        .filter(|x| !x.is_null())
        .map(|_| string_field(v, f))
        .transpose()
}

fn parse_decimal(s: &str, f: &str, max_scale: u32) -> Result<Decimal, ApiErr> {
    let d = Decimal::from_str(s.trim()).map_err(|_| ApiErr::invalid_field(f, "invalid_decimal"))?;
    if d.scale() > max_scale && d.round_dp(max_scale) != d {
        return Err(ApiErr::invalid_field(f, "decimal_scale_exceeded"));
    }
    Ok(d.normalize())
}

pub fn money_field(v: &Value, f: &str) -> Result<Decimal, ApiErr> {
    match field(v, f)? {
        Value::String(s) => {
            let d = parse_decimal(s, f, 4)?;
            // NUMERIC(28,4): |v| < 1e24 (24 integer digits).
            if d.abs() >= Decimal::from(10i128.pow(24)) {
                return Err(ApiErr::invalid_field(f, "money_magnitude"));
            }
            Ok(d)
        }
        _ => Err(ApiErr::invalid_field(f, "expected_money_string")),
    }
}

pub fn opt_money_field(v: &Value, f: &str) -> Result<Option<Decimal>, ApiErr> {
    v.get(f)
        .filter(|x| !x.is_null())
        .map(|_| money_field(v, f))
        .transpose()
}

pub fn decimal_field(v: &Value, f: &str) -> Result<Decimal, ApiErr> {
    match field(v, f)? {
        Value::String(s) => parse_decimal(s, f, 12),
        _ => Err(ApiErr::invalid_field(f, "expected_decimal_string")),
    }
}

pub fn opt_decimal_field(v: &Value, f: &str) -> Result<Option<Decimal>, ApiErr> {
    v.get(f)
        .filter(|x| !x.is_null())
        .map(|_| decimal_field(v, f))
        .transpose()
}

pub fn date_field(v: &Value, f: &str) -> Result<AccountingDate, ApiErr> {
    match field(v, f)? {
        Value::String(s) => AccountingDate::parse(s.trim())
            .map_err(|_| ApiErr::invalid_field(f, "invalid_date:YYYY-MM-DD")),
        _ => Err(ApiErr::invalid_field(f, "expected_date_string")),
    }
}

pub fn opt_date_field(v: &Value, f: &str) -> Result<Option<AccountingDate>, ApiErr> {
    v.get(f)
        .filter(|x| !x.is_null())
        .map(|_| date_field(v, f))
        .transpose()
}

pub fn naive_date_field(v: &Value, f: &str) -> Result<NaiveDate, ApiErr> {
    Ok(date_field(v, f)?.naive())
}

pub fn opt_naive_date_field(v: &Value, f: &str) -> Result<Option<NaiveDate>, ApiErr> {
    opt_date_field(v, f).map(|o| o.map(|d| d.naive()))
}

pub fn datetime_field(v: &Value, f: &str) -> Result<DateTime<Utc>, ApiErr> {
    match field(v, f)? {
        Value::String(s) => DateTime::parse_from_rfc3339(s.trim())
            .map(|d| d.with_timezone(&Utc))
            .map_err(|_| ApiErr::invalid_field(f, "invalid_datetime:rfc3339")),
        _ => Err(ApiErr::invalid_field(f, "expected_datetime_string")),
    }
}

pub fn opt_datetime_field(v: &Value, f: &str) -> Result<Option<DateTime<Utc>>, ApiErr> {
    v.get(f)
        .filter(|x| !x.is_null())
        .map(|_| datetime_field(v, f))
        .transpose()
}

pub fn i64_field(v: &Value, f: &str) -> Result<i64, ApiErr> {
    match field(v, f)? {
        Value::Number(n) => n
            .as_i64()
            .ok_or_else(|| ApiErr::invalid_field(f, "expected_integer")),
        _ => Err(ApiErr::invalid_field(f, "expected_integer")),
    }
}

pub fn opt_i64_field(v: &Value, f: &str) -> Result<Option<i64>, ApiErr> {
    v.get(f)
        .filter(|x| !x.is_null())
        .map(|_| i64_field(v, f))
        .transpose()
}

pub fn bool_field(v: &Value, f: &str) -> Result<bool, ApiErr> {
    match field(v, f)? {
        Value::Bool(b) => Ok(*b),
        _ => Err(ApiErr::invalid_field(f, "expected_bool")),
    }
}

pub fn opt_bool_field(v: &Value, f: &str) -> Result<Option<bool>, ApiErr> {
    v.get(f)
        .filter(|x| !x.is_null())
        .map(|_| bool_field(v, f))
        .transpose()
}

pub fn enum_field<T: ParseEnum>(v: &Value, f: &str) -> Result<T, ApiErr> {
    let s = string_field(v, f)?;
    T::parse_wire(&s).ok_or_else(|| ApiErr::invalid_field(f, "unknown_variant"))
}

pub fn opt_enum_field<T: ParseEnum>(v: &Value, f: &str) -> Result<Option<T>, ApiErr> {
    v.get(f)
        .filter(|x| !x.is_null())
        .map(|_| enum_field::<T>(v, f))
        .transpose()
}

pub fn value_field(v: &Value, f: &str) -> Result<Value, ApiErr> {
    Ok(field(v, f)?.clone())
}

// ---------------------------------------------------------------------------
// scope resolution + handler plumbing
// ---------------------------------------------------------------------------

fn header_uuid(headers: &HeaderMap, name: &str, field: &str) -> Result<Option<Uuid>, ApiErr> {
    match headers.get(name).and_then(|v| v.to_str().ok()) {
        Some(s) if !s.trim().is_empty() => Uuid::parse_str(s.trim())
            .map(Some)
            .map_err(|_| ApiErr::invalid_field(field, "invalid_uuid")),
        _ => Ok(None),
    }
}

fn header_string(headers: &HeaderMap, name: &str, field: &str) -> Result<Option<String>, ApiErr> {
    match headers.get(name).and_then(|v| v.to_str().ok()) {
        Some(s) if !s.trim().is_empty() => {
            if s.len() > MAX_REFERENCE_LEN {
                return Err(ApiErr::invalid_field(field, "string_too_long"));
            }
            Ok(Some(s.trim().to_string()))
        }
        _ => Ok(None),
    }
}

fn selection(headers: &HeaderMap) -> Result<RequestSelection, ApiErr> {
    Ok(RequestSelection {
        entity_id: header_uuid(headers, "x-entity-id", "x-entity-id")?,
        book_id: header_uuid(headers, "x-book-id", "x-book-id")?,
        correlation_id: header_string(headers, "x-correlation-id", "x-correlation-id")?,
        causation_id: header_string(headers, "x-causation-id", "x-causation-id")?,
    })
}

/// The API key the request carries instead of a person's token.
fn api_key(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(axum::http::header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
        .map(str::trim)
        .filter(|token| token.starts_with(api_keys::PREFIX))
}

/// [`resolve`] for the routes that are open to API keys as well: commands and
/// reads. A key works in its own workspace only.
async fn resolve_caller(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<(Arc<DbRegistry>, ResolvedExecutionContext), ApiErr> {
    let Some(key) = api_key(headers) else {
        return resolve(state, headers).await;
    };
    let registry = state
        .registry
        .clone()
        .ok_or_else(|| ApiErr::dependency("registry_not_configured"))?;
    let (key_id, tenant_id) = api_keys::authenticate(&registry, key)
        .await
        .map_err(|_| ApiErr::dependency("api_key_lookup"))?
        .ok_or_else(|| {
            ApiErr::new(
                "UNAUTHENTICATED",
                "api_key_invalid",
                "use a key that is not revoked or expired",
            )
        })?;
    if let Err(seconds) = api_keys::admit(key_id) {
        let mut refused = ApiErr::new(
            "RATE_LIMITED",
            "api_key_rate",
            format!("wait {seconds} seconds and retry"),
        );
        refused.retry_after = Some(seconds);
        return Err(refused);
    }
    let named = header_uuid(headers, crate::auth::TENANT_CONTEXT_HEADER, "x-tenant-id")?;
    if named.is_some_and(|named| named != tenant_id) {
        return Err(ApiErr::new(
            "FORBIDDEN",
            "api_key_other_workspace",
            "leave out x-tenant-id or name the key's own workspace",
        ));
    }
    let ctx = authorization::resolve_api_key(&registry, key_id, tenant_id, &selection(headers)?)
        .await
        .map_err(ApiErr::from)?;
    Ok((registry, ctx))
}

/// [`resolve_caller`] for a read. A key reads only when it holds a capability
/// that reads; it then sees what any member of the workspace can.
async fn resolve_reader(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<(Arc<DbRegistry>, ResolvedExecutionContext), ApiErr> {
    let (registry, ctx) = resolve_caller(state, headers).await?;
    if ctx.is_api_key() && !ctx.has_scope("ledger:read") {
        return Err(ApiErr::new(
            "FORBIDDEN",
            "api_key_cannot_read",
            "use a key with a reading capability",
        ));
    }
    Ok((registry, ctx))
}

/// Authenticate (`tenant_context`) then resolve the canonical execution
/// context (`resolve_rest`) — scope arrives ONLY through the server-side
/// catalog; the request carries entity/book selection headers. A person only:
/// an API key is refused here, so a new route is closed to keys by default.
pub async fn resolve(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<(Arc<DbRegistry>, ResolvedExecutionContext), ApiErr> {
    if api_key(headers).is_some() {
        return Err(ApiErr::new(
            "FORBIDDEN",
            "person_required",
            "sign in as a person",
        ));
    }
    let registry = state
        .registry
        .clone()
        .ok_or_else(|| ApiErr::dependency("registry_not_configured"))?;
    let tenant = crate::api::tenant_context(state, headers)
        .await
        .map_err(|e| ApiErr::from(e))?;
    let selection = selection(headers)?;
    let ctx = authorization::resolve_rest(&registry, &tenant, &selection)
        .await
        .map_err(ApiErr::from)?;
    Ok((registry, ctx))
}

/// Why a request body was not read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BodyFault {
    TooLarge,
    /// What is wrong with it, for the caller who sent it.
    Unreadable(String),
}

/// A request body as `T`. The one place a v2 body is read, so none is read
/// without its size being checked first.
pub fn json_body<T: DeserializeOwned>(body: &[u8], max: usize) -> Result<T, BodyFault> {
    if body.len() > max {
        return Err(BodyFault::TooLarge);
    }
    let Json(value) =
        Json::from_bytes(body).map_err(|refused| BodyFault::Unreadable(refused.body_text()))?;
    Ok(value)
}

/// [`json_body`] for a read whose input does not fit a query string. It is held
/// to a command's payload, so whatever can be previewed can also be sent.
pub fn read_body(body: &Bytes) -> Result<Value, ApiErr> {
    let max = crate::finance::commands::envelope::MAX_PAYLOAD_BYTES;
    json_body(body, max).map_err(|fault| {
        let reason = match fault {
            BodyFault::TooLarge => format!("payload_too_large:max:{max}"),
            BodyFault::Unreadable(_) => "expected_json".to_string(),
        };
        ApiErr::invalid_field("body", reason)
    })
}

/// [`json_body`] for the routes that take a body of their own shape.
pub fn typed_body<T: DeserializeOwned>(body: &Bytes) -> Result<T, ApiErr> {
    json_body(body, MAX_BODY_BYTES).map_err(|fault| {
        ApiErr::invalid(match fault {
            BodyFault::TooLarge => "body_too_large",
            BodyFault::Unreadable(_) => "the body has the wrong fields",
        })
    })
}

/// Decode the command envelope body `{idempotency_key, payload}`.
pub fn envelope_body(body: &Bytes) -> Result<(String, Value), ApiErr> {
    let v: Value = json_body(body, MAX_BODY_BYTES).map_err(|fault| match fault {
        BodyFault::TooLarge => ApiErr::invalid(format!("body_too_large:max:{MAX_BODY_BYTES}")),
        BodyFault::Unreadable(_) => ApiErr::invalid("malformed_json"),
    })?;
    if !v.is_object() {
        return Err(ApiErr::invalid("expected_object_body"));
    }
    let key = string_field(&v, "idempotency_key")?;
    if key.is_empty() || key.len() > MAX_IDEMPOTENCY_KEY_LEN {
        return Err(ApiErr::invalid_field(
            "idempotency_key",
            format!("length_out_of_range:1..={MAX_IDEMPOTENCY_KEY_LEN}"),
        ));
    }
    let payload = v.get("payload").cloned().unwrap_or(Value::Null);
    if !(payload.is_object() || payload.is_null()) {
        return Err(ApiErr::invalid_field("payload", "expected_object"));
    }
    let payload = if payload.is_null() {
        Value::Object(Map::new())
    } else {
        payload
    };
    if serde_json::to_vec(&payload)
        .map(|b| b.len())
        .unwrap_or(usize::MAX)
        > crate::finance::commands::envelope::MAX_PAYLOAD_BYTES
    {
        return Err(ApiErr::invalid_field(
            "payload",
            "payload_too_large:max:65536",
        ));
    }
    Ok((key, payload))
}

/// Execute one canonical command: authenticate, resolve scope, decode,
/// call the service fn, render the recorded Execution.
pub async fn command<F>(
    state: AppState,
    headers: HeaderMap,
    body: Bytes,
    operation: &'static str,
    call: F,
) -> Response
where
    F: for<'c> FnOnce(
        &'c Cmd<'c>,
    ) -> Pin<Box<dyn Future<Output = Result<Execution, ApiErr>> + Send + 'c>>,
{
    match command_inner(state, headers, body, operation, call).await {
        Ok(exec) => Json(execution_json(operation, exec)).into_response(),
        Err(e) => e.into_response(),
    }
}

async fn command_inner<F>(
    state: AppState,
    headers: HeaderMap,
    body: Bytes,
    operation: &'static str,
    call: F,
) -> Result<Execution, ApiErr>
where
    F: for<'c> FnOnce(
        &'c Cmd<'c>,
    ) -> Pin<Box<dyn Future<Output = Result<Execution, ApiErr>> + Send + 'c>>,
{
    let (key, payload) = envelope_body(&body)?;
    let (registry, ctx) = resolve_caller(&state, &headers).await?;
    if ctx.is_api_key() {
        if let Some(reason) = api_keys::refused(operation) {
            return Err(ApiErr::new("FORBIDDEN", reason, "a person has to do this"));
        }
    }
    let cmd = Cmd {
        registry: &registry,
        ctx: &ctx,
        payload: &payload,
        idempotency_key: key,
        operation,
        media: state.media_backend.clone(),
    };
    call(&cmd).await
}

// ---------------------------------------------------------------------------
// reads
// ---------------------------------------------------------------------------

/// Parsed read-call context: resolved scope + raw query params.
pub struct ReadCtx<'a> {
    pub registry: &'a DbRegistry,
    pub ctx: &'a ResolvedExecutionContext,
    pub query: &'a Map<String, Value>,
}

impl<'a> ReadCtx<'a> {
    /// Effective entity — the resolved context is the authority; a query
    /// `entity_id` may only confirm it (never widen).
    pub fn entity(&self) -> Uuid {
        self.ctx.entity_id()
    }
    pub fn book(&self) -> Option<Uuid> {
        self.ctx.book_id()
    }

    fn qstr(&self, f: &str) -> Option<String> {
        self.query
            .get(f)
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }
    pub fn q_uuid(&self, f: &str) -> Result<Option<Uuid>, ApiErr> {
        self.qstr(f)
            .map(|s| Uuid::parse_str(&s).map_err(|_| ApiErr::invalid_field(f, "invalid_uuid")))
            .transpose()
    }
    pub fn q_string(&self, f: &str) -> Result<Option<String>, ApiErr> {
        match self.qstr(f) {
            Some(s) if s.len() > MAX_STRING_FIELD_LEN => {
                Err(ApiErr::invalid_field(f, "string_too_long"))
            }
            s => Ok(s),
        }
    }
    pub fn q_i64(&self, f: &str) -> Result<Option<i64>, ApiErr> {
        self.qstr(f)
            .map(|s| {
                s.parse::<i64>()
                    .map_err(|_| ApiErr::invalid_field(f, "invalid_integer"))
            })
            .transpose()
    }
    pub fn q_bool(&self, f: &str) -> Result<Option<bool>, ApiErr> {
        self.qstr(f)
            .map(|s| match s.as_str() {
                "true" | "1" => Ok(true),
                "false" | "0" => Ok(false),
                _ => Err(ApiErr::invalid_field(f, "invalid_bool")),
            })
            .transpose()
    }
    pub fn q_date(&self, f: &str) -> Result<Option<AccountingDate>, ApiErr> {
        self.qstr(f)
            .map(|s| {
                AccountingDate::parse(&s).map_err(|_| ApiErr::invalid_field(f, "invalid_date"))
            })
            .transpose()
    }
    pub fn q_enum<T: ParseEnum>(&self, f: &str) -> Result<Option<T>, ApiErr> {
        self.qstr(f)
            .map(|s| T::parse_wire(&s).ok_or_else(|| ApiErr::invalid_field(f, "unknown_variant")))
            .transpose()
    }
    pub fn q_uuid_list(&self, f: &str) -> Result<Vec<Uuid>, ApiErr> {
        match self.qstr(f) {
            None => Ok(Vec::new()),
            Some(s) => s
                .split(',')
                .map(|p| {
                    Uuid::parse_str(p.trim()).map_err(|_| ApiErr::invalid_field(f, "invalid_uuid"))
                })
                .collect(),
        }
    }
    /// `limit` is capped server-side at `MAX_PAGE_LIMIT`; negative/zero
    /// values are rejected rather than silently clamped.
    pub fn limit(&self, default: i64) -> Result<i64, ApiErr> {
        match self.q_i64("limit")? {
            Some(n) if n <= 0 => Err(ApiErr::invalid_field("limit", "must_be_positive")),
            Some(n) => Ok(n.min(MAX_PAGE_LIMIT)),
            None => Ok(default),
        }
    }
    pub fn cursor(&self) -> Result<Option<String>, ApiErr> {
        match self.qstr("cursor") {
            Some(c) if c.len() > MAX_CURSOR_LEN => {
                Err(ApiErr::invalid_field("cursor", "string_too_long"))
            }
            cursor => Ok(cursor),
        }
    }
}

/// Run a `(registry, ctx)` service read and wrap the result JSON.
pub async fn read<F, T>(
    state: AppState,
    headers: HeaderMap,
    query: Map<String, Value>,
    f: F,
) -> Response
where
    F: for<'c> FnOnce(
        &'c ReadCtx<'c>,
    ) -> Pin<Box<dyn Future<Output = Result<T, ApiErr>> + Send + 'c>>,
    T: Into<Value>,
{
    match read_inner(state, headers, query, f).await {
        Ok(v) => Json(wrap_read(v)).into_response(),
        Err(e) => e.into_response(),
    }
}

async fn read_inner<F, T>(
    state: AppState,
    headers: HeaderMap,
    query: Map<String, Value>,
    f: F,
) -> Result<T, ApiErr>
where
    F: for<'c> FnOnce(
        &'c ReadCtx<'c>,
    ) -> Pin<Box<dyn Future<Output = Result<T, ApiErr>> + Send + 'c>>,
    T: Into<Value>,
{
    let (registry, ctx) = resolve_reader(&state, &headers).await?;
    let r = ReadCtx {
        registry: &registry,
        ctx: &ctx,
        query: &query,
    };
    f(&r).await
}

/// Run a `tx`-level domain read inside the pinned read snapshot:
/// `REPEATABLE READ, READ ONLY` set before `verify_execution_binding`'s
/// first SELECT — identical to the reporting lane's convention.
pub async fn read_tx<F, T>(
    state: AppState,
    headers: HeaderMap,
    query: Map<String, Value>,
    f: F,
) -> Response
where
    F: for<'c> FnOnce(
            &'c ReadCtx<'c>,
            &'c DatabaseTransaction,
        ) -> Pin<Box<dyn Future<Output = Result<T, ApiErr>> + Send + 'c>>
        + Send
        + 'static,
    T: Into<Value> + 'static + Send,
{
    read_tx_prepared(state, headers, query, |_, _| Box::pin(async { Ok(()) }), f).await
}

/// [`read_tx`] with a `prepare` step that runs after authentication and
/// before the read-only transaction opens — for reads whose data must exist
/// first (an idempotent install the read transaction itself cannot write,
/// and whose snapshot would otherwise predate it).
pub async fn read_tx_prepared<F, T, P>(
    state: AppState,
    headers: HeaderMap,
    query: Map<String, Value>,
    prepare: P,
    f: F,
) -> Response
where
    P: for<'c> FnOnce(
            &'c DbRegistry,
            &'c ResolvedExecutionContext,
        ) -> Pin<Box<dyn Future<Output = Result<(), ApiErr>> + Send + 'c>>
        + Send
        + 'static,
    F: for<'c> FnOnce(
            &'c ReadCtx<'c>,
            &'c DatabaseTransaction,
        ) -> Pin<Box<dyn Future<Output = Result<T, ApiErr>> + Send + 'c>>
        + Send
        + 'static,
    T: Into<Value> + 'static + Send,
{
    match read_tx_inner(state, headers, query, prepare, f).await {
        Ok(v) => Json(wrap_read(v)).into_response(),
        Err(e) => e.into_response(),
    }
}

/// [`read_tx`] for a read whose answer is a file. Never cached: it is a
/// customer's document.
pub async fn read_file<F>(
    state: AppState,
    headers: HeaderMap,
    query: Map<String, Value>,
    f: F,
) -> Response
where
    F: for<'c> FnOnce(
            &'c ReadCtx<'c>,
            &'c DatabaseTransaction,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<crate::finance::documents_out::load::File, ApiErr>>
                    + Send
                    + 'c,
            >,
        > + Send
        + 'static,
{
    match read_tx_inner(state, headers, query, |_, _| Box::pin(async { Ok(()) }), f).await {
        Ok(file) => file.into_response(),
        Err(e) => e.into_response(),
    }
}

async fn read_tx_inner<F, T, P>(
    state: AppState,
    headers: HeaderMap,
    query: Map<String, Value>,
    prepare: P,
    f: F,
) -> Result<T, ApiErr>
where
    P: for<'c> FnOnce(
            &'c DbRegistry,
            &'c ResolvedExecutionContext,
        ) -> Pin<Box<dyn Future<Output = Result<(), ApiErr>> + Send + 'c>>
        + Send
        + 'static,
    F: for<'c> FnOnce(
            &'c ReadCtx<'c>,
            &'c DatabaseTransaction,
        ) -> Pin<Box<dyn Future<Output = Result<T, ApiErr>> + Send + 'c>>
        + Send
        + 'static,
    T: 'static + Send,
{
    let (registry, ctx) = resolve_reader(&state, &headers).await?;
    prepare(&registry, &ctx).await?;
    let target: Target = authorization::open_routing_target(&registry, ctx.route())
        .await
        .map_err(ApiErr::from)?;
    let owned = ctx.clone();
    let r_query = query;
    let reg2 = registry.clone();
    routing::with_tenant_connection(&registry, target, move |tx| {
        Box::pin(async move {
            tx.execute_unprepared("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
                .await
                .map_err(|e| ApiErr::from(PersistenceError::Storage(e.to_string())))?;
            authorization::verify_execution_binding(tx, &owned)
                .await
                .map_err(ApiErr::from)?;
            let r = ReadCtx {
                registry: &reg2,
                ctx: &owned,
                query: &r_query,
            };
            f(&r, tx).await
        })
    })
    .await
}

fn wrap_read<T: Into<Value>>(v: T) -> Value {
    json!({ "ok": true, "data": v.into() })
}

// ---------------------------------------------------------------------------
// execution / receipt / effect rendering
// ---------------------------------------------------------------------------

pub fn execution_json(operation: &str, exec: Execution) -> Value {
    match exec {
        Execution::Committed { receipt, effects } => json!({
            "ok": true,
            "operation": operation,
            "replayed": false,
            "state": receipt_state(&receipt.state),
            "receipt": receipt_json(&receipt),
            "effects": effects_json(&effects),
        }),
        Execution::Replay { receipt, effects } => json!({
            "ok": true,
            "operation": operation,
            "replayed": true,
            "state": receipt_state(&receipt.state),
            "receipt": receipt_json(&receipt),
            "effects": effects_json(&effects),
        }),
    }
}

fn receipt_state(s: &ReceiptState) -> &'static str {
    s.as_str()
}

pub fn receipt_json(r: &CommandReceipt) -> Value {
    json!({
        "command_id": r.command_id.to_string(),
        "operation": r.operation,
        "contract_version": r.contract_version,
        "idempotency_key": r.idempotency_key,
        "payload_digest": r.payload_digest,
        "principal_kind": r.principal_kind,
        "principal_id": r.principal_id.to_string(),
        "membership_id": r.membership_id.map(|u| u.to_string()),
        "entity_id": r.entity_id.to_string(),
        "book_id": r.book_id.map(|u| u.to_string()),
        "claim_id": r.claim_id.map(|u| u.to_string()),
        "channel": r.channel,
        "state": r.state.as_str(),
        "result": r.result,
        "error_code": r.error_code,
        "error_reason": r.error_reason,
        "business_ids": r.business_ids,
        "correlation_id": r.correlation_id,
        "causation_id": r.causation_id,
        "created_at": r.created_at.map(render::format_utc_isoformat),
        "completed_at": r.completed_at.map(render::format_utc_isoformat),
    })
}

pub fn effects_json(effects: &[CommandEffect]) -> Value {
    Value::Array(effects.iter().map(effect_json).collect())
}

pub fn effect_json(e: &CommandEffect) -> Value {
    json!({
        "effect_id": e.effect_id.to_string(),
        "command_id": e.command_id.to_string(),
        "ordinal": e.ordinal,
        "effect_kind": e.effect_kind,
        "effect_key": e.effect_key,
        "target_book_id": e.target_book_id.map(|u| u.to_string()),
        "target": e.target,
        "request_digest": e.request_digest,
        "outcome": e.outcome.as_str(),
        "result_ref": e.result_ref,
        "created_at": e.created_at.map(render::format_utc_isoformat),
    })
}

/// 200 JSON body for hand-written (meta) handlers.
pub fn ok_json(v: Value) -> Response {
    Json(v).into_response()
}

/// `{items, next_cursor}` — the standard paged-list envelope.
pub fn paged(items: Vec<Value>, next_cursor: Option<String>) -> Value {
    json!({ "items": items, "next_cursor": next_cursor })
}

/// `{item}` or a truthful 404.
pub fn found(item: Option<Value>) -> Result<Value, ApiErr> {
    item.ok_or_else(|| {
        ApiErr::new(
            "RESOURCE_NOT_FOUND",
            "resource_not_found",
            "verify the id or list resources",
        )
    })
}

// --- shared render helpers for row encoders --------------------------------

pub fn money_json(d: &Decimal) -> Value {
    Value::String(render::format_money(d))
}

pub fn opt_money_json(d: &Option<Decimal>) -> Value {
    d.as_ref().map(|m| money_json(m)).unwrap_or(Value::Null)
}

pub fn dt_json(t: &DateTime<Utc>) -> Value {
    Value::String(render::format_utc_isoformat(*t))
}

pub fn opt_dt_json(t: &Option<DateTime<Utc>>) -> Value {
    t.as_ref().map(dt_json).unwrap_or(Value::Null)
}

pub fn date_json(d: &AccountingDate) -> Value {
    Value::String(d.to_db_string())
}

pub fn opt_date_json(d: &Option<AccountingDate>) -> Value {
    d.as_ref().map(date_json).unwrap_or(Value::Null)
}

pub fn naive_date_json(d: &NaiveDate) -> Value {
    Value::String(d.format("%Y-%m-%d").to_string())
}

pub fn opt_naive_date_json(d: &Option<NaiveDate>) -> Value {
    d.as_ref().map(naive_date_json).unwrap_or(Value::Null)
}

pub fn uuid_json(u: &Uuid) -> Value {
    Value::String(u.to_string())
}

pub fn opt_uuid_json(u: &Option<Uuid>) -> Value {
    u.as_ref().map(uuid_json).unwrap_or(Value::Null)
}

pub fn opt_i64_json(v: &Option<i64>) -> Value {
    v.map(Value::from).unwrap_or(Value::Null)
}

// ---------------------------------------------------------------------------
// element decoders (list/map/spec decode) + query-spec reads
// ---------------------------------------------------------------------------

fn elem_err(f: &str, reason: &str) -> ApiErr {
    ApiErr::invalid_field(f, reason)
}

/// Element decoders take `&Value` — errors carry no field until the
/// enclosing list/map wrapper stamps `.field(..)` on them.
pub fn uuid_v(v: &Value) -> Result<Uuid, ApiErr> {
    match v {
        Value::String(s) => Uuid::parse_str(s.trim()).map_err(|_| elem_err("", "invalid_uuid")),
        _ => Err(elem_err("", "expected_string")),
    }
}

pub fn str_v(v: &Value) -> Result<String, ApiErr> {
    match v {
        Value::String(s) => {
            if s.len() > MAX_STRING_FIELD_LEN {
                return Err(elem_err("", "string_too_long"));
            }
            Ok(s.clone())
        }
        _ => Err(elem_err("", "expected_string")),
    }
}

pub fn money_v(v: &Value) -> Result<Decimal, ApiErr> {
    match v {
        Value::String(s) => {
            let d = parse_decimal(s, "", 4)?;
            if d.abs() >= Decimal::from(10i128.pow(24)) {
                return Err(elem_err("", "money_magnitude"));
            }
            Ok(d)
        }
        _ => Err(elem_err("", "expected_money_string")),
    }
}

pub fn dec_v(v: &Value) -> Result<Decimal, ApiErr> {
    match v {
        Value::String(s) => parse_decimal(s, "", 12),
        _ => Err(elem_err("", "expected_decimal_string")),
    }
}

pub fn date_v(v: &Value) -> Result<AccountingDate, ApiErr> {
    match v {
        Value::String(s) => {
            AccountingDate::parse(s.trim()).map_err(|_| elem_err("", "invalid_date:YYYY-MM-DD"))
        }
        _ => Err(elem_err("", "expected_date_string")),
    }
}

pub fn naive_date_v(v: &Value) -> Result<NaiveDate, ApiErr> {
    date_v(v).map(|d| d.naive())
}

pub fn dt_v(v: &Value) -> Result<DateTime<Utc>, ApiErr> {
    match v {
        Value::String(s) => DateTime::parse_from_rfc3339(s.trim())
            .map(|d| d.with_timezone(&Utc))
            .map_err(|_| elem_err("", "invalid_datetime:rfc3339")),
        _ => Err(elem_err("", "expected_datetime_string")),
    }
}

pub fn i64_v(v: &Value) -> Result<i64, ApiErr> {
    match v {
        Value::Number(n) => n.as_i64().ok_or_else(|| elem_err("", "expected_integer")),
        _ => Err(elem_err("", "expected_integer")),
    }
}

pub fn i32_v(v: &Value) -> Result<i32, ApiErr> {
    i64_v(v).and_then(|n| i32::try_from(n).map_err(|_| elem_err("", "i32_range")))
}

pub fn bool_v(v: &Value) -> Result<bool, ApiErr> {
    match v {
        Value::Bool(b) => Ok(*b),
        _ => Err(elem_err("", "expected_bool")),
    }
}

pub fn val_v(v: &Value) -> Result<Value, ApiErr> {
    Ok(v.clone())
}

pub fn enum_v<T: ParseEnum>(v: &Value) -> Result<T, ApiErr> {
    let s = str_v(v)?;
    T::parse_wire(&s).ok_or_else(|| elem_err("", "unknown_variant"))
}

pub fn i32_field(v: &Value, f: &str) -> Result<i32, ApiErr> {
    i64_field(v, f)
        .and_then(|n| i32::try_from(n).map_err(|_| ApiErr::invalid_field(f, "i32_range")))
}

pub fn opt_i32_field(v: &Value, f: &str) -> Result<Option<i32>, ApiErr> {
    opt_i64_field(v, f)?
        .map(|n| i32::try_from(n).map_err(|_| ApiErr::invalid_field(f, "i32_range")))
        .transpose()
}

pub fn opt_value_field(v: &Value, f: &str) -> Result<Option<Value>, ApiErr> {
    Ok(v.get(f).filter(|x| !x.is_null()).cloned())
}

/// Nested object field → typed decode (`d` is the spec decoder).
pub fn dec_field<T>(
    v: &Value,
    f: &str,
    d: impl Fn(&Value) -> Result<T, ApiErr>,
) -> Result<T, ApiErr> {
    d(field(v, f)?).map_err(|e| e.field(f))
}

pub fn dec_opt_field<T>(
    v: &Value,
    f: &str,
    d: impl Fn(&Value) -> Result<T, ApiErr>,
) -> Result<Option<T>, ApiErr> {
    v.get(f)
        .filter(|x| !x.is_null())
        .map(|x| d(x).map_err(|e| e.field(f)))
        .transpose()
}

/// Free-fn list decode from an arbitrary `Value` (spec-struct fields).
pub fn list_field<T>(
    v: &Value,
    f: &str,
    d: impl Fn(&Value) -> Result<T, ApiErr>,
) -> Result<Vec<T>, ApiErr> {
    match field(v, f)? {
        Value::Array(items) => {
            if items.len() > MAX_BATCH_ITEMS {
                return Err(ApiErr::invalid_field(
                    f,
                    format!("batch_too_large:max:{MAX_BATCH_ITEMS}"),
                ));
            }
            items.iter().map(|x| d(x).map_err(|e| e.field(f))).collect()
        }
        _ => Err(ApiErr::invalid_field(f, "expected_array")),
    }
}

pub fn opt_list_field<T>(
    v: &Value,
    f: &str,
    d: impl Fn(&Value) -> Result<T, ApiErr>,
) -> Result<Option<Vec<T>>, ApiErr> {
    v.get(f)
        .filter(|x| !x.is_null())
        .map(|_| list_field(v, f, &d))
        .transpose()
}

/// `BTreeMap<String, T>` — string keys, deterministic order.
pub fn string_map_field<T>(
    v: &Value,
    f: &str,
    d: impl Fn(&Value) -> Result<T, ApiErr>,
) -> Result<BTreeMap<String, T>, ApiErr> {
    match field(v, f)? {
        Value::Object(m) => {
            let mut out = BTreeMap::new();
            for (k, x) in m {
                out.insert(k.clone(), d(x).map_err(|e| e.field(f))?);
            }
            Ok(out)
        }
        _ => Err(ApiErr::invalid_field(f, "expected_object")),
    }
}

pub fn uuid_map_field<T>(
    v: &Value,
    f: &str,
    d: impl Fn(&Value) -> Result<T, ApiErr>,
) -> Result<BTreeMap<Uuid, T>, ApiErr> {
    match field(v, f)? {
        Value::Object(m) => {
            let mut out = BTreeMap::new();
            for (k, x) in m {
                let key =
                    Uuid::parse_str(k).map_err(|_| ApiErr::invalid_field(f, "uuid_map_key"))?;
                out.insert(key, d(x).map_err(|e| e.field(f))?);
            }
            Ok(out)
        }
        _ => Err(ApiErr::invalid_field(f, "expected_object")),
    }
}

pub fn opt_uuid_map_field<T>(
    v: &Value,
    f: &str,
    d: impl Fn(&Value) -> Result<T, ApiErr>,
) -> Result<Option<BTreeMap<Uuid, T>>, ApiErr> {
    v.get(f)
        .filter(|x| !x.is_null())
        .map(|_| uuid_map_field(v, f, &d))
        .transpose()
}

pub fn opt_string_map_field<T>(
    v: &Value,
    f: &str,
    d: impl Fn(&Value) -> Result<T, ApiErr>,
) -> Result<Option<BTreeMap<String, T>>, ApiErr> {
    v.get(f)
        .filter(|x| !x.is_null())
        .map(|_| string_map_field(v, f, &d))
        .transpose()
}

impl<'a> Cmd<'a> {
    pub fn string_map<T>(
        &self,
        field: &str,
        d: impl Fn(&Value) -> Result<T, ApiErr>,
    ) -> Result<BTreeMap<String, T>, ApiErr> {
        string_map_field(self.payload, field, d)
    }
    pub fn opt_uuid_map<T>(
        &self,
        field: &str,
        d: impl Fn(&Value) -> Result<T, ApiErr>,
    ) -> Result<Option<BTreeMap<Uuid, T>>, ApiErr> {
        opt_uuid_map_field(self.payload, field, d)
    }
    pub fn opt_string_map<T>(
        &self,
        field: &str,
        d: impl Fn(&Value) -> Result<T, ApiErr>,
    ) -> Result<Option<BTreeMap<String, T>>, ApiErr> {
        opt_string_map_field(self.payload, field, d)
    }
}

impl<'a> ReadCtx<'a> {
    /// A spec/filter object passed as one JSON-string query param
    /// (`?filter={...}`) decoded through the generated spec decoder.
    pub fn q_json(&self, f: &str) -> Result<Option<Value>, ApiErr> {
        match self.qstr(f) {
            None => Ok(None),
            Some(s) => {
                let v: Value = serde_json::from_str(&s)
                    .map_err(|_| ApiErr::invalid_field(f, "malformed_json_param"))?;
                if !v.is_object() {
                    return Err(ApiErr::invalid_field(f, "expected_object"));
                }
                Ok(Some(v))
            }
        }
    }
    pub fn q_spec<T>(
        &self,
        f: &str,
        d: impl Fn(&Value) -> Result<T, ApiErr>,
    ) -> Result<Option<T>, ApiErr> {
        self.q_json(f)?
            .map(|v| {
                d(&v).map_err(|e| {
                    // Name the field inside the parameter, not only the parameter.
                    let at = match &e.field {
                        Some(inner) => format!("{f}.{inner}"),
                        None => f.to_string(),
                    };
                    e.field(&at)
                })
            })
            .transpose()
    }
    pub fn q_naive_date(&self, f: &str) -> Result<Option<NaiveDate>, ApiErr> {
        self.q_date(f).map(|o| o.map(|d| d.naive()))
    }
    pub fn q_datetime(&self, f: &str) -> Result<Option<DateTime<Utc>>, ApiErr> {
        self.qstr(f)
            .map(|s| {
                DateTime::parse_from_rfc3339(s.trim())
                    .map(|d| d.with_timezone(&Utc))
                    .map_err(|_| ApiErr::invalid_field(f, "invalid_datetime:rfc3339"))
            })
            .transpose()
    }
    pub fn q_string_list(&self, f: &str) -> Result<Vec<String>, ApiErr> {
        match self.qstr(f) {
            None => Ok(Vec::new()),
            Some(s) => Ok(s
                .split(',')
                .map(|p| p.trim().to_string())
                .filter(|p| !p.is_empty())
                .collect()),
        }
    }
    pub fn q_uuid_or_ctx_entity(&self, f: &str) -> Result<Uuid, ApiErr> {
        match self.q_uuid(f)? {
            Some(u) => {
                if u != self.ctx.entity_id() {
                    return Err(ApiErr::invalid_field(f, "entity_mismatch"));
                }
                Ok(u)
            }
            None => Ok(self.ctx.entity_id()),
        }
    }
    /// Required uuid query param.
    pub fn q_uuid_req(&self, f: &str) -> Result<Uuid, ApiErr> {
        self.q_uuid(f)?
            .ok_or_else(|| ApiErr::invalid_field(f, "missing_required"))
    }
    pub fn q_string_req(&self, f: &str) -> Result<String, ApiErr> {
        self.q_string(f)?
            .ok_or_else(|| ApiErr::invalid_field(f, "missing_required"))
    }
    pub fn q_i64_req(&self, f: &str) -> Result<i64, ApiErr> {
        self.q_i64(f)?
            .ok_or_else(|| ApiErr::invalid_field(f, "missing_required"))
    }
    pub fn q_bool_req(&self, f: &str) -> Result<bool, ApiErr> {
        self.q_bool(f)?
            .ok_or_else(|| ApiErr::invalid_field(f, "missing_required"))
    }
    pub fn q_date_req(&self, f: &str) -> Result<AccountingDate, ApiErr> {
        self.q_date(f)?
            .ok_or_else(|| ApiErr::invalid_field(f, "missing_required"))
    }
    pub fn q_datetime_req(&self, f: &str) -> Result<DateTime<Utc>, ApiErr> {
        self.q_datetime(f)?
            .ok_or_else(|| ApiErr::invalid_field(f, "missing_required"))
    }
    pub fn q_naive_date_req(&self, f: &str) -> Result<NaiveDate, ApiErr> {
        self.q_naive_date(f)?
            .ok_or_else(|| ApiErr::invalid_field(f, "missing_required"))
    }
    pub fn q_enum_req<T: ParseEnum>(&self, f: &str) -> Result<T, ApiErr> {
        self.q_enum::<T>(f)?
            .ok_or_else(|| ApiErr::invalid_field(f, "missing_required"))
    }
}

#[cfg(test)]
mod body_tests {
    use super::*;

    #[test]
    fn a_body_is_measured_before_it_is_read() {
        let body = br#"{"a":1}"#;
        let read: Value = json_body(body, body.len()).expect("it fits");
        assert_eq!(read, json!({"a": 1}));
        assert_eq!(
            json_body::<Value>(body, body.len() - 1),
            Err(BodyFault::TooLarge)
        );
        // Too long is said even of what could never be read.
        assert_eq!(json_body::<Value>(b"{{{{", 3), Err(BodyFault::TooLarge));
        for wrong in [&b""[..], b"{", b"{} {}", b"nonsense"] {
            assert!(matches!(
                json_body::<Value>(wrong, 64),
                Err(BodyFault::Unreadable(_))
            ));
        }
    }

    #[test]
    fn each_kind_of_body_keeps_its_own_words() {
        let reason = |e: ApiErr| (e.reason, e.field);
        let max = crate::finance::commands::envelope::MAX_PAYLOAD_BYTES;
        let field = Some("body".to_string());
        assert_eq!(
            reason(read_body(&Bytes::from(vec![b' '; max + 1])).unwrap_err()),
            ("payload_too_large:max:65536".to_string(), field.clone())
        );
        assert_eq!(
            reason(read_body(&Bytes::from_static(b"{")).unwrap_err()),
            ("expected_json".to_string(), field)
        );
        let long = Bytes::from(vec![b' '; MAX_BODY_BYTES + 1]);
        assert_eq!(
            reason(typed_body::<Value>(&long).unwrap_err()),
            ("body_too_large".to_string(), None)
        );
        assert_eq!(
            reason(envelope_body(&long).unwrap_err()),
            ("body_too_large:max:262144".to_string(), None)
        );
        assert_eq!(
            reason(envelope_body(&Bytes::from_static(b"{")).unwrap_err()),
            ("malformed_json".to_string(), None)
        );
    }
}
