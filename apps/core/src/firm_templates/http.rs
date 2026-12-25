//! `/api/v2/firm/firms/{firm}/templates`: a firm's setup templates. Like the
//! firm routes, each one acts as the signed-in person, never as a workspace.

use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;
use uuid::Uuid;

use super::{TemplateError, TemplateInput};
use crate::db::DbRegistry;
use crate::errors::AuthError;
use crate::workspaces::http::{auth_error, external_identity};
use crate::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v2/firm/firms/{firm}/templates",
            get(list).post(create),
        )
        .route(
            "/api/v2/firm/firms/{firm}/templates/{template}",
            get(read).put(update).delete(archive),
        )
}

fn refusal(error: TemplateError) -> Response {
    let message = error.to_string();
    let (status, code) = match &error {
        TemplateError::Invalid(_) => (StatusCode::BAD_REQUEST, "BAD_USER_INPUT"),
        TemplateError::Conflict(_) => (StatusCode::CONFLICT, "CONFLICT"),
        TemplateError::Forbidden => (StatusCode::FORBIDDEN, "FORBIDDEN"),
        TemplateError::NotFound => (StatusCode::NOT_FOUND, "NOT_FOUND"),
        TemplateError::Storage => (StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL_ERROR"),
    };
    (
        status,
        Json(json!({ "error": { "code": code, "message": message } })),
    )
        .into_response()
}

/// The signed-in person and the catalog, or the refusal to send.
async fn caller(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<(Uuid, Arc<DbRegistry>), Response> {
    let (identity, _) = external_identity(state, headers).await?;
    // Firms group cloud workspaces; the local runtime has none.
    if state.local.is_some() {
        return Err(refusal(TemplateError::NotFound));
    }
    let registry = state.registry.clone().ok_or_else(|| {
        auth_error(AuthError::ServerMisconfiguration(
            "auth data plane is not configured",
        ))
    })?;
    Ok((identity, registry))
}

macro_rules! caller {
    ($state:expr, $headers:expr) => {
        match caller(&$state, &$headers).await {
            Ok(value) => value,
            Err(response) => return response,
        }
    };
}

fn answer<T: serde::Serialize>(status: StatusCode, result: Result<T, TemplateError>) -> Response {
    match result {
        Ok(value) => (status, Json(value)).into_response(),
        Err(error) => refusal(error),
    }
}

async fn list(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(firm): Path<Uuid>,
) -> Response {
    let (me, registry) = caller!(state, headers);
    answer(
        StatusCode::OK,
        super::list(&registry, firm, me)
            .await
            .map(|templates| json!({ "templates": templates })),
    )
}

async fn create(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(firm): Path<Uuid>,
    Json(body): Json<TemplateInput>,
) -> Response {
    let (me, registry) = caller!(state, headers);
    answer(
        StatusCode::CREATED,
        super::create(&registry, firm, me, body).await,
    )
}

async fn read(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((firm, template)): Path<(Uuid, Uuid)>,
) -> Response {
    let (me, registry) = caller!(state, headers);
    answer(
        StatusCode::OK,
        super::get(&registry, firm, me, template).await,
    )
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Replace {
    /// The version the editor read.
    expected_version: i32,
    name: String,
    #[serde(default)]
    description: String,
    accounts: Vec<super::TemplateAccount>,
    #[serde(default)]
    not_needed: Vec<String>,
}

async fn update(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((firm, template)): Path<(Uuid, Uuid)>,
    Json(body): Json<Replace>,
) -> Response {
    let (me, registry) = caller!(state, headers);
    let input = TemplateInput {
        name: body.name,
        description: body.description,
        accounts: body.accounts,
        not_needed: body.not_needed,
    };
    answer(
        StatusCode::OK,
        super::update(&registry, firm, me, template, body.expected_version, input).await,
    )
}

async fn archive(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((firm, template)): Path<(Uuid, Uuid)>,
) -> Response {
    let (me, registry) = caller!(state, headers);
    match super::archive(&registry, firm, me, template).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => refusal(error),
    }
}
