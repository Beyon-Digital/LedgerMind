//! The authentication layer admits, it never rejects.
//!
//! These tests drive the router `build_router` actually returns, because the
//! obligations under test are about the *perimeter*: Requirement 6.7 (an
//! `Option<TenantContext>` extension is injected and the request proceeds
//! regardless of outcome), Requirement 6.8 (no bad bearer ever produces
//! `HTTP 401`), and Requirement 6.6 (`SecretMissing` is a server error, not an
//! authentication failure).
//!
//! Each test is a plain `#[test]` that drives an async exchange through a
//! short-lived runtime rather than a `#[tokio::test]`. That is deliberate: the
//! signing secret lives in the process environment, so the tests that vary it
//! must serialize against one another, and a lock held across an `await` is
//! both a hazard and a lint. Blocking on the exchange keeps the guarded region
//! synchronous.
//!
//! What is *not* asserted here: the `UNAUTHENTICATED` error body. That is the
//! `TenantCtx` guard's obligation and arrives with task 4.3; until the executor
//! is installed, "the request reached the executor" is observable as the
//! placeholder's `503`. The assertions are therefore written as "not 401, and
//! the handler ran", which stays true once the executor replaces the
//! placeholder.

use std::{
    env,
    ffi::OsString,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use axum::{
    Router,
    body::Body,
    extract::Extension,
    http::{Request, StatusCode, header},
    routing::post,
};
use finops_core::{JWT_ALGORITHM, JWT_SIGNING_SECRET_ENV, TenantContext};
use finops_ledger::InProcessLedger;
use finops_server::{
    RealtimeHub, SECRET_MISSING_BODY,
    app::{AppState, GRAPHQL_PATH, HEALTH_BODY, HEALTH_PATH, build_router},
    auth::inject_tenant_context,
    vault::StubStore,
};
use http_body_util::BodyExt;
use jsonwebtoken::{EncodingKey, Header, encode};
use serde_json::{Value, json};
use tower::ServiceExt;

const TEST_SECRET: &str = "authentication-layer-test-secret";
const WRONG_SECRET: &str = "authentication-layer-wrong-secret";
const FUTURE_EXP: u64 = 9_999_999_999;
const PAST_EXP: u64 = 1_000_000_000;

/// Serializes every test that reads or writes the signing secret.
static ENVIRONMENT_LOCK: Mutex<()> = Mutex::new(());

/// Holds the signing secret at a known value for the life of the guard.
struct SecretEnvironment<'a> {
    _guard: MutexGuard<'a, ()>,
    previous: Option<OsString>,
}

impl SecretEnvironment<'_> {
    fn configured() -> Self {
        Self::set(Some(TEST_SECRET))
    }

    fn missing() -> Self {
        Self::set(None)
    }

    fn set(secret: Option<&str>) -> Self {
        let guard = ENVIRONMENT_LOCK
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let previous = env::var_os(JWT_SIGNING_SECRET_ENV);
        // SAFETY: every mutation of this variable in this test binary is
        // serialized by ENVIRONMENT_LOCK and restored when the guard drops.
        unsafe {
            match secret {
                Some(value) => env::set_var(JWT_SIGNING_SECRET_ENV, value),
                None => env::remove_var(JWT_SIGNING_SECRET_ENV),
            }
        }

        Self {
            _guard: guard,
            previous,
        }
    }
}

impl Drop for SecretEnvironment<'_> {
    fn drop(&mut self) {
        // SAFETY: the lock is still held while the prior value is restored, so
        // no other test observes an intermediate environment.
        unsafe {
            match &self.previous {
                Some(value) => env::set_var(JWT_SIGNING_SECRET_ENV, value),
                None => env::remove_var(JWT_SIGNING_SECRET_ENV),
            }
        }
    }
}

fn router() -> Router {
    build_router(AppState::new(
        Arc::new(InProcessLedger::new()),
        Arc::new(RealtimeHub::new()),
        Arc::new(StubStore::new()),
    ))
}

/// Drives one request to completion, synchronously.
fn exchange(router: Router, request: Request<Body>) -> (StatusCode, String) {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a current-thread runtime builds")
        .block_on(async move {
            let response = router
                .oneshot(request)
                .await
                .expect("the router is infallible");
            let status = response.status();
            let body = response
                .into_body()
                .collect()
                .await
                .expect("the body is readable")
                .to_bytes();

            (
                status,
                String::from_utf8(body.to_vec()).expect("the body is UTF-8"),
            )
        })
}

