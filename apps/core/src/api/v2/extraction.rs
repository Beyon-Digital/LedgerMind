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
    async fn extraction_routes_are_mounted_and_guarded_in_every_build() {
        let _guard = crate::tests_env_lock().await;
        struct RestoreJwt(Option<std::ffi::OsString>);
        impl Drop for RestoreJwt {
            fn drop(&mut self) {
                match &self.0 {
                    Some(value) => std::env::set_var(crate::auth::JWT_SIGNING_SECRET_ENV, value),
                    None => std::env::remove_var(crate::auth::JWT_SIGNING_SECRET_ENV),
                }
            }
        }
        let _restore = RestoreJwt(std::env::var_os(crate::auth::JWT_SIGNING_SECRET_ENV));
        std::env::set_var(
            crate::auth::JWT_SIGNING_SECRET_ENV,
            "extraction-route-test-secret",
        );
        // v1 can reject a missing bearer without a database. Canonical v2
        // first requires its registry, absent in this cold-router fixture;
        // the real-DB surface suite separately proves its auth gates.
        for (method, path, body, expected) in [
            ("POST", "/api/v1/media/00000000-0000-0000-0000-000000000001/extract", "", StatusCode::UNAUTHORIZED),
            ("GET", "/api/v1/media/extraction-capabilities", "", StatusCode::UNAUTHORIZED),
            ("POST", "/api/v2/finance/commands/evidence.extract", r#"{"idempotency_key":"extract-auth","payload":{"evidence_id":"00000000-0000-0000-0000-000000000001"}}"#, StatusCode::SERVICE_UNAVAILABLE),
            ("GET", "/api/v2/finance/reads/evidence/extraction_status?evidence_id=00000000-0000-0000-0000-000000000001", "", StatusCode::SERVICE_UNAVAILABLE),
        ] {
            let response = crate::app_router().oneshot(Request::builder().method(method).uri(path)
                .header("content-type", "application/json").body(Body::from(body)).unwrap()).await.unwrap();
            assert_eq!(response.status(), expected, "{method} {path}");
            if expected == StatusCode::SERVICE_UNAVAILABLE {
                let body = axum::body::to_bytes(response.into_body(), 4096).await.unwrap();
                let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
                assert_eq!(body["error"]["code"], "DEPENDENCY_UNAVAILABLE");
            }
        }
    }
}
