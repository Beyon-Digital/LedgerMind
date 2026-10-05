//! REST perimeter — `/api/v1/*` for the accounting engine, taxation engine,
//! copilot tool registry, and the media bucket.
//!
//! The GraphQL contract is frozen by the golden fixtures, so new surface area
//! lands here as additive REST (Req 7.1 posture):
//!
//! * Auth mirrors the GraphQL handler's canonical-then-legacy resolution but
//!   RETURNS REAL HTTP STATUS — `401` unauthenticated, `403` scope-denied —
//!   unlike `/graphql` which degrades auth failures into GraphQL errors.
//! * Every handler runs inside `db::routing`'s tenant scope via the services;
//!   `x-tenant-id` selects the tenant exactly like the GraphQL perimeter.
//! * Money fields are Monetary_Strings in/out; the copilot `tools/invoke`
//!   path additionally refuses binary floats at the gate.
//! * Uniform error envelope: `{"error": {"code": "<CODE>", "message": "...",
//!   "field": "<name>"?}}` — extractor rejections map into it too.

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, patch, post},
    Json, Router,
};
use futures::StreamExt;
use serde::Deserialize;

use crate::accounting::{self, AccountSpec, AccountingError, JournalEntrySpec, ReportRange};
use crate::auth::{self, TenantContext};
use crate::contacts::{self, ContactPatch, ContactSpec};
use crate::copilot::{
    self,
    tools::{self, ToolError},
};
use crate::errors::AuthError;
use crate::media::{self, MediaError};
use crate::tax::{self, TaxCodeSpec, TaxError, TaxMode, TaxedEntrySpec};
use crate::AppState;
use uuid::Uuid;

pub mod v2;

// ---------------------------------------------------------------------------
// Auth + scope plumbing
// ---------------------------------------------------------------------------

/// Resolve the acting tenant context, mirroring `graphql_handler`'s
/// canonical-then-legacy chain — but yielding real HTTP auth statuses.
pub(crate) async fn tenant_context(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<TenantContext, AuthError> {
    match (state.auth_verifier.as_ref(), state.registry.as_ref()) {
        (Some(verifier), Some(registry)) => {
            let requested_tenant = headers
                .get(auth::TENANT_CONTEXT_HEADER)
                .and_then(|v| v.to_str().ok());
            let token =
                bearer_token(headers).ok_or(AuthError::Unauthorized("missing bearer token"))?;
            auth::resolve_external_tenant_context(verifier, registry, &token, requested_tenant)
                .await
        }
        (Some(_), None) => Err(AuthError::ServerMisconfiguration(
            "auth data plane is not configured",
        )),
        (None, _) => {
            // Fail closed: a missing/empty HS256 secret must never verify
            // tokens — that would let anyone forge a tenant context.
            let secret = std::env::var(auth::JWT_SIGNING_SECRET_ENV)
                .ok()
                .filter(|s| !s.trim().is_empty())
                .ok_or(AuthError::ServerMisconfiguration(
                    "JWT_SIGNING_SECRET is not configured",
                ))?;
            let requested_tenant = headers
                .get(auth::TENANT_CONTEXT_HEADER)
                .and_then(|v| v.to_str().ok());
            let token =
                bearer_token(headers).ok_or(AuthError::Unauthorized("missing bearer token"))?;
            auth::resolve_tenant_context(&token, &secret, requested_tenant)
        }
    }
}

fn bearer_token(headers: &HeaderMap) -> Option<String> {
    headers
        .get(axum::http::header::AUTHORIZATION)?
        .to_str()
        .ok()
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
}

/// Contract error code per HTTP status (Req 7.1 names `UNAUTHENTICATED`/
/// `FORBIDDEN`; Req 1.2/5.5 use `BAD_USER_INPUT` and `NOT_FOUND`).
fn status_code_label(status: StatusCode) -> &'static str {
    match status {
        StatusCode::BAD_REQUEST => "BAD_USER_INPUT",
        StatusCode::UNAUTHORIZED => "UNAUTHENTICATED",
        StatusCode::FORBIDDEN => "FORBIDDEN",
        StatusCode::NOT_FOUND => "NOT_FOUND",
        StatusCode::CONFLICT => "CONFLICT",
        StatusCode::PAYLOAD_TOO_LARGE => "PAYLOAD_TOO_LARGE",
        StatusCode::UNPROCESSABLE_ENTITY => "BAD_USER_INPUT",
        StatusCode::SERVICE_UNAVAILABLE => "SERVICE_UNAVAILABLE",
        _ => "INTERNAL_ERROR",
    }
}

/// Uniform JSON error body per the API contract:
/// `{"error": {"code": "<CODE>", "message": "..."}}`; `field` names the
/// offending argument for `BAD_USER_INPUT` (Req 5.5).
fn error_with_field(
    status: StatusCode,
    code: &'static str,
    message: impl Into<String>,
    field: Option<String>,
) -> Response {
    let mut err = serde_json::json!({"code": code, "message": message.into()});
    if let Some(f) = field {
        err["field"] = serde_json::Value::String(f);
    }
    (status, Json(serde_json::json!({"error": err}))).into_response()
}

fn error(status: StatusCode, message: impl Into<String>) -> Response {
    error_with_field(status, status_code_label(status), message, None)
}

/// `Json<T>` whose extractor rejections (malformed JSON, wrong content-type,
/// missing fields, over the body cap) map into the contract error envelope
/// instead of Axum's default bodies.
struct ContractJson<T>(T);

impl<S, T> axum::extract::FromRequest<S> for ContractJson<T>
where
    S: Send + Sync,
    T: serde::de::DeserializeOwned,
{
    type Rejection = Response;

    async fn from_request(req: axum::extract::Request, state: &S) -> Result<Self, Self::Rejection> {
        match <Json<T> as axum::extract::FromRequest<S>>::from_request(req, state).await {
            Ok(Json(value)) => Ok(ContractJson(value)),
            Err(rejection) => Err(error(rejection.status(), rejection.body_text())),
        }
    }
}

/// `Bytes` extractor with the same envelope mapping — oversized uploads
/// surface as `PAYLOAD_TOO_LARGE` JSON rather than Axum's default 413 body.
struct ContractBytes(Bytes);

impl<S> axum::extract::FromRequest<S> for ContractBytes
where
    S: Send + Sync,
{
    type Rejection = Response;

    async fn from_request(req: axum::extract::Request, state: &S) -> Result<Self, Self::Rejection> {
        match Bytes::from_request(req, state).await {
            Ok(bytes) => Ok(ContractBytes(bytes)),
            Err(rejection) => Err(error(rejection.status(), rejection.body_text())),
        }
    }
}

/// `Query<T>` whose malformed-query rejections map into the contract error
/// envelope — `?include_inactive=maybe` returns `BAD_USER_INPUT` JSON rather
/// than Axum's plain-text rejection.
struct ContractQuery<T>(T);

impl<S, T> axum::extract::FromRequestParts<S> for ContractQuery<T>
where
    S: Send + Sync,
    T: serde::de::DeserializeOwned,
{
    type Rejection = Response;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        state: &S,
    ) -> Result<Self, Self::Rejection> {
        match <Query<T> as axum::extract::FromRequestParts<S>>::from_request_parts(parts, state)
            .await
        {
            Ok(Query(value)) => Ok(ContractQuery(value)),
            Err(rejection) => Err(error(rejection.status(), rejection.body_text())),
        }
    }
}

fn auth_error(e: AuthError) -> Response {
    match e {
        AuthError::Unauthorized(m) => error(StatusCode::UNAUTHORIZED, m),
        AuthError::Forbidden(m) => error(StatusCode::FORBIDDEN, m),
        AuthError::ServerMisconfiguration(m) => error(StatusCode::INTERNAL_SERVER_ERROR, m),
    }
}

/// Guard: the acting context must carry `scope` else 403.
#[allow(clippy::result_large_err)]
fn require_scope(ctx: &TenantContext, scope: &str) -> Result<(), Response> {
    if ctx.scopes.iter().any(|s| s == scope) {
        Ok(())
    } else {
        Err(error(
            StatusCode::FORBIDDEN,
            format!("missing required scope {scope:?}"),
        ))
    }
}

fn accounting_error(e: AccountingError) -> Response {
    match e {
        AccountingError::Validation(v) => error_with_field(
            StatusCode::BAD_REQUEST,
            "BAD_USER_INPUT",
            v.message,
            Some(v.field),
        ),
        AccountingError::NotFound(m) => error(StatusCode::NOT_FOUND, m),
        AccountingError::Persistence(p) => error(StatusCode::INTERNAL_SERVER_ERROR, p.to_string()),
    }
}

fn tax_error(e: TaxError) -> Response {
    match e {
        TaxError::Validation { field, message } => error_with_field(
            StatusCode::BAD_REQUEST,
            "BAD_USER_INPUT",
            message,
            Some(field),
        ),
        TaxError::Compute(c) => error(StatusCode::BAD_REQUEST, c.to_string()),
        TaxError::Conflict(m) => error(StatusCode::CONFLICT, m),
        TaxError::NotFound(m) => error(StatusCode::NOT_FOUND, m),
        TaxError::Persistence(p) => error(StatusCode::INTERNAL_SERVER_ERROR, p.to_string()),
        TaxError::Accounting(a) => accounting_error(a),
    }
}

fn media_error(e: MediaError) -> Response {
    match e {
        MediaError::Validation { field, message } => error_with_field(
            StatusCode::BAD_REQUEST,
            "BAD_USER_INPUT",
            message,
            Some(field),
        ),
        MediaError::TooLarge { size, limit } => error(
            StatusCode::PAYLOAD_TOO_LARGE,
            format!("object of {size} bytes exceeds the {limit}-byte cap"),
        ),
        MediaError::NotFound(m) => error(StatusCode::NOT_FOUND, m),
        // Registry misses are FORBIDDEN per Req 6.2 — tenant scoping makes
        // "not yours" indistinguishable from "doesn't exist" by design.
        MediaError::Forbidden(m) => error(StatusCode::FORBIDDEN, m),
        MediaError::Persistence(p) => error(StatusCode::INTERNAL_SERVER_ERROR, p.to_string()),
        MediaError::Backend(b) => error(StatusCode::INTERNAL_SERVER_ERROR, b.to_string()),
    }
}