fn graphql_request(bearer: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder()
        .method("POST")
        .uri(GRAPHQL_PATH)
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(bearer) = bearer {
        builder = builder.header(header::AUTHORIZATION, bearer);
    }

    builder
        .body(Body::from(r#"{"query":"{ __typename }"}"#))
        .expect("the request builds")
}

fn sign(claims: &Value, secret: &str) -> String {
    encode(
        &Header::new(JWT_ALGORITHM),
        claims,
        &EncodingKey::from_secret(secret.as_bytes()),
    )
    .expect("test claims must encode")
}

fn valid_claims() -> Value {
    json!({
        "sub": "user-1",
        "active_tenant_context": "tenant-a",
        "tenant_mappings": [
            {"tenant_id": "tenant-a", "schema_name": "tenant_a", "scopes": ["ledger:read"]}
        ],
        "exp": FUTURE_EXP
    })
}

/// Every way a bearer can fail, paired with a name for the failure report.
fn unusable_bearers() -> Vec<(&'static str, String)> {
    vec![
        ("a non-JWT string", "Bearer not-a-token".to_owned()),
        ("an empty token", "Bearer ".to_owned()),
        ("a non-bearer scheme", "Basic dXNlcjpwYXNz".to_owned()),
        (
            "a wrong signature",
            format!("Bearer {}", sign(&valid_claims(), WRONG_SECRET)),
        ),
        (
            "an expired token",
            format!(
                "Bearer {}",
                sign(
                    &json!({
                        "sub": "user-1",
                        "active_tenant_context": "tenant-a",
                        "tenant_mappings": [{"tenant_id": "tenant-a"}],
                        "exp": PAST_EXP
                    }),
                    TEST_SECRET,
                )
            ),
        ),
        (
            "malformed claims",
            format!(
                "Bearer {}",
                sign(
                    &json!({"sub": "user-1", "active_tenant_context": "tenant-a",
                            "exp": FUTURE_EXP}),
                    TEST_SECRET,
                )
            ),
        ),
        (
            "a tenant absent from its mappings",
            format!(
                "Bearer {}",
                sign(
                    &json!({
                        "sub": "user-1",
                        "active_tenant_context": "tenant-z",
                        "tenant_mappings": [{"tenant_id": "tenant-a"}],
                        "exp": FUTURE_EXP
                    }),
                    TEST_SECRET,
                )
            ),
        ),
    ]
}

/// Requirement 6.8, stated as the thing it forbids: no unusable credential —
/// and no absent one — may produce `HTTP 401`.
#[test]
fn no_unusable_bearer_ever_produces_401() {
    let _environment = SecretEnvironment::configured();

    let mut cases: Vec<(&str, Option<String>)> = vec![("an absent header", None)];
    cases.extend(
        unusable_bearers()
            .into_iter()
            .map(|(name, value)| (name, Some(value))),
    );

    for (name, bearer) in cases {
        let (status, body) = exchange(router(), graphql_request(bearer.as_deref()));

        assert_ne!(
            status,
            StatusCode::UNAUTHORIZED,
            "{name} produced 401; the denial belongs in the response body"
        );
        assert_ne!(
            status,
            StatusCode::FORBIDDEN,
            "{name} produced 403; the perimeter must not decide authorization"
        );
        assert_eq!(
            status,
            StatusCode::SERVICE_UNAVAILABLE,
            "{name} did not reach the executor: {body}"
        );
    }
}

/// The other half of Requirement 6.7: a *usable* credential is admitted by the
/// same path, so the layer's behaviour does not fork on the outcome.
#[test]
fn a_valid_bearer_is_admitted_by_the_same_path() {
    let _environment = SecretEnvironment::configured();
    let bearer = format!("Bearer {}", sign(&valid_claims(), TEST_SECRET));

    let (status, _) = exchange(router(), graphql_request(Some(&bearer)));

    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
}

/// Requirement 6.6: the misconfiguration is a server fault. Asserted against
/// both a *valid* and an invalid token, because the point is that no token
/// could be verified — the credential's quality is irrelevant.
#[test]
fn a_missing_signing_secret_is_a_server_error_not_an_authentication_failure() {
    let _environment = SecretEnvironment::missing();
    let valid = format!("Bearer {}", sign(&valid_claims(), TEST_SECRET));

    for bearer in [valid.as_str(), "Bearer not-a-token"] {
        let (status, body) = exchange(router(), graphql_request(Some(bearer)));

        assert_eq!(
            status,
            StatusCode::INTERNAL_SERVER_ERROR,
            "an unset signing secret must be reported as the server's fault"
        );
        assert_ne!(status, StatusCode::UNAUTHORIZED);
        assert_eq!(body, SECRET_MISSING_BODY);

        let parsed: Value = serde_json::from_str(&body).expect("the body is JSON");
        assert!(parsed.get("data").is_none(), "{body}");
        assert!(parsed.get("errors").is_none(), "{body}");
        assert!(!body.contains("UNAUTHENTICATED"), "{body}");
    }
}

/// A request offering no credential at all has nothing to verify, so an unset
/// secret is not reached and the request is admitted as unauthenticated.
#[test]
fn a_missing_secret_does_not_penalize_a_request_that_offered_no_credential() {
    let _environment = SecretEnvironment::missing();

    let (status, _) = exchange(router(), graphql_request(None));

    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
}

/// Requirement 1.2: `/health` is the only bypass, and the layer's scope is what
/// keeps it one. A misconfigured secret must not be able to fail a liveness
/// probe — not even when the probe carries a stray credential.
#[test]
fn health_is_unaffected_by_a_missing_signing_secret() {
    let _environment = SecretEnvironment::missing();

    for bearer in [None, Some("Bearer not-a-token")] {
        let mut builder = Request::builder().method("GET").uri(HEALTH_PATH);
        if let Some(bearer) = bearer {
            builder = builder.header(header::AUTHORIZATION, bearer);
        }
        let (status, body) = exchange(
            router(),
            builder.body(Body::empty()).expect("the request builds"),
        );

        assert_eq!(status, StatusCode::OK, "for {bearer:?}");
        assert_eq!(body, HEALTH_BODY);
    }
}

/// A wrong-method `/graphql` request is a routing verdict, so it must not
/// depend on a token — `route_layer` rather than `layer` is what makes that so.
#[test]
fn a_wrong_method_graphql_request_is_405_without_consulting_a_token() {
    let _environment = SecretEnvironment::missing();

    let (status, _) = exchange(
        router(),
        Request::builder()
            .method("GET")
            .uri(GRAPHQL_PATH)
            .header(header::AUTHORIZATION, "Bearer not-a-token")
            .body(Body::empty())
            .expect("the request builds"),
    );

    assert_eq!(
        status,
        StatusCode::METHOD_NOT_ALLOWED,
        "a 500 here would mean the token was consulted before the method"
    );
}

/// Requirement 6.7 asserted directly on the extension, which is the layer's
/// actual output. The probe carries the real middleware — only the terminal
/// handler differs from the production route, because the production handler is
/// a placeholder that cannot yet report what it received.
#[test]
fn the_layer_injects_the_resolved_context_into_request_extensions() {
    let _environment = SecretEnvironment::configured();
    let bearer = format!("Bearer {}", sign(&valid_claims(), TEST_SECRET));

    let (status, body) = exchange(probe_router(), graphql_request(Some(&bearer)));

    assert_eq!(status, StatusCode::OK);
    let parsed: Value = serde_json::from_str(&body).expect("the probe answers JSON");
    assert_eq!(parsed["present"], true);
    assert_eq!(parsed["user_id"], "user-1");
    assert_eq!(parsed["tenant_id"], "tenant-a");
    assert_eq!(parsed["schema_name"], "tenant_a");
    assert_eq!(parsed["scopes"], json!(["ledger:read"]));
}

/// Every unusable credential injects the extension *present and empty*, so a
/// downstream guard never has to distinguish "the layer did not run" from
/// "unauthenticated" — including for the BOLA case, which the Legacy service
/// also swallowed into an unresolved context.
#[test]
fn an_unusable_bearer_injects_an_absent_context_rather_than_no_extension() {
    let _environment = SecretEnvironment::configured();

    let mut cases: Vec<(&str, Option<String>)> = vec![("an absent header", None)];
    cases.extend(
        unusable_bearers()
            .into_iter()
            .map(|(name, value)| (name, Some(value))),
    );

    for (name, bearer) in cases {
        let (status, body) = exchange(probe_router(), graphql_request(bearer.as_deref()));

        assert_eq!(status, StatusCode::OK, "{name}: {body}");
        let parsed: Value = serde_json::from_str(&body).expect("the probe answers JSON");
        assert_eq!(
            parsed["present"], false,
            "{name} resolved a context: {body}"
        );
    }
}

/// A router carrying the production middleware and a handler that reports the
/// injected extension.
fn probe_router() -> Router {
    Router::new().route(
        GRAPHQL_PATH,
        post(report_context).route_layer(axum::middleware::from_fn(inject_tenant_context)),
    )
}

/// Reports the injected extension. Extracting `Extension<Option<TenantContext>>`
/// is itself an assertion: the extractor fails with `500` if the layer inserted
/// nothing, so a present body proves the extension exists.
async fn report_context(Extension(context): Extension<Option<TenantContext>>) -> String {
    match context {
        Some(context) => json!({
            "present": true,
            "user_id": context.user_id,
            "tenant_id": context.tenant_id,
            "schema_name": context.schema_name,
            "scopes": context.scopes,
        }),
        None => json!({"present": false}),
    }
    .to_string()
}
