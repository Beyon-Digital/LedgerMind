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
    routing::{get, post},
    Json, Router,
};
use futures::StreamExt;
use serde::Deserialize;

use crate::auth::{self, TenantContext};
use crate::copilot::{
    self,
    tools::{self, ToolError},
};
use crate::errors::AuthError;
use crate::media::{self, MediaError};
use crate::AppState;
use uuid::Uuid;

mod devices;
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
            auth::resolve_external_tenant_context_named(
                verifier,
                registry,
                &token,
                requested_tenant,
            )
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
// Copilot engine delegates (advisory surface). Reads mirror the GraphQL
// guards' empty scope set (tenant membership only); mutating delegates are
// stricter than GraphQL by design — they require the `copilot:write` scope
// (see `copilot_write_scope`). Ledger effects additionally pass the
// command gate's own scope checks before any commit.
// ---------------------------------------------------------------------------

/// A model call that was not made, or whose answer was withheld: 403 when it is
/// about the person or what they asked, 503 when it is about the service.
fn ai_refused(refusal: crate::ai_records::Refusal) -> Response {
    use crate::ai_records::Refusal;
    let status = match refusal {
        Refusal::PersonBlocked | Refusal::ContentBlocked => StatusCode::FORBIDDEN,
        Refusal::NotRecorded | Refusal::NotChecked => StatusCode::SERVICE_UNAVAILABLE,
    };
    error_with_field(status, refusal.code(), refusal.message(), None)
}