fn tool_error(e: ToolError) -> Response {
    match e {
        ToolError::Unknown(n) => error(StatusCode::NOT_FOUND, format!("unknown tool {n:?}")),
        ToolError::Denied { scope } => error(
            StatusCode::FORBIDDEN,
            format!("missing required scope {scope:?}"),
        ),
        ToolError::Arguments(m) => error(StatusCode::BAD_REQUEST, m),
        ToolError::AuditUnavailable(m) => error_with_field(
            StatusCode::SERVICE_UNAVAILABLE,
            "AUDIT_UNAVAILABLE",
            m,
            None,
        ),
        ToolError::Service(m) => error(StatusCode::BAD_REQUEST, m),
    }
}

#[allow(clippy::result_large_err)]
fn registry(state: &AppState) -> Result<&crate::db::DbRegistry, Response> {
    state.registry.as_deref().ok_or_else(|| {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "data plane is not configured",
        )
    })
}

#[allow(clippy::result_large_err)]
fn media_backend(state: &AppState) -> Result<&media::MediaBackend, Response> {
    state.media_backend.as_deref().ok_or_else(|| {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "media backend is not configured",
        )
    })
}

// ---------------------------------------------------------------------------
// Accounting engine
// ---------------------------------------------------------------------------

async fn list_accounts(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let ctx = match tenant_context(&state, &headers).await.map_err(auth_error) {
        Ok(c) => c,
        Err(r) => return r,
    };
    if let Err(r) = require_scope(&ctx, "ledger:read") {
        return r;
    }
    let registry = match registry(&state) {
        Ok(r) => r,
        Err(r) => return r,
    };
    match accounting::list_accounts(registry, &ctx).await {
        Ok(accounts) => Json(serde_json::json!({"accounts": accounts})).into_response(),
        Err(e) => accounting_error(e),
    }
}

async fn upsert_account(
    State(state): State<AppState>,
    headers: HeaderMap,
    ContractJson(spec): ContractJson<AccountSpec>,
) -> Response {
    let ctx = match tenant_context(&state, &headers).await.map_err(auth_error) {
        Ok(c) => c,
        Err(r) => return r,
    };
    if let Err(r) = require_scope(&ctx, "ledger:write") {
        return r;
    }
    let registry = match registry(&state) {
        Ok(r) => r,
        Err(r) => return r,
    };
    match accounting::upsert_account(registry, &ctx, &spec).await {
        Ok(outcome) => {
            // A committed event is 200; a rejected commit (version conflict)
            // is 409 — REST clients must not have to inspect `success`.
            let status = if outcome.success {
                StatusCode::OK
            } else {
                StatusCode::CONFLICT
            };
            (
                status,
                Json(serde_json::json!({
                    "success": outcome.success,
                    "aggregate_version": outcome.dynamic_version,
                    "execution_code": outcome.execution_code,
                    "tracking_error": outcome.tracking_error,
                })),
            )
                .into_response()
        }
        Err(e) => accounting_error(e),
    }
}

async fn get_account(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(number): Path<String>,
) -> Response {
    let ctx = match tenant_context(&state, &headers).await.map_err(auth_error) {
        Ok(c) => c,
        Err(r) => return r,
    };
    if let Err(r) = require_scope(&ctx, "ledger:read") {
        return r;
    }
    let registry = match registry(&state) {
        Ok(r) => r,
        Err(r) => return r,
    };
    match accounting::get_account(registry, &ctx, &number).await {
        Ok(Some(account)) => Json(serde_json::json!({"account": account})).into_response(),
        Ok(None) => error(
            StatusCode::NOT_FOUND,
            format!("account {number:?} not found"),
        ),
        Err(e) => accounting_error(e),
    }
}

// ---------------------------------------------------------------------------
// Contacts (customer/vendor reference data)
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct ContactsQuery {
    kind: Option<String>,
}

async fn list_contacts(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<ContactsQuery>,
) -> Response {
    let ctx = match tenant_context(&state, &headers).await.map_err(auth_error) {
        Ok(c) => c,
        Err(r) => return r,
    };
    if let Err(r) = require_scope(&ctx, "ledger:read") {
        return r;
    }
    let registry = match registry(&state) {
        Ok(r) => r,
        Err(r) => return r,
    };
    match contacts::list_contacts(registry, &ctx, query.kind).await {
        Ok(list) => Json(serde_json::json!({"contacts": list})).into_response(),
        Err(e) => accounting_error(e),
    }
}

async fn create_contact(
    State(state): State<AppState>,
    headers: HeaderMap,
    ContractJson(spec): ContractJson<ContactSpec>,
) -> Response {
    let ctx = match tenant_context(&state, &headers).await.map_err(auth_error) {
        Ok(c) => c,
        Err(r) => return r,
    };
    if let Err(r) = require_scope(&ctx, "ledger:write") {
        return r;
    }
    let registry = match registry(&state) {
        Ok(r) => r,
        Err(r) => return r,
    };
    match contacts::create_contact(registry, &ctx, &spec).await {
        Ok(contact) => (
            StatusCode::CREATED,
            Json(serde_json::json!({"contact": contact})),
        )
            .into_response(),
        Err(e) => accounting_error(e),
    }
}

async fn update_contact(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    ContractJson(patch): ContractJson<ContactPatch>,
) -> Response {
    let ctx = match tenant_context(&state, &headers).await.map_err(auth_error) {
        Ok(c) => c,
        Err(r) => return r,
    };
    if let Err(r) = require_scope(&ctx, "ledger:write") {
        return r;
    }
    let id = match Uuid::parse_str(id.trim()) {
        Ok(id) => id,
        Err(_) => return error(StatusCode::BAD_REQUEST, "contact id must be a UUID"),
    };
    let registry = match registry(&state) {
        Ok(r) => r,
        Err(r) => return r,
    };
    match contacts::update_contact(registry, &ctx, id, &patch).await {
        Ok(Some(contact)) => Json(serde_json::json!({"contact": contact})).into_response(),
        Ok(None) => error(StatusCode::NOT_FOUND, "contact not found"),
        Err(e) => accounting_error(e),
    }
}

/// Deactivate = the soft delete: `commercial_documents.contact_id` FKs keep
/// history attached, so removal is `is_active = false`, not a row delete.
async fn deactivate_contact(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let ctx = match tenant_context(&state, &headers).await.map_err(auth_error) {
        Ok(c) => c,
        Err(r) => return r,
    };
    if let Err(r) = require_scope(&ctx, "ledger:write") {
        return r;
    }
    let id = match Uuid::parse_str(id.trim()) {
        Ok(id) => id,
        Err(_) => return error(StatusCode::BAD_REQUEST, "contact id must be a UUID"),
    };
    let registry = match registry(&state) {
        Ok(r) => r,
        Err(r) => return r,
    };
    let patch = ContactPatch {
        name: None,
        email: None,
        phone: None,
        notes: None,
        is_active: Some(false),
    };
    match contacts::update_contact(registry, &ctx, id, &patch).await {
        Ok(Some(contact)) => Json(serde_json::json!({"contact": contact})).into_response(),
        Ok(None) => error(StatusCode::NOT_FOUND, "contact not found"),
        Err(e) => accounting_error(e),
    }
}

async fn post_journal_entry(
    State(state): State<AppState>,
    headers: HeaderMap,
    ContractJson(spec): ContractJson<JournalEntrySpec>,
) -> Response {
    let ctx = match tenant_context(&state, &headers).await.map_err(auth_error) {
        Ok(c) => c,
        Err(r) => return r,
    };
    if let Err(r) = require_scope(&ctx, "ledger:write") {
        return r;
    }
    let registry = match registry(&state) {
        Ok(r) => r,
        Err(r) => return r,
    };
    match accounting::post_journal_entry(registry, &ctx, &spec).await {
        Ok(outcome) => {
            // A committed event is 200; a rejected commit (version conflict)
            // is 409 — REST clients must not have to inspect `success`.
            let status = if outcome.success {
                StatusCode::OK
            } else {
                StatusCode::CONFLICT
            };
            (
                status,
                Json(serde_json::json!({
                    "success": outcome.success,
                    "aggregate_version": outcome.dynamic_version,
                    "execution_code": outcome.execution_code,
                    "tracking_error": outcome.tracking_error,
                })),
            )
                .into_response()
        }
        Err(e) => accounting_error(e),
    }
}

#[derive(Debug, Deserialize)]
struct RangeQuery {
    start: Option<String>,
    end: Option<String>,
}

async fn trial_balance(
    State(state): State<AppState>,
    headers: HeaderMap,
    ContractQuery(q): ContractQuery<RangeQuery>,
) -> Response {
    report(state, headers, "ledger:read", |registry, ctx| {
        let range = ReportRange {
            start: q.start,
            end: q.end,
        };
        async move {
            accounting::trial_balance(&registry, &ctx, &range)
                .await
                .map(|r| serde_json::to_value(r).unwrap_or_default())
        }
    })
    .await
}

async fn income_statement(
    State(state): State<AppState>,
    headers: HeaderMap,
    ContractQuery(q): ContractQuery<RangeQuery>,
) -> Response {
    report(state, headers, "ledger:read", |registry, ctx| {
        let range = ReportRange {
            start: q.start,
            end: q.end,
        };
        async move {
            accounting::income_statement(&registry, &ctx, &range)
                .await
                .map(|r| serde_json::to_value(r).unwrap_or_default())
        }
    })
    .await
}

#[derive(Debug, Deserialize)]
struct AsOfQuery {
    as_of: Option<String>,
}

async fn balance_sheet(
    State(state): State<AppState>,
    headers: HeaderMap,
    ContractQuery(q): ContractQuery<AsOfQuery>,
) -> Response {
    report(state, headers, "ledger:read", |registry, ctx| async move {
        accounting::balance_sheet(&registry, &ctx, q.as_of)
            .await
            .map(|r| serde_json::to_value(r).unwrap_or_default())
    })
    .await
}

#[derive(Debug, Deserialize)]
struct GeneralLedgerQuery {
    start: Option<String>,
    end: Option<String>,
    limit: Option<u32>,
}

async fn general_ledger(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(number): Path<String>,
    ContractQuery(q): ContractQuery<GeneralLedgerQuery>,
) -> Response {
    report(state, headers, "ledger:read", |registry, ctx| {
        let range = ReportRange {
            start: q.start,
            end: q.end,
        };
        let limit = q.limit;
        async move {
            accounting::general_ledger(&registry, &ctx, &number, &range, limit)
                .await
                .map(|r| serde_json::to_value(r).unwrap_or_default())
        }
    })
    .await
}

