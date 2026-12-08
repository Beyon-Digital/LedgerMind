//! Device routes (ADR-0016): pairing, and the paired computer's side of
//! client-executed tools and schedules.
//!
//! Every route needs the person's session with `copilot:write`. Routes under
//! `/api/v1/copilot/device` also need the device proof header, so they are
//! reachable only by the program that holds the device token — never by the web
//! app, MCP, REST tool invocation or the model.

use axum::{
    extract::{DefaultBodyLimit, Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, post, put},
    Json, Router,
};
use base64::Engine as _;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::{error, error_with_field, run_write_scope, status_code_label, ContractJson};
use crate::auth::TenantContext;
use crate::copilot::conversations::runner::RunnerEngine;
use crate::copilot::conversations::runner::{DeviceBinding, MAX_CLIENT_IMAGE_BYTES};
use crate::copilot::devices::{self, calls, schedules, Device, DeviceError, DEVICE_HEADER};
use crate::db::DbRegistry;
use crate::AppState;

/// A result with a screenshot, base64-encoded, plus its JSON.
const RESULT_BODY_LIMIT: usize = MAX_CLIENT_IMAGE_BYTES * 4 / 3 + 512 * 1024;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/copilot/devices", get(list).post(pair))
        .route("/api/v1/copilot/devices/{id}", delete(revoke))
        .route("/api/v1/copilot/device", get(me))
        .route("/api/v1/copilot/device/permissions", put(permissions))
        .route("/api/v1/copilot/device/calls", get(open_calls))
        .route("/api/v1/copilot/device/calls/{id}/decision", post(decide))
        .route(
            "/api/v1/copilot/device/calls/{id}/result",
            post(result).layer(DefaultBodyLimit::max(RESULT_BODY_LIMIT)),
        )
        .route("/api/v1/copilot/device/schedules", get(list_schedules))
        .route(
            "/api/v1/copilot/device/schedules/{id}",
            post(set_schedule).delete(delete_schedule),
        )
}

fn failure(e: DeviceError) -> Response {
    let status = match e {
        DeviceError::Invalid(_) => StatusCode::BAD_REQUEST,
        DeviceError::Unauthorized => StatusCode::FORBIDDEN,
        DeviceError::NotFound => StatusCode::NOT_FOUND,
        DeviceError::Conflict(_) => StatusCode::CONFLICT,
        DeviceError::Store(ref detail) => {
            tracing::warn!(%detail, "device request failed");
            return error(StatusCode::INTERNAL_SERVER_ERROR, "device request failed");
        }
    };
    error_with_field(status, status_code_label(status), e.to_string(), None)
}

struct Scope {
    ctx: TenantContext,
    engine: std::sync::Arc<RunnerEngine>,
    registry: std::sync::Arc<DbRegistry>,
}

#[allow(clippy::result_large_err)]
async fn scope(state: &AppState, headers: &HeaderMap) -> Result<Scope, Response> {
    let (ctx, engine) = run_write_scope(state, headers).await?;
    let registry = super::conv_registry(state)?;
    Ok(Scope {
        ctx,
        engine,
        registry,
    })
}

/// The scope plus the device whose proof the request carries.
#[allow(clippy::result_large_err)]
async fn device_scope(state: &AppState, headers: &HeaderMap) -> Result<(Scope, Device), Response> {
    let scope = scope(state, headers).await?;
    let proof = headers
        .get(DEVICE_HEADER)
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| failure(DeviceError::Unauthorized))?;
    let device = devices::authenticate(&scope.registry, &scope.ctx, proof)
        .await
        .map_err(failure)?;
    Ok((scope, device))
}

