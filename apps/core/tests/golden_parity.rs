//! Golden-parity harness (task 1.2).
//!
//! Replays the operations recorded in `tests/golden/requests.json` against the
//! axum router via `tower::ServiceExt::oneshot` and compares each response
//! body against the captured reference artifact (`graphql/<name>.json`).
//!
//! Comparison is **JSON-normalized byte equality**: both sides are parsed and
//! re-serialized with recursively-sorted object keys, because JSON object key
//! order is not part of any client-visible contract; array order (error lists,
//! entry pages) is preserved and must match exactly. Error messages, error
//! extension codes, paths, and nullability are therefore all pinned.

use axum::body::Body;
use core_lib::app_router;
use http_body_util::BodyExt;
use serde_json::Value;
use tower::ServiceExt;

/// Capture secret shared with `apps/api/scripts/capture_goldens.py`.
const CAPTURE_SECRET: &str = "golden-capture-secret-do-not-use-in-prod";

/// Serializes tests that touch process env (JWT signing secret). Async-aware
/// so the guard may be held across await points within a test.
static ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn env_lock() -> tokio::sync::MutexGuard<'static, ()> {
    ENV_LOCK.lock().await
}

#[derive(serde::Deserialize)]
struct ManifestEntry {
    name: String,
    query: String,
    variables: Value,
    bearer: Option<String>,
}

#[derive(serde::Deserialize)]
struct Manifest {
    graphql: Vec<ManifestEntry>,
}

/// Re-mint a capture token from its placeholder claims. Claims are fixed by
/// the capture script's `PLACEHOLDERS` table; only `exp` moves with the wall
/// clock (one year of replay headroom).
fn mint_placeholder_token(bearer: &str) -> Option<String> {
    let scopes: &[&str] = match bearer {
        "{{TOKEN_FULL_ACCESS}}" => &["ledger:read", "ledger:write", "invoice:approve"],
        "{{TOKEN_NO_SCOPES}}" => &[],
        _ => return None,
    };
    let claims = serde_json::json!({
        "sub": "user-capture",
        "iat": 1_750_000_000i64,
        "exp": chrono::Utc::now().timestamp() + 86_400 * 365,
        "active_tenant_context": "tenant-a",
        "tenant_mappings": [{
            "tenant_id": "tenant-a",
            "schema_name": "tenant_capture_a",
            "scopes": scopes,
        }],
    });
    Some(
        jsonwebtoken::encode(
            &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256),
            &claims,
            &jsonwebtoken::EncodingKey::from_secret(CAPTURE_SECRET.as_bytes()),
        )
        .expect("token mint"),
    )
}

/// Recursively sort JSON object keys so key order never affects comparison.
fn sorted(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut entries: Vec<(String, Value)> =
                map.iter().map(|(k, v)| (k.clone(), sorted(v))).collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            Value::Object(entries.into_iter().collect())
        }
        Value::Array(items) => Value::Array(items.iter().map(sorted).collect()),
        other => other.clone(),
    }
}

fn load_manifest() -> Manifest {
    // requests.json lives next to the golden artifacts.
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/requests.json");
    serde_json::from_str(&std::fs::read_to_string(path).expect("requests.json manifest present"))
        .expect("manifest parses")
}

fn golden_response(name: &str) -> Value {
    let path = format!(
        "{}/tests/golden/graphql/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    serde_json::from_str(&std::fs::read_to_string(path).expect("golden file"))
        .expect("golden response parses")
}

async fn post_graphql(
    router: &axum::Router,
    query: &str,
    variables: &Value,
    bearer: Option<&str>,
) -> Value {
    use axum::http::{header, Request};

    let mut builder = Request::builder()
        .method(axum::http::Method::POST)
        .uri("/graphql")
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(token) = bearer {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let request = builder
        .body(Body::from(
            serde_json::json!({"query": query, "variables": variables}).to_string(),
        ))
        .unwrap();

    let response = router
        .clone()
        .oneshot(request)
        .await
        .expect("router responds");

    assert_eq!(
        response.status(),
        axum::http::StatusCode::OK,
        "GraphQL route always answers 200"
    );

    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).expect("GraphQL JSON response")
}

/// Every captured operation replays with a byte-equal normalized response.
/// Validates: Requirements 4.2, 5.2, 7.2 (guard codes/messages + validation
/// ordering), 13.2 (harness mechanics).
#[tokio::test]
async fn graphql_golden_replay_parity() {
    let _guard = env_lock().await;
    std::env::set_var(core_lib::auth::JWT_SIGNING_SECRET_ENV, CAPTURE_SECRET);

    let manifest: Vec<ManifestEntry> = load_manifest().graphql;
    assert!(!manifest.is_empty(), "manifest must contain operations");
    let router = app_router();

    for entry in manifest {
        let bearer = entry.bearer.as_deref().and_then(mint_placeholder_token);
        let actual = post_graphql(&router, &entry.query, &entry.variables, bearer.as_deref()).await;

        let expected = golden_response(&entry.name);
        assert_eq!(
            sorted(&actual),
            sorted(&expected),
            "parity drift for golden `{}`\n--- actual ---\n{}\n--- expected ---\n{}",
            entry.name,
            serde_json::to_string_pretty(&actual).unwrap(),
            serde_json::to_string_pretty(&expected).unwrap(),
        );
    }
}

/// urql v5 issues query operations as **GET** requests with variables in the
/// query string (Requirement 5.3). The endpoint must serve them identically.
#[tokio::test]
async fn graphql_get_query_contract() {
    use axum::http::Request;

    let _guard = env_lock().await;
    std::env::set_var(core_lib::auth::JWT_SIGNING_SECRET_ENV, CAPTURE_SECRET);
    let router = app_router();

    let token = mint_placeholder_token("{{TOKEN_FULL_ACCESS}}").unwrap();
    // HC11: probe survives on getPrivateDocumentUrl (ledger:read-gated).
    let uri = "/graphql?query=query%20DocumentUrl(%24tenantId%3A%20ID!%2C%20%24documentId%3A%20ID!)%20%7B%20getPrivateDocumentUrl(tenantId%3A%20%24tenantId%2C%20documentId%3A%20%24documentId)%20%7B%20documentId%20%7D%20%7D&variables=%7B%22tenantId%22%3A%22tenant-a%22%2C%22documentId%22%3A%22doc-1%22%7D";
    let request = Request::builder()
        .method(axum::http::Method::GET)
        .uri(uri)
        .header(axum::http::header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();

    let response = router.clone().oneshot(request).await.expect("responds");
    assert_eq!(response.status(), axum::http::StatusCode::OK);

    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let body: Value = serde_json::from_slice(&bytes).expect("JSON body");
    // Guards run before resolvers: authenticated + matching tenant reaches
    // the resolver body. Without a wired registry the read surfaces INTERNAL —
    // crucially NOT UNAUTHENTICATED/FORBIDDEN, proving the guard chain passed.
    let code = body["errors"][0]["extensions"]["code"]
        .as_str()
        .unwrap_or_default();
    if code != "INTERNAL" {
        panic!("unexpected GET response: {body}");
    }

    // And without a token the same GET yields the pinned UNAUTHENTICATED shape.
    let request = Request::builder()
        .method(axum::http::Method::GET)
        .uri(uri)
        .body(Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.expect("responds");
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let body: Value = serde_json::from_slice(&bytes).expect("JSON body");
    assert_eq!(
        body["errors"][0]["extensions"]["code"], "UNAUTHENTICATED",
        "GET without bearer must surface GraphQL UNAUTHENTICATED, not HTTP 401"
    );
}