fn copilot_failure(e: copilot::CopilotFailure) -> Response {
    use copilot::CopilotFailure;
    match e {
        CopilotFailure::Validation(m) => error(StatusCode::BAD_REQUEST, m),
        CopilotFailure::AuditUnavailable(m) => {
            error(StatusCode::SERVICE_UNAVAILABLE, m.to_string())
        }
        CopilotFailure::Store(s) => copilot_store_error(s),
        CopilotFailure::InsufficientCredits => error_with_field(
            StatusCode::PAYMENT_REQUIRED,
            "INSUFFICIENT_CREDITS",
            copilot::metering::INSUFFICIENT_MESSAGE,
            None,
        ),
        CopilotFailure::Refused(refusal) => ai_refused(refusal),
        refused @ CopilotFailure::SuggestionNotPending(_) => error_with_field(
            StatusCode::CONFLICT,
            "SUGGESTION_NOT_PENDING",
            refused.to_string(),
            None,
        ),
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

/// `POST /api/v1/media/{id}/extract` — text extraction over stored PDF/image bytes.
/// Served from the content-checksum-keyed sidecar cache when present; the
/// `ocr` feature enables image recognition (503 `OCR_MODELS_UNAVAILABLE`
/// with a remediation hint when the models aren't on disk).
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
        Err(crate::ocr::OcrError::Invalid(m)) => error_with_field(
            StatusCode::UNPROCESSABLE_ENTITY,
            "DOCUMENT_INVALID",
            m,
            None,
        ),
        Err(crate::ocr::OcrError::Encrypted) => error_with_field(
            StatusCode::UNPROCESSABLE_ENTITY,
            "DOCUMENT_ENCRYPTED",
            "Upload an unlocked PDF copy",
            None,
        ),
        Err(crate::ocr::OcrError::Limit(m)) => error_with_field(
            StatusCode::PAYLOAD_TOO_LARGE,
            "DOCUMENT_LIMIT_EXCEEDED",
            m,
            None,
        ),
        Err(crate::ocr::OcrError::Timeout(m)) => error_with_field(
            StatusCode::UNPROCESSABLE_ENTITY,
            "DOCUMENT_TIMEOUT",
            m,
            None,
        ),
        Err(crate::ocr::OcrError::Busy(m)) => error_with_field(
            StatusCode::SERVICE_UNAVAILABLE,
            "DOCUMENT_PROCESSOR_BUSY",
            m,
            None,
        ),
        Err(crate::ocr::OcrError::Media(e)) => media_error(e),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[cfg(feature = "ocr")]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SuggestDocumentFields {
    allow_cloud: bool,
}

/// Explicitly requested advisory labeling through the existing LM provider.
/// No automatic cloud fallback, accounting write, or generated monetary value.
#[cfg(feature = "ocr")]
async fn suggest_document_fields(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    ContractJson(request): ContractJson<SuggestDocumentFields>,
) -> Response {
    let ctx = match tenant_context(&state, &headers).await.map_err(auth_error) {
        Ok(c) => c,
        Err(r) => return r,
    };
    for scope in ["media:read", "copilot:write"] {
        if let Err(r) = require_scope(&ctx, scope) {
            return r;
        }
    }
    if !request.allow_cloud {
        return error_with_field(StatusCode::BAD_REQUEST, "CLOUD_EXTRACTION_NOT_REQUESTED", "Choose cloud field suggestions explicitly before sending document text to your configured AI provider.", None);
    }
    if !crate::copilot::lm::lm_bound() {
        return error_with_field(StatusCode::SERVICE_UNAVAILABLE, "CLOUD_EXTRACTION_UNAVAILABLE", "Connect the configured cloud AI provider in Settings to suggest document fields. Local text extraction remains available.", None);
    }
    let registry = match registry(&state) {
        Ok(r) => r,
        Err(r) => return r,
    };
    // The call is billed in AI credits: refuse before any text is sent when the
    // caller is out of them.
    let who = copilot::metering::Who::from_ctx(&ctx);
    if copilot::metering::preflight_global(registry, &who)
        .await
        .is_err()
    {
        return error_with_field(
            StatusCode::PAYMENT_REQUIRED,
            "INSUFFICIENT_CREDITS",
            copilot::metering::INSUFFICIENT_MESSAGE,
            None,
        );
    }
    let backend = match media_backend(&state) {
        Ok(b) => b,
        Err(r) => return r,
    };
    let data_dir = state.local.as_ref().map(|local| local.data_dir.clone());
    let extraction =
        match crate::ocr::extract_media_text(registry, &ctx, backend, &id, data_dir.as_deref())
            .await
        {
            Ok(extraction) => extraction,
            Err(crate::ocr::OcrError::Media(e)) => return media_error(e),
            Err(e) => {
                return error_with_field(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "DOCUMENT_EXTRACTION_REQUIRED",
                    e.to_string(),
                    None,
                )
            }
        };
    if extraction.text.trim().is_empty() || extraction.text.len() > 100_000 {
        return error_with_field(StatusCode::UNPROCESSABLE_ENTITY, "DOCUMENT_TEXT_LIMIT", "Field suggestions support documents with 1–100,000 bytes of text. Split this document or review it locally.", None);
    }
    let invocation = Uuid::new_v4().simple().to_string();
    let audit = |kind: &str| crate::copilot::models::AIActionAuditRecord {
        id: None,
        tenant_id: None,
        user_id: None,
        capability: "DOCUMENT_FIELD_SUGGESTIONS".into(),
        action_kind: kind.into(),
        operation_ref: Some(extraction.object.id.clone()),
        lm_invocation_ref: Some(invocation.clone()),
        created_at: None,
    };
    // Fail closed before any document text is transmitted.
    if crate::copilot::store::append_audit(registry, &ctx, audit("REQUESTED"))
        .await
        .is_err()
    {
        return error_with_field(
            StatusCode::SERVICE_UNAVAILABLE,
            "AUDIT_UNAVAILABLE",
            "Could not record the request. No cloud field extraction was started.",
            None,
        );
    }
    let caller = crate::ai_records::Caller::from_ctx(&ctx, copilot::metering::PURPOSE_DOCUMENT);
    let suggested = crate::ai_records::attributed_opt(
        caller.clone(),
        crate::ocr::suggestions::suggest(&extraction.text),
    )
    .await;
    if let (Err(_), Some(refusal)) = (
        &suggested,
        caller.as_ref().and_then(|caller| caller.refused()),
    ) {
        return ai_refused(refusal);
    }
    let fields = match suggested {
        Ok((fields, usage)) => {
            copilot::metering::meter_call(
                registry,
                &who,
                copilot::metering::PURPOSE_DOCUMENT,
                Uuid::new_v4(),
                &usage,
            )
            .await;
            fields
        }
        Err(crate::ocr::suggestions::SuggestionError::Unavailable) => return error_with_field(StatusCode::SERVICE_UNAVAILABLE, "CLOUD_EXTRACTION_UNAVAILABLE", "The configured AI provider is disconnected. Local text extraction remains available.", None),
        Err(_) => return error_with_field(StatusCode::BAD_GATEWAY, "UNVERIFIED_FIELD_SUGGESTIONS", "The AI provider did not return verifiable source fields. Review the document locally or retry.", None),
    };
    if crate::copilot::store::append_audit(registry, &ctx, audit("PRODUCED"))
        .await
        .is_err()
    {
        return error_with_field(
            StatusCode::SERVICE_UNAVAILABLE,
            "AUDIT_UNAVAILABLE",
            "Could not record the result. No field suggestions were returned.",
            None,
        );
    }
    Json(serde_json::json!({"suggestions":{
        "media_id":extraction.object.id,"checksum_sha256":extraction.object.checksum_sha256,
        "engine":"configured-lm-source-spans-v1","source_engine":extraction.engine,
        "reviewed":false,"fields":fields,
    }}))
    .into_response()
}

// ---------------------------------------------------------------------------
// Router
// ---------------------------------------------------------------------------

/// The `/api/v1` sub-router — merged into `app_router_with` (additive; the
/// GraphQL contract is untouched). `media_max_bytes` is the cap validated at
/// startup — it bounds the raw-upload body limit so the router and the media
/// service enforce the same configured value.
pub fn api_router(media_max_bytes: u64) -> Router<AppState> {
    Router::new()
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
        .route("/api/v1/copilot/trigger-runs", get(trigger_runs_list))
        .route("/api/v1/copilot/runs/{id}", get(runs_get))
        .route("/api/v1/copilot/runs/{id}/events", get(runs_events))
        .route("/api/v1/copilot/runs/{id}/cancel", post(runs_cancel))
        .route("/api/v1/copilot/runs/{id}/retry", post(runs_retry))
        .route(
            "/api/v1/copilot/messages/{id}/feedback",
            axum::routing::put(message_feedback_put).delete(message_feedback_delete),
        )
        .route(
            "/api/v1/copilot/proposals/{id}/approve",
            post(proposals_approve),
        )
        .route(
            "/api/v1/copilot/proposals/{id}/reject",
            post(proposals_reject),
        )
        .merge(devices::router())
        .route("/api/v1/copilot/models", get(copilot_models))
        .route("/api/v1/copilot/credits", get(copilot_credits))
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
        .route("/api/v1/media/{id}/download", get(download_media))
        .route("/api/v1/media/{id}/extract", post(extract_media_text))
        .merge(document_suggestion_routes())
        .route(
            "/api/v1/media/extraction-capabilities",
            get(extraction_capabilities),
        )
}

#[cfg(feature = "ocr")]
fn document_suggestion_routes() -> Router<AppState> {
    Router::new().route(
        "/api/v1/media/{id}/suggest-fields",
        post(suggest_document_fields),
    )
}

#[cfg(not(feature = "ocr"))]
fn document_suggestion_routes() -> Router<AppState> {
    Router::new()
}

/// Authenticated discovery works in every build, including runtimes without OCR.
async fn extraction_capabilities(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let ctx = match tenant_context(&state, &headers).await.map_err(auth_error) {
        Ok(ctx) => ctx,
        Err(response) => return response,
    };
    if let Err(response) = require_scope(&ctx, "media:read") {
        return response;
    }
    Json(serde_json::json!({
        "available": true,
        "pdf_text": true,
        "image_ocr": crate::ocr::available(),
        "pdf_ocr": crate::ocr::available(),
        "ai_suggestions": crate::copilot::lm::lm_bound(),
        "limits": { "max_bytes": crate::ocr::MAX_DOCUMENT_BYTES, "max_pages": crate::ocr::MAX_DOCUMENT_PAGES, "max_image_pixels": crate::ocr::MAX_IMAGE_PIXELS },
    })).into_response()
}

// ---------------------------------------------------------------------------
// Durable Copilot conversations + runs (Task 7A)
//
// Same perimeter posture as the tool delegates: tenant-scoped reads stay
// membership-gated; mutating endpoints require `copilot:write`. Every
// handler delegates identity to `tenant_context` — no client field is
// ever authoritative.
// ---------------------------------------------------------------------------

use crate::copilot::conversations::feedback::{clean_comment, FeedbackRating};
use crate::copilot::conversations::runner::{
    ResolveError, RunnerEngine, StartError, StartRunRequest,
};
use crate::copilot::conversations::store as conv_store;
use crate::copilot::conversations::types::{ProposalStatus, RunStatus, TriggerRunFilter};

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

                // What each write proposal was and how it ended, so the chat
                // keeps showing them after they are decided.
                let proposals =
                    match conv_store::list_proposals_for_conversation(&registry, &ctx, id).await {
                        Ok(proposals) => proposals,
                        Err(e) => return copilot_store_error(e),
                    };
                // The caller's own ratings of these answers, keyed by message id.
                let feedback: serde_json::Map<String, serde_json::Value> =
                    match conv_store::list_feedback_for_conversation(&registry, &ctx, id).await {
                        Ok(rows) => rows
                            .into_iter()
                            .map(|f| {
                                (
                                    f.message_id.to_string(),
                                    serde_json::json!({
                                        "rating": f.rating.as_str(),
                                        "comment": f.comment,
                                    }),
                                )
                            })
                            .collect(),
                        Err(e) => return copilot_store_error(e),
                    };
                Json(serde_json::json!({
                    "conversation": conversation,
                    "messages": messages,
                    "proposals": proposals,
                    "feedback": feedback,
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
    let started = match devices::binding_from(&state, &headers, &ctx).await {
        Ok(Some(device)) => engine.start_device_run(&ctx, id, body, device).await,
        Ok(None) => engine.start_run(&ctx, id, body).await,
        Err(r) => return r,
    };
    match started {
        Ok(run) => (StatusCode::ACCEPTED, Json(serde_json::json!({"run": run}))).into_response(),
        Err(e) => start_error_response(e),
    }
}

/// A refused start (a new question or a retry), as the client sees it.
fn start_error_response(e: StartError) -> Response {
    match e {
        StartError::Invalid(m) => error_with_field(
            StatusCode::BAD_REQUEST,
            status_code_label(StatusCode::BAD_REQUEST),
            m,
            Some("message".into()),
        ),
        StartError::Conflict(m) => error(StatusCode::CONFLICT, m),
        StartError::InsufficientCredits => error_with_field(
            StatusCode::PAYMENT_REQUIRED,
            "INSUFFICIENT_CREDITS",
            copilot::metering::INSUFFICIENT_MESSAGE,
            None,
        ),
        StartError::ModelNotOffered { code, message } => error_with_field(
            StatusCode::BAD_REQUEST,
            code,
            message,
            Some("model_id".into()),
        ),
        StartError::Store(e) => copilot_store_error(e),
    }
}

/// Optional body of `POST /runs/{id}/retry`.
#[derive(Debug, Default, Deserialize)]
struct RetryBody {
    #[serde(default)]
    idempotency_key: Option<String>,
}

/// The longest idempotency key a run row holds (`ai_runs.idempotency_key`).
const MAX_IDEMPOTENCY_KEY_CHARS: usize = 255;

/// The largest body a retry reads: room for the longest key, however escaped.
const MAX_RETRY_BODY_BYTES: usize = 16 * 1024;

/// `POST /api/v1/copilot/runs/{id}/retry` — regenerate the answer to the
/// question run `{id}` answered. Same response as starting a run (`202 {"run"}`);
/// the new run answers the same user message (none is inserted) with the same
/// mode, profile, model and budgets. `409` when the run is still going or is not
/// the conversation's latest run; `404` for a run the caller does not own. A
/// repeat with the same `idempotency_key` returns the same run. Requires
/// `copilot:write`, like starting a run.
async fn runs_retry(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    ContractBytes(bytes): ContractBytes,
) -> Response {
    let (ctx, engine) = match run_write_scope(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    // No body at all is the common case; a body, when present, is JSON.
    let body: RetryBody = if bytes.iter().all(|b| b.is_ascii_whitespace()) {
        RetryBody::default()
    } else {
        match v2::wire::json_body(&bytes, MAX_RETRY_BODY_BYTES) {
            Ok(body) => body,
            Err(v2::wire::BodyFault::TooLarge) => {
                return error(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    format!("must be at most {MAX_RETRY_BODY_BYTES} bytes"),
                )
            }
            Err(v2::wire::BodyFault::Unreadable(reason)) => {
                return error(
                    StatusCode::BAD_REQUEST,
                    format!("invalid request body: {reason}"),
                )
            }
        }
    };
    let key = body
        .idempotency_key
        .map(|k| k.trim().to_string())
        .filter(|k| !k.is_empty());
    if key
        .as_deref()
        .is_some_and(|k| k.chars().count() > MAX_IDEMPOTENCY_KEY_CHARS)
    {
        return error_with_field(
            StatusCode::BAD_REQUEST,
            status_code_label(StatusCode::BAD_REQUEST),
            format!("must be at most {MAX_IDEMPOTENCY_KEY_CHARS} characters"),
            Some("idempotency_key".into()),
        );
    }
    let device = match devices::binding_from(&state, &headers, &ctx).await {
        Ok(device) => device,
        Err(r) => return r,
    };
    match engine.start_retry_on_device(&ctx, id, key, device).await {
        Ok(run) => (StatusCode::ACCEPTED, Json(serde_json::json!({"run": run}))).into_response(),
        Err(e) => start_error_response(e),
    }
}

#[derive(Debug, Deserialize)]
struct FeedbackBody {
    /// `up` or `down`.
    rating: String,
    #[serde(default)]
    comment: Option<String>,
}

/// `PUT /api/v1/copilot/messages/{id}/feedback` — rate one assistant answer
/// (`{"rating":"up"|"down","comment"?}`), replacing the caller's earlier rating.
/// Records only the caller's own opinion of their own conversation, so it is
/// gated like reading a conversation (workspace membership), not by
/// `copilot:write`. `404` for anything that is not an assistant answer of one of
/// the caller's conversations; `400` for a bad rating or comment.
async fn message_feedback_put(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(message_id): Path<Uuid>,
    ContractJson(body): ContractJson<FeedbackBody>,
) -> Response {
    let ctx = match tenant_context(&state, &headers).await.map_err(auth_error) {
        Ok(ctx) => ctx,
        Err(r) => return r,
    };
    let registry = match conv_registry(&state) {
        Ok(r) => r,
        Err(r) => return r,
    };
    let Some(rating) = FeedbackRating::parse(&body.rating) else {
        return error_with_field(
            StatusCode::BAD_REQUEST,
            status_code_label(StatusCode::BAD_REQUEST),
            "must be \"up\" or \"down\"",
            Some("rating".into()),
        );
    };
    let comment = match clean_comment(body.comment.as_deref()) {
        Ok(comment) => comment,
        Err(message) => {
            return error_with_field(
                StatusCode::BAD_REQUEST,
                status_code_label(StatusCode::BAD_REQUEST),
                message,
                Some("comment".into()),
            )
        }
    };
    match conv_store::put_feedback(&registry, &ctx, message_id, rating, comment).await {
        Ok(feedback) => Json(feedback).into_response(),
        Err(e) => copilot_store_error(e),
    }
}

/// `DELETE /api/v1/copilot/messages/{id}/feedback` — clear the caller's rating
/// of an answer. Same gate and `404` rule as the `PUT`; clearing an answer that
/// has no rating is fine.
async fn message_feedback_delete(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(message_id): Path<Uuid>,
) -> Response {
    let ctx = match tenant_context(&state, &headers).await.map_err(auth_error) {
        Ok(ctx) => ctx,
        Err(r) => return r,
    };
    let registry = match conv_registry(&state) {
        Ok(r) => r,
        Err(r) => return r,
    };
    match conv_store::delete_feedback(&registry, &ctx, message_id).await {
        Ok(()) => Json(serde_json::json!({
            "message_id": message_id,
            "rating": null,
            "comment": null,
        }))
        .into_response(),
        Err(e) => copilot_store_error(e),
    }
}

#[derive(Debug, Deserialize)]
struct TriggerRunsParams {
    /// `awaiting_approval`, `failed` or `completed`.
    #[serde(default)]
    status: Option<String>,
    /// Only runs whose newest proposal is in this status (for example
    /// `expired`: a draft nobody reviewed in time).
    #[serde(default)]
    proposal_status: Option<String>,
    /// RFC 3339; only runs that last changed at or after it.
    #[serde(default)]
    since: Option<String>,
    #[serde(default)]
    limit: Option<i64>,
}

/// The listing's filters, validated: a bad value names the field and says why.
fn trigger_run_filter(
    params: &TriggerRunsParams,
) -> Result<TriggerRunFilter, (&'static str, &'static str)> {
    let status = match params.status.as_deref().map(RunStatus::parse) {
        None => None,
        Some(Some(
            s @ (RunStatus::AwaitingApproval | RunStatus::Failed | RunStatus::Completed),
        )) => Some(s),
        Some(_) => return Err(("must be awaiting_approval, failed or completed", "status")),
    };
    let proposal_status = match params.proposal_status.as_deref().map(ProposalStatus::parse) {
        None => None,
        Some(Some(s)) => Some(s),
        Some(None) => return Err(("not a proposal status", "proposal_status")),
    };
    let since = match params
        .since
        .as_deref()
        .map(chrono::DateTime::parse_from_rfc3339)
    {
        None => None,
        Some(Ok(t)) => Some(t.with_timezone(&chrono::Utc)),
        Some(Err(_)) => return Err(("must be RFC3339", "since")),
    };
    Ok(TriggerRunFilter {
        status,
        proposal_status,
        since,
    })
}

/// `GET /api/v1/copilot/trigger-runs` — the caller's own automatic runs (the
/// ones a trigger started and acts for them), newest first, for the Tasks
/// list. Owner-scoped like every conversation read; chat runs are never listed.
async fn trigger_runs_list(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<TriggerRunsParams>,
) -> Response {
    let (ctx, _) = match run_scope(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    let registry = match conv_registry(&state) {
        Ok(r) => r,
        Err(r) => return r,
    };
    let filter = match trigger_run_filter(&params) {
        Ok(f) => f,
        Err((message, field)) => {
            return error_with_field(
                StatusCode::BAD_REQUEST,
                status_code_label(StatusCode::BAD_REQUEST),
                message,
                Some(field.into()),
            )
        }
    };
    match conv_store::list_trigger_runs(&registry, &ctx, filter, params.limit.unwrap_or(50)).await {
        Ok(trigger_runs) => Json(serde_json::json!({"trigger_runs": trigger_runs})).into_response(),
        Err(e) => copilot_store_error(e),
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
        Ok(run) => {
            let run = with_credits(&registry, run).await;
            Json(serde_json::json!({"run": run})).into_response()
        }
        Err(e) => copilot_store_error(e),
    }
}

/// Fill a finished run's `credits_charged` from the global-catalog ledger. It
/// stays `null` while the run is going or not yet billed, and a ledger that
/// cannot answer leaves it `null` rather than failing the read.
async fn with_credits(
    registry: &crate::db::DbRegistry,
    mut run: crate::copilot::conversations::types::Run,
) -> crate::copilot::conversations::types::Run {
    if run.status.is_terminal() {
        match copilot::metering::run_charge(registry, run.id).await {
            Ok(Some(charge)) => {
                run.credits_charged = Some(copilot::metering::format_credits(&charge));
            }
            Ok(None) => {}
            Err(e) => {
                tracing::warn!(
                    run_id = %run.id,
                    error = %e,
                    "metering_error: run charge unavailable"
                )
            }
        }
    }
    run
}

#[derive(Debug, Deserialize)]
struct CreditsParams {
    #[serde(default)]
    limit: Option<i64>,
    #[serde(default)]
    cursor: Option<String>,
}

/// `GET /api/v1/copilot/credits?limit=20&cursor=` — the caller's AI credits:
/// `{balance, unit, enforced, recent[], next_cursor}`. The account is the
/// signed-in person (not the workspace), created with the signup grant on first
/// read. Membership-gated like the other copilot reads.
async fn copilot_credits(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<CreditsParams>,
) -> Response {
    let (ctx, _) = match run_scope(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    let registry = match conv_registry(&state) {
        Ok(r) => r,
        Err(r) => return r,
    };
    let Ok(user_id) = Uuid::parse_str(&ctx.user_id) else {
        return error(StatusCode::INTERNAL_SERVER_ERROR, "user id is not a uuid");
    };
    match copilot::metering::credits_view(
        &registry,
        user_id,
        params.limit,
        params.cursor.as_deref(),
    )
    .await
    {
        Ok(mut body) => {
            // Client work of an accounting firm may be paid by the firm: say so,
            // or a person reads their own balance as what their next run costs.
            let tenant = Uuid::parse_str(&ctx.tenant_id).ok();
            let payer = copilot::metering::payer_for(&registry, user_id, tenant).await;
            body["paid_by"] = match payer {
                Ok(copilot::metering::Payer::Firm(_)) => "firm",
                _ => "person",
            }
            .into();
            Json(body).into_response()
        }
        Err(copilot::metering::MeteringError::Invalid(m)) => error_with_field(
            StatusCode::BAD_REQUEST,
            status_code_label(StatusCode::BAD_REQUEST),
            m,
            Some("cursor".into()),
        ),
        Err(e) => {
            tracing::error!(error = %e, "metering_error: credits could not be read");
            error(StatusCode::INTERNAL_SERVER_ERROR, "credits are unavailable")
        }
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
            let registry = match conv_registry(&state) {
                Ok(r) => r,
                Err(r) => return r,
            };
            let run = with_credits(&registry, run).await;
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
    let settings = copilot::lm::effective_lm_settings().ok();
    let mut models = settings
        .as_ref()
        .map(copilot::lm::advertised_models)
        .unwrap_or_default();
    // What each model costs, so the picker can show relative cost: the
    // model's own price in force, else the provider's credits per 1,000 tokens
    // (null when it has no rates) and its multiplier.
    if let (Some(settings), Some(registry)) = (settings.as_ref(), state.registry.as_ref()) {
        let code = copilot::lm::provider_label(settings);
        let now = chrono::Utc::now();
        let rate = |r: Option<rust_decimal::Decimal>| {
            r.map(|v| serde_json::Value::String(v.normalize().to_string()))
                .unwrap_or(serde_json::Value::Null)
        };
        for model in models.iter_mut() {
            let model_id = model
                .get("model_id")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string);
            let Ok(tariff) =
                copilot::metering::tariff_for(registry, &code, model_id.as_deref(), now).await
            else {
                continue;
            };
            if let Some(object) = model.as_object_mut() {
                object.insert(
                    "input_credits_per_1k".into(),
                    rate(tariff.rates.input_per_1k),
                );
                object.insert(
                    "output_credits_per_1k".into(),
                    rate(tariff.rates.output_per_1k),
                );
                object.insert(
                    "cached_input_credits_per_1k".into(),
                    rate(tariff.cached_input_per_1k),
                );
                object.insert(
                    "credit_multiplier".into(),
                    serde_json::Value::String(tariff.rates.multiplier.normalize().to_string()),
                );
                object.insert(
                    "price_source".into(),
                    serde_json::Value::String(
                        match (tariff.price_id.is_some(), tariff.priced()) {
                            (true, _) => "model",
                            (false, true) => "provider",
                            (false, false) => "none",
                        }
                        .to_string(),
                    ),
                );
            }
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
    fn the_trigger_run_filter_accepts_the_three_review_statuses_and_names_a_bad_field() {
        let params =
            |status: Option<&str>, proposal: Option<&str>, since: Option<&str>| TriggerRunsParams {
                status: status.map(str::to_string),
                proposal_status: proposal.map(str::to_string),
                since: since.map(str::to_string),
                limit: None,
            };
        for ok in ["awaiting_approval", "failed", "completed"] {
            let f = trigger_run_filter(&params(Some(ok), None, None)).unwrap();
            assert_eq!(f.status.map(|s| s.as_str()), Some(ok));
        }
        let f = trigger_run_filter(&params(None, Some("expired"), Some("2026-11-19T00:00:00Z")))
            .unwrap();
        assert_eq!(f.proposal_status, Some(ProposalStatus::Expired));
        assert!(f.since.is_some() && f.status.is_none());
        assert!(trigger_run_filter(&params(None, None, None)).is_ok());
        // A real run status that is not a review state, and a typo, both refuse.
        for bad in ["running", "queued", "cancelled", "nonsense", ""] {
            assert_eq!(
                trigger_run_filter(&params(Some(bad), None, None))
                    .unwrap_err()
                    .1,
                "status"
            );
        }
        assert_eq!(
            trigger_run_filter(&params(None, Some("nope"), None))
                .unwrap_err()
                .1,
            "proposal_status"
        );
        assert_eq!(
            trigger_run_filter(&params(None, None, Some("yesterday")))
                .unwrap_err()
                .1,
            "since"
        );
    }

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