#[derive(Debug, Deserialize)]
struct LedgerPageQuery {
    cursor: Option<String>,
    limit: Option<u32>,
    include_count: Option<bool>,
}

/// `GET /api/v1/ledger` — tenant-wide keyset page, newest first. The
/// `cursor` token is the shared `{unix-micros}~{uuid}` format; `include_count`
/// opts into the aggregate scan.
async fn ledger_page(
    State(state): State<AppState>,
    headers: HeaderMap,
    ContractQuery(q): ContractQuery<LedgerPageQuery>,
) -> Response {
    let cursor = q.cursor;
    let include_count = q.include_count.unwrap_or(false);
    report(state, headers, "ledger:read", |registry, ctx| async move {
        accounting::ledger_page(&registry, &ctx, cursor.as_deref(), q.limit, include_count)
            .await
            .map(|r| serde_json::to_value(r).unwrap_or_default())
    })
    .await
}

/// `GET /api/v1/ledger/{number}/page` — per-account keyset page. The first
/// page is the NEWEST window of the account's history; `next_cursor` walks
/// toward older entries (same `{unix-micros}~{uuid}` token as the tenant-wide
/// page). `opening_balance` includes every omitted older entry, so running
/// balances stay exact across pages. Replaces the legacy report's
/// `ASC + LIMIT` truncation for interactive use.
async fn account_ledger_page(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(number): Path<String>,
    ContractQuery(q): ContractQuery<LedgerPageQuery>,
) -> Response {
    let cursor = q.cursor;
    report(state, headers, "ledger:read", |registry, ctx| async move {
        accounting::account_ledger_page(&registry, &ctx, &number, cursor.as_deref(), q.limit)
            .await
            .map(|r| serde_json::to_value(r).unwrap_or_default())
    })
    .await
}

/// `GET /api/v1/overview` — one round of aggregates (O(1) per account):
/// replaces the web client's per-account ledger fan-out.
async fn overview(State(state): State<AppState>, headers: HeaderMap) -> Response {
    report(state, headers, "ledger:read", |registry, ctx| async move {
        accounting::overview(&registry, &ctx)
            .await
            .map(|r| serde_json::to_value(r).unwrap_or_default())
    })
    .await
}

/// Shared report handler shell: auth → scope → registry → produce → map.
/// `produce` receives an owned registry clone so returned futures are free of
/// request-local lifetimes.
async fn report<F, Fut>(
    state: AppState,
    headers: HeaderMap,
    scope: &'static str,
    produce: F,
) -> Response
where
    F: FnOnce(std::sync::Arc<crate::db::DbRegistry>, TenantContext) -> Fut,
    Fut: std::future::Future<Output = Result<serde_json::Value, AccountingError>>,
{
    let ctx = match tenant_context(&state, &headers).await.map_err(auth_error) {
        Ok(c) => c,
        Err(r) => return r,
    };
    if let Err(r) = require_scope(&ctx, scope) {
        return r;
    }
    let registry = match state.registry.clone() {
        Some(r) => r,
        None => {
            return error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "data plane is not configured",
            )
        }
    };
    let (stats, outcome) = crate::db::observe::track(produce(registry, ctx)).await;
    let mut response = match outcome {
        Ok(v) => Json(v).into_response(),
        Err(e) => accounting_error(e),
    };
    attach_query_stats(&mut response, stats);
    response
}

/// Attach measured statement stats as response headers. Semantics are
/// deliberately narrow: `x-query-count` is the number of statements executed
/// through the `db::observe::query_*`/`execute` helpers INSIDE the handler's
/// `track` scope, and `x-db-ms` is their summed wall time (ms). Statements
/// outside the scope — auth/tenant resolution, connection checkout, catalog
/// lookups done before `track` opens, and any call site that has not adopted
/// the counted helpers — are NOT counted, so the value is a lower bound used
/// to prove a route's fan-out is bounded, not a full request profile.
fn attach_query_stats(response: &mut Response, stats: crate::db::observe::QueryStats) {
    let headers = response.headers_mut();
    if let Ok(v) = stats.statements.to_string().parse() {
        headers.insert("x-query-count", v);
    }
    if let Ok(v) = stats.db_millis().to_string().parse() {
        headers.insert("x-db-ms", v);
    }
}

// ---------------------------------------------------------------------------
// Taxation engine
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct TaxCodeListQuery {
    include_inactive: Option<bool>,
}

async fn list_tax_codes(
    State(state): State<AppState>,
    headers: HeaderMap,
    ContractQuery(q): ContractQuery<TaxCodeListQuery>,
) -> Response {
    let ctx = match tenant_context(&state, &headers).await.map_err(auth_error) {
        Ok(c) => c,
        Err(r) => return r,
    };
    if let Err(r) = require_scope(&ctx, "tax:read") {
        return r;
    }
    let registry = match registry(&state) {
        Ok(r) => r,
        Err(r) => return r,
    };
    match tax::list_tax_codes(registry, &ctx, q.include_inactive.unwrap_or(false)).await {
        Ok(codes) => Json(serde_json::json!({"tax_codes": codes})).into_response(),
        Err(e) => tax_error(e),
    }
}

async fn create_tax_code(
    State(state): State<AppState>,
    headers: HeaderMap,
    ContractJson(spec): ContractJson<TaxCodeSpec>,
) -> Response {
    let ctx = match tenant_context(&state, &headers).await.map_err(auth_error) {
        Ok(c) => c,
        Err(r) => return r,
    };
    if let Err(r) = require_scope(&ctx, "tax:write") {
        return r;
    }
    let registry = match registry(&state) {
        Ok(r) => r,
        Err(r) => return r,
    };
    match tax::create_tax_code(registry, &ctx, &spec).await {
        Ok(code) => Json(serde_json::json!({"tax_code": code})).into_response(),
        Err(e) => tax_error(e),
    }
}

async fn get_tax_code(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(code): Path<String>,
) -> Response {
    let ctx = match tenant_context(&state, &headers).await.map_err(auth_error) {
        Ok(c) => c,
        Err(r) => return r,
    };
    if let Err(r) = require_scope(&ctx, "tax:read") {
        return r;
    }
    let registry = match registry(&state) {
        Ok(r) => r,
        Err(r) => return r,
    };
    match tax::get_tax_code(registry, &ctx, &code).await {
        Ok(code) => Json(serde_json::json!({"tax_code": code})).into_response(),
        Err(e) => tax_error(e),
    }
}

async fn deactivate_tax_code(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(code): Path<String>,
) -> Response {
    let ctx = match tenant_context(&state, &headers).await.map_err(auth_error) {
        Ok(c) => c,
        Err(r) => return r,
    };
    if let Err(r) = require_scope(&ctx, "tax:write") {
        return r;
    }
    let registry = match registry(&state) {
        Ok(r) => r,
        Err(r) => return r,
    };
    match tax::deactivate_tax_code(registry, &ctx, &code).await {
        Ok(code) => Json(serde_json::json!({"tax_code": code})).into_response(),
        Err(e) => tax_error(e),
    }
}

#[derive(Debug, Deserialize)]
struct ComputeBody {
    /// Contract field is `tax_code` (Req 3.2).
    tax_code: String,
    amount: String,
    mode: Option<String>,
}

async fn compute_tax(
    State(state): State<AppState>,
    headers: HeaderMap,
    ContractJson(body): ContractJson<ComputeBody>,
) -> Response {
    let ctx = match tenant_context(&state, &headers).await.map_err(auth_error) {
        Ok(c) => c,
        Err(r) => return r,
    };
    if let Err(r) = require_scope(&ctx, "tax:read") {
        return r;
    }
    let registry = match registry(&state) {
        Ok(r) => r,
        Err(r) => return r,
    };
    let mode = match &body.mode {
        None => None,
        Some(m) => match m.to_uppercase().as_str() {
            "EXCLUSIVE" => Some(TaxMode::Exclusive),
            "INCLUSIVE" => Some(TaxMode::Inclusive),
            _ => {
                return error_with_field(
                    StatusCode::BAD_REQUEST,
                    "BAD_USER_INPUT",
                    format!("invalid mode {m:?}; expected EXCLUSIVE or INCLUSIVE"),
                    Some("mode".to_string()),
                );
            }
        },
    };
    match tax::compute(registry, &ctx, &body.tax_code, &body.amount, mode).await {
        Ok(out) => Json(serde_json::json!({"computation": out})).into_response(),
        Err(e) => tax_error(e),
    }
}

async fn post_taxed_entry(
    State(state): State<AppState>,
    headers: HeaderMap,
    ContractJson(spec): ContractJson<TaxedEntrySpec>,
) -> Response {
    let ctx = match tenant_context(&state, &headers).await.map_err(auth_error) {
        Ok(c) => c,
        Err(r) => return r,
    };
    if let Err(r) = require_scope(&ctx, "tax:write") {
        return r;
    }
    let registry = match registry(&state) {
        Ok(r) => r,
        Err(r) => return r,
    };
    match tax::post_taxed_entry(registry, &ctx, &spec).await {
        Ok(outcome) => {
            // A committed event is 200; a rejected commit (version conflict)
            // is 409 — REST clients must not have to inspect `success`.
            let status = if outcome.success {
                StatusCode::OK
            } else {
                StatusCode::CONFLICT
            };
            (
                status,
                Json(serde_json::json!({
                    "success": outcome.success,
                    "aggregate_version": outcome.dynamic_version,
                    "execution_code": outcome.execution_code,
                    "tracking_error": outcome.tracking_error,
                })),
            )
                .into_response()
        }
        Err(e) => tax_error(e),
    }
}

#[derive(Debug, Deserialize)]
struct TaxReportQuery {
    start: Option<String>,
    end: Option<String>,
    /// Optional pack-registration filter (uuid).
    registration_id: Option<String>,
}

