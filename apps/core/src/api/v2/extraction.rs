//! Durable evidence extraction — hand-maintained extension to the v2 catalog.
use crate::{api::v2::wire, AppState};
use axum::{
    body::Bytes,
    extract::{Query, State},
    http::HeaderMap,
    response::Response,
    routing::{get, post},
    Router,
};
use serde_json::{Map, Value};

async fn start(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(state, headers, body, "evidence.extract", |command| {
        Box::pin(async move {
            Ok(crate::finance::evidence::service::start_extraction(
                command.registry,
                command.ctx,
                command.key(),
                command.uuid("evidence_id")?,
                command.opt_bool("assist_with_ai")?.unwrap_or(false),
                command.opt_bool("retry")?.unwrap_or(false),
            )
            .await?)
        })
    })
    .await
}

async fn status(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |read| {
        Box::pin(async move {
            Ok(crate::finance::evidence::service::extraction_status(
                read.registry,
                read.ctx,
                read.q_uuid("job_id")?,
                read.q_uuid("evidence_id")?,
            )
            .await?)
        })
    })
    .await
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v2/finance/commands/evidence.extract", post(start))
        .route(
            "/api/v2/finance/reads/evidence/extraction_status",
            get(status),
        )
}

#[cfg(test)]
mod tests {
    use axum::{
        body::Body,
        http::{Request, StatusCode},
    };
    use tower::ServiceExt;

    #[tokio::test]
    async fn extraction_routes_are_mounted_and_auth_gated_in_every_build() {
        let _guard = crate::tests_env_lock().await;
        for (method, path, body) in [
            ("POST", "/api/v1/media/00000000-0000-0000-0000-000000000001/extract", ""),
            ("GET", "/api/v1/media/extraction-capabilities", ""),
            ("POST", "/api/v2/finance/commands/evidence.extract", r#"{"idempotency_key":"extract-auth","payload":{"evidence_id":"00000000-0000-0000-0000-000000000001"}}"#),
            ("GET", "/api/v2/finance/reads/evidence/extraction_status?evidence_id=00000000-0000-0000-0000-000000000001", ""),
        ] {
            let response = crate::app_router().oneshot(Request::builder().method(method).uri(path)
                .header("content-type", "application/json").body(Body::from(body)).unwrap()).await.unwrap();
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{method} {path}");
        }
    }
}