/// The binding for a run started by this request: `None` without the header,
/// refused outright with a header that does not verify.
#[allow(clippy::result_large_err)]
pub(super) async fn binding_from(
    state: &AppState,
    headers: &HeaderMap,
    ctx: &TenantContext,
) -> Result<Option<DeviceBinding>, Response> {
    let Some(value) = headers.get(DEVICE_HEADER) else {
        return Ok(None);
    };
    let proof = value
        .to_str()
        .map_err(|_| failure(DeviceError::Unauthorized))?;
    let registry = super::conv_registry(state)?;
    let device = devices::authenticate(&registry, ctx, proof)
        .await
        .map_err(failure)?;
    Ok(Some(DeviceBinding {
        device_id: device.id,
        schedule_id: None,
    }))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PairBody {
    name: String,
    platform: String,
}

async fn pair(
    State(state): State<AppState>,
    headers: HeaderMap,
    ContractJson(body): ContractJson<PairBody>,
) -> Response {
    let scope = match scope(&state, &headers).await {
        Ok(s) => s,
        Err(r) => return r,
    };
    match devices::pair(&scope.registry, &scope.ctx, &body.name, &body.platform).await {
        Ok((device, token)) => (
            StatusCode::CREATED,
            Json(json!({"device": device, "token": token})),
        )
            .into_response(),
        Err(e) => failure(e),
    }
}

async fn list(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let scope = match scope(&state, &headers).await {
        Ok(s) => s,
        Err(r) => return r,
    };
    match devices::list(&scope.registry, &scope.ctx).await {
        Ok(devices) => Json(json!({"devices": devices})).into_response(),
        Err(e) => failure(e),
    }
}

async fn revoke(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Response {
    let scope = match scope(&state, &headers).await {
        Ok(s) => s,
        Err(r) => return r,
    };
    match devices::revoke(&scope.registry, &scope.ctx, id).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => failure(e),
    }
}

async fn me(State(state): State<AppState>, headers: HeaderMap) -> Response {
    match device_scope(&state, &headers).await {
        Ok((_, device)) => Json(json!({"device": device})).into_response(),
        Err(r) => r,
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PermissionsBody {
    folders: Vec<String>,
    sites: Vec<String>,
}

async fn permissions(
    State(state): State<AppState>,
    headers: HeaderMap,
    ContractJson(body): ContractJson<PermissionsBody>,
) -> Response {
    let (scope, device) = match device_scope(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    match devices::set_permissions(
        &scope.registry,
        &scope.ctx,
        device.id,
        &body.folders,
        &body.sites,
    )
    .await
    {
        Ok(device) => Json(json!({"device": device})).into_response(),
        Err(e) => failure(e),
    }
}

async fn open_calls(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let (scope, device) = match device_scope(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    if let Err(e) = scope.engine.sweep_client_calls(&scope.ctx).await {
        tracing::warn!(error = %e, "client call sweep failed");
    }
    match calls::open_for_device(&scope.registry, &scope.ctx, device.id).await {
        Ok(calls) => Json(json!({"calls": calls})).into_response(),
        Err(e) => failure(e),
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DecisionBody {
    approve: bool,
    /// What the person was shown.
    #[serde(default)]
    preview: Value,
    /// Digest of the arguments the preview was built from.
    args_digest: String,
    /// With `approve: false`: this computer will not do it, and why. Absent
    /// when the person said no.
    #[serde(default)]
    refusal: Option<String>,
}

async fn decide(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    ContractJson(body): ContractJson<DecisionBody>,
) -> Response {
    let (scope, device) = match device_scope(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    // The decision is bound to the arguments the person saw.
    match calls::get(&scope.registry, &scope.ctx, device.id, id).await {
        Ok(Some(call)) if call.args_digest == body.args_digest => {}
        Ok(Some(_)) => {
            return failure(DeviceError::Conflict(
                "the action changed after it was shown".into(),
            ))
        }
        Ok(None) => return failure(DeviceError::NotFound),
        Err(e) => return failure(e),
    }
    let outcome = match (body.approve, body.refusal) {
        (true, Some(_)) => Err(DeviceError::Invalid(
            "an approval carries no refusal".into(),
        )),
        (false, Some(reason)) => {
            scope
                .engine
                .refuse_client_call(&scope.ctx, &device, id, &reason)
                .await
        }
        (approve, None) => {
            scope
                .engine
                .decide_client_call(&scope.ctx, &device, id, approve, body.preview)
                .await
        }
    };
    match outcome {
        Ok(()) => Json(json!({"approved": body.approve})).into_response(),
        Err(e) => failure(e),
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ImageBody {
    media_type: String,
    base64: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ResultBody {
    ok: bool,
    result: Value,
    #[serde(default)]
    image: Option<ImageBody>,
}

async fn result(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    ContractJson(body): ContractJson<ResultBody>,
) -> Response {
    let (scope, device) = match device_scope(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    let image = match body.image {
        None => None,
        Some(i) => match base64::engine::general_purpose::STANDARD.decode(i.base64) {
            Ok(bytes) => Some(calls::Image {
                bytes,
                media_type: i.media_type,
            }),
            Err(_) => return failure(DeviceError::Invalid("image is not base64".into())),
        },
    };
    match scope
        .engine
        .complete_client_call(&scope.ctx, &device, id, body.ok, body.result, image)
        .await
    {
        Ok(()) => Json(json!({"accepted": true})).into_response(),
        Err(e) => failure(e),
    }
}

async fn list_schedules(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let (scope, device) = match device_scope(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    match schedules::list(&scope.registry, &scope.ctx, device.id).await {
        Ok(schedules) => Json(json!({"schedules": schedules})).into_response(),
        Err(e) => failure(e),
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ScheduleBody {
    active: bool,
}

async fn set_schedule(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    ContractJson(body): ContractJson<ScheduleBody>,
) -> Response {
    let (scope, device) = match device_scope(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    match schedules::set_active(&scope.registry, &scope.ctx, device.id, id, body.active).await {
        Ok(schedule) => Json(json!({"schedule": schedule})).into_response(),
        Err(e) => failure(e),
    }
}

async fn delete_schedule(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Response {
    let (scope, device) = match device_scope(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    match schedules::delete(&scope.registry, &scope.ctx, device.id, id).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => failure(e),
    }
}