async fn tax_report(
    State(state): State<AppState>,
    headers: HeaderMap,
    ContractQuery(q): ContractQuery<TaxReportQuery>,
) -> Response {
    let ctx = match tenant_context(&state, &headers).await.map_err(auth_error) {
        Ok(c) => c,
        Err(r) => return r,
    };
    if let Err(r) = require_scope(&ctx, "tax:read") {
        return r;
    }
    let registry = match registry(&state) {
        Ok(r) => r,
        Err(r) => return r,
    };
    let range = ReportRange {
        start: q.start,
        end: q.end,
    };
    match tax::tax_report(registry, &ctx, &range, q.registration_id.as_deref()).await {
        Ok(report) => Json(serde_json::to_value(report).unwrap_or_default()).into_response(),
        Err(e) => tax_error(e),
    }
}

// ---- tax packs & registrations (plugin tax systems)

/// `GET /tax/packs` — the bundled pack catalog (static; no DB needed beyond
/// the tenant gate).
async fn list_tax_packs(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let ctx = match tenant_context(&state, &headers).await.map_err(auth_error) {
        Ok(c) => c,
        Err(r) => return r,
    };
    if let Err(r) = require_scope(&ctx, "tax:read") {
        return r;
    }
    Json(serde_json::json!({"packs": tax::list_packs()})).into_response()
}

async fn list_tax_registrations(
    State(state): State<AppState>,
    headers: HeaderMap,
    ContractQuery(q): ContractQuery<TaxCodeListQuery>,
) -> Response {
    let ctx = match tenant_context(&state, &headers).await.map_err(auth_error) {
        Ok(c) => c,
        Err(r) => return r,
    };
    if let Err(r) = require_scope(&ctx, "tax:read") {
        return r;
    }
    let registry = match registry(&state) {
        Ok(r) => r,
        Err(r) => return r,
    };
    match tax::list_registrations(registry, &ctx, q.include_inactive.unwrap_or(false)).await {
        Ok(regs) => Json(serde_json::json!({"registrations": regs})).into_response(),
        Err(e) => tax_error(e),
    }
}

async fn enable_tax_registration(
    State(state): State<AppState>,
    headers: HeaderMap,
    ContractJson(req): ContractJson<tax::EnableRequest>,
) -> Response {
    let ctx = match tenant_context(&state, &headers).await.map_err(auth_error) {
        Ok(c) => c,
        Err(r) => return r,
    };
    if let Err(r) = require_scope(&ctx, "tax:write") {
        return r;
    }
    let registry = match registry(&state) {
        Ok(r) => r,
        Err(r) => return r,
    };
    match tax::enable_registration(registry, &ctx, &req).await {
        Ok(reg) => (
            StatusCode::CREATED,
            Json(serde_json::json!({"registration": reg})),
        )
            .into_response(),
        Err(e) => tax_error(e),
    }
}

async fn disable_tax_registration(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let ctx = match tenant_context(&state, &headers).await.map_err(auth_error) {
        Ok(c) => c,
        Err(r) => return r,
    };
    if let Err(r) = require_scope(&ctx, "tax:write") {
        return r;
    }
    let registry = match registry(&state) {
        Ok(r) => r,
        Err(r) => return r,
    };
    match tax::disable_registration(registry, &ctx, &id).await {
        Ok(reg) => Json(serde_json::json!({"registration": reg})).into_response(),
        Err(e) => tax_error(e),
    }
}

async fn upgrade_tax_registration(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let ctx = match tenant_context(&state, &headers).await.map_err(auth_error) {
        Ok(c) => c,
        Err(r) => return r,
    };
    if let Err(r) = require_scope(&ctx, "tax:write") {
        return r;
    }
    let registry = match registry(&state) {
        Ok(r) => r,
        Err(r) => return r,
    };
    match tax::upgrade_registration(registry, &ctx, &id).await {
        Ok(reg) => Json(serde_json::json!({"registration": reg})).into_response(),
        Err(e) => tax_error(e),
    }
}

#[derive(Debug, Deserialize)]
struct TaxResolveQuery {
    registration_id: Option<String>,
    jurisdiction: Option<String>,
    counterparty_country: Option<String>,
    counterparty_region: Option<String>,
    home_region: Option<String>,
    document_date: Option<String>,
    direction: Option<String>,
}

/// `GET /tax/resolve` — ask the active registrations' providers which
/// materialized codes apply to this supply.
async fn resolve_tax(
    State(state): State<AppState>,
    headers: HeaderMap,
    ContractQuery(q): ContractQuery<TaxResolveQuery>,
) -> Response {
    let ctx = match tenant_context(&state, &headers).await.map_err(auth_error) {
        Ok(c) => c,
        Err(r) => return r,
    };
    if let Err(r) = require_scope(&ctx, "tax:read") {
        return r;
    }
    let registry = match registry(&state) {
        Ok(r) => r,
        Err(r) => return r,
    };
    let req = tax::ResolveRequest {
        registration_id: q.registration_id,
        jurisdiction: q.jurisdiction,
        counterparty_country: q.counterparty_country,
        counterparty_region: q.counterparty_region,
        home_region: q.home_region,
        document_date: q.document_date,
        direction: q.direction,
    };
    match tax::resolve_tax(registry, &ctx, &req).await {
        Ok(rows) => Json(serde_json::json!({"suggestions": rows})).into_response(),
        Err(e) => tax_error(e),
    }
}

// ---------------------------------------------------------------------------
// Copilot engine delegates (advisory surface). Reads mirror the GraphQL
// guards' empty scope set (tenant membership only); mutating delegates are
// stricter than GraphQL by design — they require the `copilot:write` scope
// (see `copilot_write_scope`). Ledger effects additionally pass the
// command gate's own scope checks before any commit.
// ---------------------------------------------------------------------------

fn copilot_failure(e: copilot::CopilotFailure) -> Response {
    use copilot::CopilotFailure;
    match e {
        CopilotFailure::Validation(m) => error(StatusCode::BAD_REQUEST, m),
        CopilotFailure::AuditUnavailable(m) => {
            error(StatusCode::SERVICE_UNAVAILABLE, m.to_string())
        }
        CopilotFailure::Store(s) => copilot_store_error(s),
        other => error(StatusCode::INTERNAL_SERVER_ERROR, other.to_string()),
    }
}

fn copilot_store_error(e: copilot::CopilotStoreError) -> Response {
    use copilot::CopilotStoreError;
    match e {
        CopilotStoreError::NotFound(m) => error(StatusCode::NOT_FOUND, m),
        CopilotStoreError::Persistence(p) => {
            error(StatusCode::INTERNAL_SERVER_ERROR, p.to_string())
        }
    }
}

/// Authenticated ctx + Arc registry — the engine delegate preamble shared by
/// every copilot REST handler.
async fn copilot_scope(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<(TenantContext, copilot::CopilotEngine), Response> {
    let ctx = tenant_context(state, headers).await.map_err(auth_error)?;
    let registry = state.registry.clone().ok_or_else(|| {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "data plane is not configured",
        )
    })?;
    Ok((ctx, copilot::engine_for(registry)))
}

/// `copilot_scope` + an explicit `copilot:write` scope check — used by every
/// mutating delegate (chat turns, suggestion create/accept, reconciliation
/// propose/accept/reject, automation create).
#[allow(clippy::result_large_err)]
async fn copilot_write_scope(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<(TenantContext, copilot::CopilotEngine), Response> {
    let pair = copilot_scope(state, headers).await?;
    require_scope(&pair.0, "copilot:write")?;
    Ok(pair)
}

#[derive(Debug, Deserialize)]
struct ChatBody {
    message: String,
    #[serde(default)]
    session_id: Option<Uuid>,
    /// Ask is conversational; analyze and agent expose only read-capable
    /// tools as planned context. Writes remain a separate, approved invoke.
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    model: Option<String>,
}

async fn copilot_chat(
    State(state): State<AppState>,
    headers: HeaderMap,
    ContractJson(body): ContractJson<ChatBody>,
) -> Response {
    let (ctx, engine) = match copilot_write_scope(&state, &headers).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let mode = body.mode.as_deref().unwrap_or("ask").to_ascii_lowercase();
    if !matches!(mode.as_str(), "ask" | "analyze" | "agent") {
        return error(
            StatusCode::BAD_REQUEST,
            "mode must be ask, analyze, or agent",
        );
    }
    let model = body.model.as_deref().unwrap_or("auto");
    if model.len() > 120 {
        return error(StatusCode::BAD_REQUEST, "model is too long");
    }
    let message = if mode == "agent" {
        format!(
            "Agent mode (advisory only; propose, never execute): {}",
            body.message
        )
    } else {
        body.message
    };
    // The handler mints the session id when absent so the response can echo
    // it — the client reuses it for subsequent turns in the same thread.
    let session_id = body.session_id.unwrap_or_else(Uuid::new_v4);
    match engine.chat(&ctx, Some(session_id), &message, None).await {
        Ok(turn) => {
            let tools = if mode == "agent" {
                copilot::tools::tool_specs()
                    .into_iter()
                    .filter(|tool| tool.required_scope.ends_with(":read"))
                    .map(|tool| serde_json::json!({"name": tool.name, "description": tool.description}))
                    .collect::<Vec<_>>()
            } else {
                Vec::new()
            };
            Json(serde_json::json!({"turn": turn, "session_id": session_id, "mode": mode, "model": model, "planned_tools": tools})).into_response()
        }
        Err(e) => copilot_failure(e),
    }
}

async fn copilot_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let (ctx, engine) = match copilot_scope(&state, &headers).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let Ok(id) = Uuid::parse_str(&id) else {
        return error(StatusCode::BAD_REQUEST, "invalid session id");
    };
    match engine.get_session(&ctx, id).await {
        Ok(session) => Json(serde_json::to_value(session).unwrap_or_default()).into_response(),
        Err(e) => copilot_store_error(e),
    }
}

#[derive(Debug, Deserialize)]
struct SuggestBody {
    transaction_text: String,
    #[serde(default)]
    suggestion_type: Option<String>,
    #[serde(default)]
    proposed_amount: Option<String>,
    #[serde(default)]
    payload: serde_json::Value,
    #[serde(default)]
    aggregate_id: Option<String>,
    #[serde(default)]
    expected_version: i32,
}

async fn copilot_suggest(
    State(state): State<AppState>,
    headers: HeaderMap,
    ContractJson(body): ContractJson<SuggestBody>,
) -> Response {
    let (ctx, engine) = match copilot_write_scope(&state, &headers).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let request = copilot::SuggestionRequest {
        transaction_text: body.transaction_text,
        suggestion_type: body
            .suggestion_type
            .unwrap_or_else(|| copilot::engine::SuggestionRequest::default().suggestion_type),
        proposed_amount: body.proposed_amount,
        payload: body.payload,
        aggregate_id: body.aggregate_id,
        expected_version: body.expected_version,
    };
    match engine.suggest(&ctx, &request, None).await {
        Ok(s) => Json(serde_json::to_value(s).unwrap_or_default()).into_response(),
        Err(e) => copilot_failure(e),
    }
}

async fn copilot_suggestions(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let (ctx, engine) = match copilot_scope(&state, &headers).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    match engine.list_suggestions(&ctx).await {
        Ok(list) => Json(serde_json::to_value(list).unwrap_or_default()).into_response(),
        Err(e) => copilot_store_error(e),
    }
}

#[derive(Debug, Deserialize)]
struct PendingSuggestionsQuery {
    limit: Option<u32>,
}

/// `GET /api/v1/copilot/suggestions/pending` — bounded PENDING review feed
/// (SQL-filtered, never a load-all-then-filter).
async fn copilot_pending_suggestions(
    State(state): State<AppState>,
    headers: HeaderMap,
    ContractQuery(q): ContractQuery<PendingSuggestionsQuery>,
) -> Response {
    let (ctx, engine) = match copilot_scope(&state, &headers).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let (stats, outcome) = crate::db::observe::track(async move {
        match engine.pending_suggestions(&ctx, q.limit).await {
            Ok(list) => Json(serde_json::to_value(list).unwrap_or_default()).into_response(),
            Err(e) => copilot_store_error(e),
        }
    })
    .await;
    let mut response = outcome;
    attach_query_stats(&mut response, stats);
    response
}

async fn copilot_accept_suggestion(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let (ctx, engine) = match copilot_write_scope(&state, &headers).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let Ok(id) = Uuid::parse_str(&id) else {
        return error(StatusCode::BAD_REQUEST, "invalid suggestion id");
    };
    match engine.accept_suggestion(&ctx, id).await {
        Ok(result) => Json(serde_json::to_value(result).unwrap_or_default()).into_response(),
        Err(e) => copilot_failure(e),
    }
}

#[derive(Debug, Deserialize)]
struct ReconCandidateBody {
    id: Uuid,
    description: String,
}

#[derive(Debug, Deserialize)]
struct ProposeReconciliationBody {
    bank_transaction_id: Uuid,
    bank_transaction: String,
    #[serde(default)]
    candidates: Vec<ReconCandidateBody>,
    #[serde(default)]
    proposed_amount: Option<String>,
}

async fn copilot_propose_reconciliation(
    State(state): State<AppState>,
    headers: HeaderMap,
    ContractJson(body): ContractJson<ProposeReconciliationBody>,
) -> Response {
    let (ctx, engine) = match copilot_write_scope(&state, &headers).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let request = copilot::ProposeReconciliationRequest {
        bank_transaction_id: body.bank_transaction_id,
        bank_transaction: body.bank_transaction,
        candidates: body
            .candidates
            .into_iter()
            .map(|c| (c.id, c.description))
            .collect(),
        proposed_amount: body.proposed_amount,
    };
    match engine.propose_reconciliation(&ctx, &request, None).await {
        Ok(p) => Json(serde_json::to_value(p).unwrap_or_default()).into_response(),
        Err(e) => copilot_failure(e),
    }
}

#[derive(Debug, Deserialize)]
struct AcceptReconciliationBody {
    override_reason: String,
}

async fn copilot_accept_reconciliation(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    ContractJson(body): ContractJson<AcceptReconciliationBody>,
) -> Response {
    let (ctx, engine) = match copilot_write_scope(&state, &headers).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let Ok(id) = Uuid::parse_str(&id) else {
        return error(StatusCode::BAD_REQUEST, "invalid proposal id");
    };
    match engine
        .accept_reconciliation(&ctx, id, &body.override_reason)
        .await
    {
        Ok((result, proposal)) => Json(serde_json::json!({
            "gate": serde_json::to_value(result).unwrap_or_default(),
            "proposal": serde_json::to_value(proposal).unwrap_or_default(),
        }))
        .into_response(),
        Err(e) => copilot_failure(e),
    }
}

async fn copilot_reject_reconciliation(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let (ctx, engine) = match copilot_write_scope(&state, &headers).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let Ok(id) = Uuid::parse_str(&id) else {
        return error(StatusCode::BAD_REQUEST, "invalid proposal id");
    };
    match engine.reject_reconciliation(&ctx, id).await {
        Ok(p) => Json(serde_json::to_value(p).unwrap_or_default()).into_response(),
        Err(e) => copilot_failure(e),
    }
}

async fn copilot_automations(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let (ctx, engine) = match copilot_scope(&state, &headers).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    match engine.list_automations(&ctx).await {
        Ok(list) => Json(serde_json::to_value(list).unwrap_or_default()).into_response(),
        Err(e) => copilot_store_error(e),
    }
}

#[derive(Debug, Deserialize)]
struct AutomationBody {
    name: String,
    trigger: serde_json::Value,
    steps: serde_json::Value,
    action: serde_json::Value,
}

async fn copilot_create_automation(
    State(state): State<AppState>,
    headers: HeaderMap,
    ContractJson(body): ContractJson<AutomationBody>,
) -> Response {
    let (ctx, engine) = match copilot_write_scope(&state, &headers).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    match engine
        .create_automation(&ctx, &body.name, body.trigger, body.steps, body.action)
        .await
    {
        Ok(def) => Json(serde_json::to_value(def).unwrap_or_default()).into_response(),
        Err(e) => copilot_store_error(e),
    }
}

// ---------------------------------------------------------------------------
// Copilot tools
// ---------------------------------------------------------------------------

async fn list_tools(State(state): State<AppState>, headers: HeaderMap) -> Response {
    // Authentication still required — the descriptor list is tenant surface.
    if let Err(r) = tenant_context(&state, &headers).await.map_err(auth_error) {
        return r;
    }
    Json(serde_json::json!({"tools": tools::tool_specs()})).into_response()
}

#[derive(Debug, Deserialize)]
struct InvokeBody {
    /// Tool name — the contract field is `tool` (Req 5.1).
    tool: String,
    #[serde(default)]
    arguments: serde_json::Value,
}

async fn invoke_tool(
    State(state): State<AppState>,
    headers: HeaderMap,
    ContractJson(body): ContractJson<InvokeBody>,
) -> Response {
    let ctx = match tenant_context(&state, &headers).await.map_err(auth_error) {
        Ok(c) => c,
        Err(r) => return r,
    };
    let registry = match registry(&state) {
        Ok(r) => r,
        Err(r) => return r,
    };
    match tools::invoke(
        registry,
        &ctx,
        &body.tool,
        body.arguments,
        state.media_backend.as_deref(),
        None,
    )
    .await
    {
        Ok(invocation) => {
            let status = if invocation.invoked {
                StatusCode::OK
            } else {
                StatusCode::FORBIDDEN
            };
            (
                status,
                Json(serde_json::to_value(invocation).unwrap_or_default()),
            )
                .into_response()
        }
        Err(e) => tool_error(e),
    }
}

// ---------------------------------------------------------------------------
// Media bucket
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct MediaListQuery {
    limit: Option<i64>,
    offset: Option<i64>,
    cursor: Option<String>,
    include_count: Option<bool>,
}

async fn list_media(
    State(state): State<AppState>,
    headers: HeaderMap,
    ContractQuery(q): ContractQuery<MediaListQuery>,
) -> Response {
    let ctx = match tenant_context(&state, &headers).await.map_err(auth_error) {
        Ok(c) => c,
        Err(r) => return r,
    };
    if let Err(r) = require_scope(&ctx, "media:read") {
        return r;
    }
    let registry = match registry(&state) {
        Ok(r) => r,
        Err(r) => return r,
    };
    // Keyset path (cursor or count requested) — O(1) per page; the legacy
    // offset path stays for existing callers.
    let (stats, outcome) = if q.cursor.is_some() || q.include_count.unwrap_or(false) {
        let cursor = q.cursor.clone();
        crate::db::observe::track(async move {
            match media::list_page(
                registry,
                &ctx,
                cursor.as_deref(),
                q.limit.unwrap_or(50),
                q.include_count.unwrap_or(false),
            )
            .await
            {
                Ok(page) => Json(serde_json::json!({
                    "objects": page.objects,
                    "next_cursor": page.next_cursor,
                    "total_count": page.total_count,
                }))
                .into_response(),
                Err(e) => media_error(e),
            }
        })
        .await
    } else {
        crate::db::observe::track(async move {
            match media::list(registry, &ctx, q.limit.unwrap_or(50), q.offset.unwrap_or(0)).await {
                Ok(objects) => Json(serde_json::json!({"objects": objects})).into_response(),
                Err(e) => media_error(e),
            }
        })
        .await
    };
    let mut response = outcome;
    attach_query_stats(&mut response, stats);
    response
}

/// `GET /api/v1/media/stats` — aggregates only; the header strip never
/// load-alls the bucket.
async fn media_stats(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let ctx = match tenant_context(&state, &headers).await.map_err(auth_error) {
        Ok(c) => c,
        Err(r) => return r,
    };
    if let Err(r) = require_scope(&ctx, "media:read") {
        return r;
    }
    let registry = match registry(&state) {
        Ok(r) => r,
        Err(r) => return r,
    };
    let (stats, outcome) = crate::db::observe::track(async move {
        match media::stats(registry, &ctx).await {
            Ok(s) => Json(serde_json::json!({
                "total_objects": s.total_objects,
                "total_bytes": s.total_bytes,
                "latest_created_at": s.latest_created_at,
            }))
            .into_response(),
            Err(e) => media_error(e),
        }
    })
    .await;
    let mut response = outcome;
    attach_query_stats(&mut response, stats);
    response
}

const X_FILENAME: &str = "x-filename";

/// `POST /api/v1/media` — raw bytes body; `x-filename` + `content-type`
/// carry the descriptors.
async fn upload_media(
    State(state): State<AppState>,
    headers: HeaderMap,
    ContractBytes(body): ContractBytes,
) -> Response {
    let ctx = match tenant_context(&state, &headers).await.map_err(auth_error) {
        Ok(c) => c,
        Err(r) => return r,
    };
    if let Err(r) = require_scope(&ctx, "media:write") {
        return r;
    }
    let registry = match registry(&state) {
        Ok(r) => r,
        Err(r) => return r,
    };
    let backend = match media_backend(&state) {
        Ok(b) => b,
        Err(r) => return r,
    };
    let filename = headers
        .get(X_FILENAME)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("file");
    let content_type = headers
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/octet-stream");
    match media::upload(registry, &ctx, backend, filename, content_type, &body).await {
        Ok(object) => Json(serde_json::json!({"object": object})).into_response(),
        Err(e) => media_error(e),
    }
}

#[derive(Debug, Deserialize)]
struct UploadUrlBody {
    filename: String,
    content_type: Option<String>,
    size_bytes: Option<u64>,
}

/// `POST /api/v1/media/upload-url` — reserve an object key + mint a
/// direct-upload URL (Azure SAS; `null` on local) AND register the row.
async fn media_upload_url(
    State(state): State<AppState>,
    headers: HeaderMap,
    ContractJson(body): ContractJson<UploadUrlBody>,
) -> Response {
    let ctx = match tenant_context(&state, &headers).await.map_err(auth_error) {
        Ok(c) => c,
        Err(r) => return r,
    };
    if let Err(r) = require_scope(&ctx, "media:write") {
        return r;
    }
    let registry = match registry(&state) {
        Ok(r) => r,
        Err(r) => return r,
    };
    let backend = match media_backend(&state) {
        Ok(b) => b,
        Err(r) => return r,
    };
    let grant = match media::upload_url(&ctx, backend, &body.filename).await {
        Ok(g) => g,
        Err(e) => return media_error(e),
    };
    // Local backend hands out no direct-upload URL — clients POST bytes
    // through `POST /api/v1/media`, so registering a row here would list an
    // object whose bytes can never exist.
    if grant.url.is_none() {
        return Json(serde_json::json!({
            "object_key": grant.object_key,
            "upload_url": serde_json::Value::Null,
            "expires_at": crate::render::format_utc_isoformat(grant.expires_at),
        }))
        .into_response();
    }
    match media::register(
        registry,
        &ctx,
        backend,
        &grant,
        &body.filename,
        body.content_type
            .as_deref()
            .unwrap_or("application/octet-stream"),
        body.size_bytes.unwrap_or(0),
    )
    .await
    {
        Ok(object) => Json(serde_json::json!({
            "object": object,
            "object_key": grant.object_key,
            "upload_url": grant.url,
            "expires_at": crate::render::format_utc_isoformat(grant.expires_at),
        }))
        .into_response(),
        Err(e) => media_error(e),
    }
}

async fn get_media(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let ctx = match tenant_context(&state, &headers).await.map_err(auth_error) {
        Ok(c) => c,
        Err(r) => return r,
    };
    if let Err(r) = require_scope(&ctx, "media:read") {
        return r;
    }
    let registry = match registry(&state) {
        Ok(r) => r,
        Err(r) => return r,
    };
    let backend = match media_backend(&state) {
        Ok(b) => b,
        Err(r) => return r,
    };
    // Req 6.2: the local backend answers with the stored bytes; Azure
    // answers with a short-lived read-SAS URL response.
    if matches!(backend, media::MediaBackend::Local { .. }) {
        return match media::download(registry, &ctx, backend, &id).await {
            Ok((object, bytes)) => media_bytes_response(&object, bytes),
            Err(e) => media_error(e),
        };
    }
    match media::get_object(registry, &ctx, &id).await {
        Ok(object) => {
            // Fail closed: a read-SAS that cannot be minted is an internal
            // error, not a 200 with null grants.
            let grant = match backend
                .read_grant(&object.object_key, chrono::Utc::now())
                .await
            {
                Ok(g) => g,
                Err(e) => return media_error(e.into()),
            };
            Json(serde_json::json!({
                "object": object,
                "content": {
                    "download_path": format!("/api/v1/media/{id}/download"),
                    "read_url": grant.url,
                    "read_url_expires_at":
                        crate::render::format_utc_isoformat(grant.expires_at),
                }
            }))
            .into_response()
        }
        Err(e) => media_error(e),
    }
}

/// Byte stream with the recorded content-type and a sanitized
/// Content-Disposition filename.
fn media_bytes_response(object: &media::MediaObject, bytes: Vec<u8>) -> Response {
    (
        [
            (
                axum::http::header::CONTENT_TYPE,
                object.content_type.clone(),
            ),
            (
                axum::http::header::CONTENT_DISPOSITION,
                format!(
                    "attachment; filename=\"{}\"",
                    media::sanitize_filename(object.original_filename.as_deref().unwrap_or("file"))
                ),
            ),
        ],
        bytes,
    )
        .into_response()
}

/// `GET /api/v1/media/{id}/download` — authenticated byte stream for either
/// backend (kept for Azure callers that cannot follow the SAS redirect).
async fn download_media(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let ctx = match tenant_context(&state, &headers).await.map_err(auth_error) {
        Ok(c) => c,
        Err(r) => return r,
    };
    if let Err(r) = require_scope(&ctx, "media:read") {
        return r;
    }
    let registry = match registry(&state) {
        Ok(r) => r,
        Err(r) => return r,
    };
    let backend = match media_backend(&state) {
        Ok(b) => b,
        Err(r) => return r,
    };
    match media::download(registry, &ctx, backend, &id).await {
        Ok((object, bytes)) => media_bytes_response(&object, bytes),
        Err(e) => media_error(e),
    }
}

async fn delete_media(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let ctx = match tenant_context(&state, &headers).await.map_err(auth_error) {
        Ok(c) => c,
        Err(r) => return r,
    };
    if let Err(r) = require_scope(&ctx, "media:write") {
        return r;
    }
    let registry = match registry(&state) {
        Ok(r) => r,
        Err(r) => return r,
    };
    let backend = match media_backend(&state) {
        Ok(b) => b,
        Err(r) => return r,
    };
    match media::delete(registry, &ctx, backend, &id).await {
        Ok(object) => Json(serde_json::json!({"deleted": object})).into_response(),
        Err(e) => media_error(e),
    }
}

/// `POST /api/v1/media/{id}/extract` — on-device OCR over the stored bytes.
/// Served from the content-checksum-keyed sidecar cache when present; the
/// `ocr` feature gates this route entirely (503 `OCR_MODELS_UNAVAILABLE`
/// with a remediation hint when the models aren't on disk).
#[cfg(feature = "ocr")]
async fn extract_media_text(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let ctx = match tenant_context(&state, &headers).await.map_err(auth_error) {
        Ok(c) => c,
        Err(r) => return r,
    };
    if let Err(r) = require_scope(&ctx, "media:read") {
        return r;
    }
    let registry = match registry(&state) {
        Ok(r) => r,
        Err(r) => return r,
    };
    let backend = match media_backend(&state) {
        Ok(b) => b,
        Err(r) => return r,
    };
    let data_dir = state.local.as_ref().map(|local| local.data_dir.clone());
    match crate::ocr::extract_media_text(registry, &ctx, backend, &id, data_dir.as_deref()).await {
        Ok(extraction) => Json(serde_json::json!({"extraction": extraction})).into_response(),
        Err(crate::ocr::OcrError::ModelsUnavailable(m)) => error_with_field(
            StatusCode::SERVICE_UNAVAILABLE,
            "OCR_MODELS_UNAVAILABLE",
            format!("{m}; rebuild with bundled models or set LEDGERMIND_OCR_MODELS_DIR"),
            None,
        ),
        Err(crate::ocr::OcrError::Unsupported(m)) => error_with_field(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "UNSUPPORTED_MEDIA_TYPE",
            m,
            None,
        ),
        Err(crate::ocr::OcrError::Media(e)) => media_error(e),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

// ---------------------------------------------------------------------------
// Router
// ---------------------------------------------------------------------------

/// The `/api/v1` sub-router — merged into `app_router_with` (additive; the
/// GraphQL contract is untouched). `media_max_bytes` is the cap validated at
/// startup — it bounds the raw-upload body limit so the router and the media
/// service enforce the same configured value.
pub fn api_router(media_max_bytes: u64) -> Router<AppState> {
    let router = Router::new()
        .route("/api/v1/accounts", get(list_accounts).post(upsert_account))
        .route("/api/v1/accounts/{number}", get(get_account))
        .route("/api/v1/contacts", get(list_contacts).post(create_contact))
        .route(
            "/api/v1/contacts/{id}",
            patch(update_contact).delete(deactivate_contact),
        )
        .route("/api/v1/journal-entries", post(post_journal_entry))
        .route("/api/v1/reports/trial-balance", get(trial_balance))
        .route("/api/v1/reports/income-statement", get(income_statement))
        .route("/api/v1/reports/balance-sheet", get(balance_sheet))
        .route("/api/v1/ledger/{number}", get(general_ledger))
        .route("/api/v1/ledger/{number}/page", get(account_ledger_page))
        .route("/api/v1/ledger", get(ledger_page))
        .route("/api/v1/overview", get(overview))
        .route(
            "/api/v1/tax/codes",
            get(list_tax_codes).post(create_tax_code),
        )
        .route(
            "/api/v1/tax/codes/{code}",
            get(get_tax_code).delete(deactivate_tax_code),
        )
        .route("/api/v1/tax/compute", post(compute_tax))
        .route("/api/v1/tax/post", post(post_taxed_entry))
        .route("/api/v1/tax/report", get(tax_report))
        .route("/api/v1/tax/packs", get(list_tax_packs))
        .route("/api/v1/tax/resolve", get(resolve_tax))
        .route(
            "/api/v1/tax/registrations",
            get(list_tax_registrations).post(enable_tax_registration),
        )
        .route(
            "/api/v1/tax/registrations/{id}/upgrade",
            post(upgrade_tax_registration),
        )
        .route(
            "/api/v1/tax/registrations/{id}",
            axum::routing::delete(disable_tax_registration),
        )
        .route("/api/v1/copilot/chat", post(copilot_chat))
        .route("/api/v1/copilot/sessions/{id}", get(copilot_session))
        .route("/api/v1/copilot/suggest", post(copilot_suggest))
        .route("/api/v1/copilot/suggestions", get(copilot_suggestions))
        .route(
            "/api/v1/copilot/suggestions/pending",
            get(copilot_pending_suggestions),
        )
        .route(
            "/api/v1/copilot/suggestions/{id}/accept",
            post(copilot_accept_suggestion),
        )
        .route(
            "/api/v1/copilot/reconciliations",
            post(copilot_propose_reconciliation),
        )
        .route(
            "/api/v1/copilot/reconciliations/{id}/accept",
            post(copilot_accept_reconciliation),
        )
        .route(
            "/api/v1/copilot/reconciliations/{id}/reject",
            post(copilot_reject_reconciliation),
        )
        .route(
            "/api/v1/copilot/automations",
            get(copilot_automations).post(copilot_create_automation),
        )
        .route("/api/v1/copilot/tools", get(list_tools))
        .route("/api/v1/copilot/tools/invoke", post(invoke_tool))
        // Durable conversations/runs (Task 7A) — additive.
        .route(
            "/api/v1/copilot/conversations",
            get(conversations_list).post(conversations_create),
        )
        .route("/api/v1/copilot/conversations/{id}", get(conversations_get))
        .route(
            "/api/v1/copilot/conversations/{id}/runs",
            post(conversations_start_run),
        )
        .route("/api/v1/copilot/runs/{id}", get(runs_get))
        .route("/api/v1/copilot/runs/{id}/events", get(runs_events))
        .route("/api/v1/copilot/runs/{id}/cancel", post(runs_cancel))
        .route(
            "/api/v1/copilot/proposals/{id}/approve",
            post(proposals_approve),
        )
        .route(
            "/api/v1/copilot/proposals/{id}/reject",
            post(proposals_reject),
        )
        .route("/api/v1/copilot/models", get(copilot_models))
        .route("/api/v1/copilot/capabilities", get(copilot_capabilities))
        .route(
            "/api/v1/media",
            get(list_media)
                .post(upload_media)
                .layer(axum::extract::DefaultBodyLimit::max(
                    media_max_bytes as usize,
                )),
        )
        .route("/api/v1/media/stats", get(media_stats))
        .route("/api/v1/media/upload-url", post(media_upload_url))
        .route("/api/v1/media/{id}", get(get_media).delete(delete_media))
        .route("/api/v1/media/{id}/download", get(download_media));
    #[cfg(feature = "ocr")]
    let router = router.merge(ocr_routes());
    router
}

/// Extension point for the `ocr` feature — the extract route exists only in
/// builds compiled with `--features ocr`; other builds keep the surface
/// byte-identical to the pre-feature contract.
#[cfg(feature = "ocr")]
fn ocr_routes() -> Router<AppState> {
    Router::new().route("/api/v1/media/{id}/extract", post(extract_media_text))
}

// ---------------------------------------------------------------------------
// Durable Copilot conversations + runs (Task 7A)
//
// Same perimeter posture as the tool delegates: tenant-scoped reads stay
// membership-gated; mutating endpoints require `copilot:write`. Every
// handler delegates identity to `tenant_context` — no client field is
// ever authoritative.
// ---------------------------------------------------------------------------

use crate::copilot::conversations::runner::{
    ResolveError, RunnerEngine, StartError, StartRunRequest,
};
use crate::copilot::conversations::store as conv_store;

#[allow(clippy::result_large_err)]
fn runner_engine(state: &AppState) -> Result<std::sync::Arc<RunnerEngine>, Response> {
    state.runner.clone().ok_or_else(|| {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "copilot run engine is not configured",
        )
    })
}

#[allow(clippy::result_large_err)]
fn conv_registry(state: &AppState) -> Result<std::sync::Arc<crate::db::DbRegistry>, Response> {
    state.registry.clone().ok_or_else(|| {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "data plane is not configured",
        )
    })
}

#[allow(clippy::result_large_err)]
async fn run_scope(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<(TenantContext, std::sync::Arc<RunnerEngine>), Response> {
    let ctx = tenant_context(state, headers).await.map_err(auth_error)?;
    let engine = runner_engine(state)?;
    // Lazy per-schema restart recovery — a sweep needs a TenantContext, so it
    // can't run at bare startup; the first copilot request per schema sweeps
    // rows stranded by the last process (once, then no-ops).
    engine.recover_once(&ctx);
    Ok((ctx, engine))
}

#[allow(clippy::result_large_err)]
async fn run_write_scope(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<(TenantContext, std::sync::Arc<RunnerEngine>), Response> {
    let pair = run_scope(state, headers).await?;
    require_scope(&pair.0, "copilot:write")?;
    Ok(pair)
}

#[derive(Debug, Deserialize)]
struct CreateConversationBody {
    #[serde(default)]
    title: Option<String>,
}

async fn conversations_create(
    State(state): State<AppState>,
    headers: HeaderMap,
    ContractJson(body): ContractJson<CreateConversationBody>,
) -> Response {
    let (ctx, _) = match run_write_scope(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    let registry = match conv_registry(&state) {
        Ok(r) => r,
        Err(r) => return r,
    };
    match conv_store::create_conversation(&registry, &ctx, body.title.as_deref()).await {
        Ok(conversation) => (
            StatusCode::CREATED,
            Json(serde_json::json!({
                "conversation": conversation,
            })),
        )
            .into_response(),
        Err(e) => copilot_store_error(e),
    }
}

#[derive(Debug, Deserialize)]
struct PageParams {
    #[serde(default)]
    limit: Option<i64>,
    #[serde(default)]
    before_updated_at: Option<String>,
    #[serde(default)]
    before_id: Option<Uuid>,
}

async fn conversations_list(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<PageParams>,
) -> Response {
    let (ctx, _) = match run_scope(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    let registry = match conv_registry(&state) {
        Ok(r) => r,
        Err(r) => return r,
    };
    let before = match (params.before_updated_at, params.before_id) {
        (Some(ts), Some(id)) => match chrono::DateTime::parse_from_rfc3339(&ts) {
            Ok(t) => Some((t.with_timezone(&chrono::Utc), id)),
            Err(_) => {
                return error_with_field(
                    StatusCode::BAD_REQUEST,
                    status_code_label(StatusCode::BAD_REQUEST),
                    "must be RFC3339",
                    Some("before_updated_at".into()),
                )
            }
        },
        _ => None,
    };
    match conv_store::list_conversations(&registry, &ctx, params.limit.unwrap_or(50), before).await
    {
        Ok(conversations) => {
            let next_cursor = conversations.last().map(|c| {
                serde_json::json!({
                    "updated_at": c.updated_at.to_rfc3339(),
                    "id": c.id,
                })
            });
            Json(serde_json::json!({
                "conversations": conversations,
                "next_cursor": next_cursor,
            }))
            .into_response()
        }
        Err(e) => copilot_store_error(e),
    }
}

async fn conversations_get(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Response {
    let (ctx, _) = match run_scope(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    let registry = match conv_registry(&state) {
        Ok(r) => r,
        Err(r) => return r,
    };
    match conv_store::get_conversation(&registry, &ctx, id).await {
        Ok(conversation) => match conv_store::list_messages(&registry, &ctx, id, 50).await {
            Ok(mut messages) => {
                messages.reverse(); // oldest → newest for clients
                Json(serde_json::json!({
                    "conversation": conversation,
                    "messages": messages,
                }))
                .into_response()
            }
            Err(e) => copilot_store_error(e),
        },
        Err(e) => copilot_store_error(e),
    }
}

async fn conversations_start_run(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    ContractJson(body): ContractJson<StartRunRequest>,
) -> Response {
    let (ctx, engine) = match run_write_scope(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    match engine.start_run(&ctx, id, body).await {
        Ok(run) => (StatusCode::ACCEPTED, Json(serde_json::json!({"run": run}))).into_response(),
        Err(StartError::Invalid(m)) => error_with_field(
            StatusCode::BAD_REQUEST,
            status_code_label(StatusCode::BAD_REQUEST),
            m,
            Some("message".into()),
        ),
        Err(StartError::Store(e)) => copilot_store_error(e),
    }
}

async fn runs_get(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Response {
    let (ctx, _) = match run_scope(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    let registry = match conv_registry(&state) {
        Ok(r) => r,
        Err(r) => return r,
    };
    match conv_store::get_run(&registry, &ctx, id).await {
        Ok(run) => Json(serde_json::json!({"run": run})).into_response(),
        Err(e) => copilot_store_error(e),
    }
}

async fn runs_cancel(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Response {
    // Cancel goes through the engine: the store commits status + staled
    // proposals + the terminal `run.cancelled` event in one tx, and the
    // engine publishes it to live SSE subscribers (a queued or
    // approval-parked run has no worker to emit it).
    let (ctx, engine) = match run_write_scope(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    match engine.cancel_run_detail(&ctx, id).await {
        Ok(crate::copilot::conversations::store::CancelOutcome::Cancelled(run, _)) => {
            Json(serde_json::json!({"run": run})).into_response()
        }
        Ok(crate::copilot::conversations::store::CancelOutcome::WriteInProgress(run, _)) => (
            StatusCode::CONFLICT,
            Json(serde_json::json!({
                "error": "write_in_progress",
                "run": run,
                "detail": "an approved write is dispatching — cancellation was recorded and will be honored when the effect settles",
            })),
        )
            .into_response(),
        Ok(crate::copilot::conversations::store::CancelOutcome::NotFound) => {
            error(StatusCode::CONFLICT, "run is already terminal")
        }
        Err(e) => copilot_store_error(e),
    }
}

#[derive(Debug, Deserialize)]
struct EventsParams {
    #[serde(default)]
    after_sequence: Option<i64>,
    #[serde(default)]
    limit: Option<i64>,
    /// `sse` upgrades the response to a Server-Sent-Events stream.
    #[serde(default)]
    stream: Option<String>,
}

/// `GET /api/v1/copilot/runs/{id}/events`
///
/// Default: one bounded JSON page `{events, next_sequence}` — poll-capable.
/// `?stream=sse` (or `Accept: text/event-stream`): subscribe to the live
/// fanout FIRST, then replay events strictly after
/// `Last-Event-ID`/`after_sequence` from durable SQL in pages (no gap
/// between the replay query and the subscription; no truncation at the page
/// size). Broadcast lag/close resyncs from SQL rather than ending the
/// stream, and the stream ends after a terminal event has been emitted.
async fn runs_events(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Query(params): Query<EventsParams>,
) -> Response {
    let (ctx, engine) = match run_scope(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    let registry = match conv_registry(&state) {
        Ok(r) => r,
        Err(r) => return r,
    };
    // Unknown (or cross-owner) run: 404 before any upgrade — no empty stream.
    if let Err(e) = conv_store::get_run(&registry, &ctx, id).await {
        return copilot_store_error(e);
    }
    // Lazy expiry sweep — a client (re)subscribing to a parked run is the
    // natural moment to retire proposals past their TTL.
    engine.sweep_expired_once(&ctx);
    // Last-Event-ID wins over the query param (SSE reconnect contract).
    let after = headers
        .get("last-event-id")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<i64>().ok())
        .or(params.after_sequence)
        .unwrap_or(0);
    let wants_sse = params.stream.as_deref() == Some("sse")
        || headers
            .get(axum::http::header::ACCEPT)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|a| a.contains("text/event-stream"));
    if wants_sse {
        use axum::response::sse::{Event, KeepAlive, Sse};
        use std::convert::Infallible;

        const PAGE: i64 = 500;
        // Subscribe BEFORE the first replay read: events committed while the
        // first page is in flight land in this receiver instead of falling
        // between the two.
        let fanout = engine.fanout();
        let rx = fanout.subscribe(id);
        let registry2 = registry.clone();
        let ctx2 = ctx.clone();
        let stream =
            futures::stream::unfold((rx, after, false), move |(mut rx, mut last, mut done)| {
                let registry = registry2.clone();
                let ctx = ctx2.clone();
                let fanout = fanout.clone();
                async move {
                    if done {
                        return None;
                    }
                    // Drain durable backlog strictly after `last` in pages —
                    // an event received while paging is held by `rx` and
                    // deduped on sequence below.
                    loop {
                        match conv_store::events_after(&registry, &ctx, id, last, PAGE).await {
                            Ok(events) => {
                                let mut batch = Vec::with_capacity(events.len());
                                for e in events {
                                    last = e.sequence;
                                    if crate::copilot::conversations::types::event::is_terminal(
                                        &e.event_type,
                                    ) {
                                        done = true;
                                    }
                                    batch.push(Ok::<_, Infallible>(
                                        Event::default()
                                            .id(e.sequence.to_string())
                                            .event(e.event_type)
                                            .data(e.data.to_string()),
                                    ));
                                }
                                if !batch.is_empty() {
                                    // done ⇒ terminal event already in this
                                    // batch; the next tick returns None.
                                    return Some((
                                        futures::stream::iter(batch).boxed(),
                                        (rx, last, done),
                                    ));
                                }
                                // Backlog drained — a run that is already
                                // terminal with nothing left to replay has
                                // nothing more to emit: close the stream
                                // instead of hanging on the fanout (covers
                                // reconnects whose cursor already sits at
                                // the terminal event).
                                match conv_store::get_run(&registry, &ctx, id).await {
                                    Ok(run)
                                        if run.status.is_terminal()
                                            && run.last_sequence <= last =>
                                    {
                                        return None;
                                    }
                                    Ok(_) => {}
                                    Err(_) => return None,
                                }
                                // Otherwise wait on the live fanout — but
                                // bounded: the fanout is process-local, so
                                // events committed by ANOTHER instance (or
                                // terminal transitions with no worker) only
                                // surface through SQL. A poll timeout loops
                                // back to `events_after`, which makes the
                                // database the authoritative wake-up path
                                // and re-runs the terminal check above.
                                match tokio::time::timeout(
                                    std::time::Duration::from_secs(2),
                                    rx.recv(),
                                )
                                .await
                                {
                                    Ok(Ok(e)) if e.sequence == last + 1 => {
                                        last = e.sequence;
                                        if crate::copilot::conversations::types::event::is_terminal(
                                            &e.event_type,
                                        ) {
                                            done = true;
                                        }
                                        return Some((
                                            futures::stream::iter([Ok::<_, Infallible>(
                                                Event::default()
                                                    .id(e.sequence.to_string())
                                                    .event(e.event_type)
                                                    .data(e.data.to_string()),
                                            )])
                                            .boxed(),
                                            (rx, last, done),
                                        ));
                                    }
                                    // A live event BEYOND last+1 means an
                                    // earlier sequence committed but its
                                    // broadcast hasn't arrived — don't
                                    // advance the cursor past the gap; the
                                    // event is already durable, so the next
                                    // SQL read returns it in order.
                                    Ok(Ok(e)) if e.sequence > last => continue,
                                    Ok(Ok(_)) => continue, // dedupe: already replayed
                                    // Channel closed/lagged → resync via
                                    // the SQL read on the next tick.
                                    Ok(Err(_)) => {
                                        rx = fanout.clone().subscribe(id);
                                        continue;
                                    }
                                    // Poll timeout → re-read durable SQL
                                    // (cross-process commits + terminal
                                    // detection) before waiting again.
                                    Err(_) => continue,
                                }
                            }
                            Err(_) => return None, // transient store error ends the stream
                        }
                    }
                }
            })
            .flatten();
        return Sse::new(stream)
            .keep_alive(
                KeepAlive::new()
                    .interval(std::time::Duration::from_secs(15))
                    .text("ping"),
            )
            .into_response();
    }
    match conv_store::events_after(&registry, &ctx, id, after, params.limit.unwrap_or(500)).await {
        Ok(events) => {
            let next = events.last().map(|e| e.sequence).unwrap_or(after);
            Json(serde_json::json!({
                "events": events,
                "next_sequence": next,
            }))
            .into_response()
        }
        Err(e) => copilot_store_error(e),
    }
}

async fn proposals_resolve(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    approve: bool,
) -> Response {
    let (ctx, engine) = match run_write_scope(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    match engine.resolve_proposal(&ctx, id, approve).await {
        Ok(outcome) => Json(serde_json::json!({"run_id": outcome.run_id})).into_response(),
        Err(ResolveError::Stale) => {
            error(StatusCode::CONFLICT, "proposal already resolved or expired")
        }
        Err(ResolveError::Denied(scope)) => error(
            StatusCode::FORBIDDEN,
            format!("missing required scope {scope}"),
        ),
        Err(ResolveError::Unknown(tool)) => {
            error(StatusCode::BAD_REQUEST, format!("unknown tool {tool}"))
        }
        Err(ResolveError::Store(e)) => copilot_store_error(e),
        Err(ResolveError::Run(e)) => error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn proposals_approve(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Response {
    proposals_resolve_inner(state, headers, id, true).await
}

async fn proposals_reject(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Response {
    proposals_resolve_inner(state, headers, id, false).await
}

async fn proposals_resolve_inner(
    state: AppState,
    headers: HeaderMap,
    id: Uuid,
    approve: bool,
) -> Response {
    proposals_resolve(State(state), headers, Path(id), approve).await
}

/// `GET /api/v1/copilot/models` — the configured model catalog with
/// capabilities. "auto" is the server-resolved default (never a label only).
async fn copilot_models(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let (_ctx, _) = match run_scope(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    let configured = copilot::lm::load_lm_settings().ok();
    let mut models = Vec::new();
    if let Some(settings) = &configured {
        match settings.provider.as_str() {
            copilot::lm::PROVIDER_MOCK => models.push(serde_json::json!({
                "provider_id": "mock", "model_id": "openai:gpt-4o-mini",
                "tools": true, "structured_output": true, "vision": false,
                "available": true, "auto_default": true,
            })),
            copilot::lm::PROVIDER_AZURE_OPENAI => {
                let deployment = settings
                    .param(copilot::lm::AZURE_OPENAI_DEPLOYMENT_ENV)
                    .unwrap_or("deployment");
                models.push(serde_json::json!({
                    "provider_id": "azure_openai", "model_id": deployment,
                    "tools": true, "structured_output": true, "vision": false,
                    "available": true, "auto_default": true,
                }));
            }
            copilot::lm::PROVIDER_HOSTED => {
                let model = settings
                    .param(copilot::lm::HOSTED_MODEL)
                    .unwrap_or("ledgermind-copilot");
                models.push(serde_json::json!({
                    "provider_id": "hosted", "model_id": model,
                    "tools": true, "structured_output": true, "vision": false,
                    "available": true, "auto_default": true,
                }));
            }
            _ => {}
        }
    }
    Json(serde_json::json!({
        "models": models,
        "auto": models.first().cloned().unwrap_or(serde_json::Value::Null),
    }))
    .into_response()
}

/// `GET /api/v1/copilot/capabilities` — the truth table for what the agent
/// can do for this acting context (domains + scope-filtered tools).
async fn copilot_capabilities(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let (ctx, _) = match run_scope(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    let registry = match registry(&state) {
        Ok(reg) => reg,
        Err(r) => return r,
    };
    Json(serde_json::json!(
        copilot::capabilities::report_scoped(registry, &ctx).await
    ))
    .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    // Validates: Requirements 7.1
    fn bearer_token_parses_only_bearer_scheme() {
        let mut h = HeaderMap::new();
        assert_eq!(bearer_token(&h), None);
        h.insert(
            axum::http::header::AUTHORIZATION,
            "Bearer abc.def".parse().unwrap(),
        );
        assert_eq!(bearer_token(&h).as_deref(), Some("abc.def"));
        h.insert(
            axum::http::header::AUTHORIZATION,
            "Basic abc".parse().unwrap(),
        );
        assert_eq!(bearer_token(&h), None);
        h.insert(
            axum::http::header::AUTHORIZATION,
            "Bearer   ".parse().unwrap(),
        );
        assert_eq!(bearer_token(&h), None);
    }

    // Property: scope guard grants iff the context carries the scope —
    // arbitrary scope sets, no partial matches.
    // Validates: Requirements 5.2, 7.1
    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(128))]

        #[test]
        fn scope_guard_grants_iff_scope_present(
            scopes in proptest::collection::vec(
                proptest::string::string_regex("[a-z:]{1,16}").unwrap(), 0..6),
            needle in proptest::string::string_regex("[a-z:]{1,16}").unwrap(),
        ) {
            let ctx = TenantContext {
                user_id: "u".into(),
                tenant_id: "t".into(),
                schema_name: "s".into(),
                scopes: scopes.clone(),
            };
            let granted = require_scope(&ctx, &needle).is_ok();
            prop_assert_eq!(granted, scopes.iter().any(|s| s == &needle));
        }
    }
}
