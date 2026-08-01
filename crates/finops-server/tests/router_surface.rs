//! The assembled router serves the whole frozen inbound surface.
//!
//! Requirement 1.1 is a claim about *one* router in *one* process, so these
//! tests drive the router `build_router` actually returns rather than a
//! per-test assembly of handlers. Requirement 1.2 is a claim about `/health`
//! specifically: the frozen body, and no authentication.
//!
//! The WebSocket case is exercised over a real socket. Requirement 1.1 obliges
//! the backend to serve the `/ws/chat` **upgrade**, and an upgrade is a property
//! of the HTTP exchange — a `oneshot` against the service would never produce
//! the `101` that is the thing under test.

use std::sync::Arc;

use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode, header},
};
use finops_ledger::InProcessLedger;
use finops_server::{
    RealtimeHub,
    app::{AppState, GRAPHQL_PATH, HEALTH_BODY, HEALTH_PATH, WS_CHAT_PATH, build_router},
    realtime::ws::{SCAFFOLD_CLOSE_CODE, SCAFFOLD_CLOSE_REASON},
    vault::StubStore,
};
use http_body_util::BodyExt;
use serde_json::Value;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
};
use tower::ServiceExt;

/// Builds the router from state in its documented degraded mode: no registry and
/// no copilot, which is exactly what a process started without database
/// configuration holds (Requirement 1.13).
fn router() -> Router {
    build_router(AppState::new(
        Arc::new(InProcessLedger::new()),
        Arc::new(RealtimeHub::new()),
        Arc::new(StubStore::new()),
    ))
}

async fn send(request: Request<Body>) -> (StatusCode, String, Option<String>) {
    let response = router()
        .oneshot(request)
        .await
        .expect("the router is infallible");

    let status = response.status();
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .map(|value| value.to_str().expect("the header is ASCII").to_string());
    let body = response
        .into_body()
        .collect()
        .await
        .expect("the body is readable")
        .to_bytes();

    (
        status,
        String::from_utf8(body.to_vec()).expect("the body is UTF-8"),
        content_type,
    )
}

#[tokio::test]
async fn health_returns_the_frozen_body_with_no_authentication() {
    let (status, body, content_type) = send(
        Request::builder()
            .method("GET")
            .uri(HEALTH_PATH)
            // Deliberately no Authorization header.
            .body(Body::empty())
            .expect("the request builds"),
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, HEALTH_BODY);
    assert_eq!(body, "{\"status\":\"ok\"}");
    assert_eq!(content_type.as_deref(), Some("application/json"));
}

/// `/health` is the only authentication bypass on the surface, and a bypass must
/// not become a *dependence*: a garbage credential can neither be rejected here
/// nor change the answer.
#[tokio::test]
async fn health_ignores_a_supplied_credential_entirely() {
    for bearer in ["Bearer not-a-token", "Bearer ", "garbage"] {
        let (status, body, _) = send(
            Request::builder()
                .method("GET")
                .uri(HEALTH_PATH)
                .header(header::AUTHORIZATION, bearer)
                .body(Body::empty())
                .expect("the request builds"),
        )
        .await;

        assert_eq!(status, StatusCode::OK, "rejected {bearer}");
        assert_eq!(body, HEALTH_BODY);
    }
}

#[tokio::test]
async fn health_accepts_get_only() {
    for method in ["POST", "PUT", "DELETE", "PATCH"] {
        let (status, _, _) = send(
            Request::builder()
                .method(method)
                .uri(HEALTH_PATH)
                .body(Body::empty())
                .expect("the request builds"),
        )
        .await;

        assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED, "for {method}");
    }
}

/// The GraphQL route is registered by the same router (Requirement 1.1) and is
/// now backed by the real executor (task 4.5).
///
/// `__typename` is the right probe here: it is answered by the executor itself
/// with the **root type's name**, so a `200` carrying `"RootQuery"` is evidence
/// both that the schema is installed and that its root is named the frozen name
/// `apps/web` sends operations against — and it needs no credential, since an
/// introspection meta-field carries no guard.
#[tokio::test]
async fn graphql_is_routed_to_the_executor() {
    let (status, body, content_type) = send(
        Request::builder()
            .method("POST")
            .uri(GRAPHQL_PATH)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(r#"{"query":"{ __typename }"}"#))
            .expect("the request builds"),
    )
    .await;

    assert_eq!(
        status,
        StatusCode::OK,
        "every GraphQL outcome is 200, including a denial: {body}"
    );
    assert_eq!(content_type.as_deref(), Some("application/json"));

    let parsed: Value = serde_json::from_str(&body).expect("the body is JSON");
    assert!(parsed.get("errors").is_none(), "{body}");
    assert_eq!(parsed["data"]["__typename"], "RootQuery", "{body}");
}

/// A guarded field on the same route denies in the **body**, at `200`, with the
/// frozen code — the perimeter is live even though the resolver behind it is not.
#[tokio::test]
async fn an_unauthenticated_guarded_field_is_denied_in_the_body_at_200() {
    let (status, body, _) = send(
        Request::builder()
            .method("POST")
            .uri(GRAPHQL_PATH)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                r#"{"query":"{ getAccountBalances(tenantId: \"tenant-a\") { accountId } }"}"#,
            ))
            .expect("the request builds"),
    )
    .await;

    assert_eq!(status, StatusCode::OK, "{body}");
    let parsed: Value = serde_json::from_str(&body).expect("the body is JSON");
    assert_eq!(
        parsed["errors"][0]["extensions"]["code"], "UNAUTHENTICATED",
        "{body}"
    );
    assert!(parsed["data"].is_null(), "{body}");
}

#[tokio::test]
async fn graphql_accepts_post_only() {
    let (status, _, _) = send(
        Request::builder()
            .method("GET")
            .uri(GRAPHQL_PATH)
            .body(Body::empty())
            .expect("the request builds"),
    )
    .await;

    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
}

/// A plain `GET` carrying no upgrade headers reaches the WebSocket extractor and
/// is refused by it, naming the missing header. That refusal is the evidence the
/// path is bound to the upgrade extractor rather than to some other handler — an
/// ordinary handler would have answered.
#[tokio::test]
async fn ws_chat_is_routed_to_the_upgrade_extractor() {
    let (status, body, _) = send(
        Request::builder()
            .method("GET")
            .uri(WS_CHAT_PATH)
            .body(Body::empty())
            .expect("the request builds"),
    )
    .await;

    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "a non-upgrade GET must be refused by the upgrade extractor"
    );
    assert!(
        body.to_ascii_lowercase().contains("upgrade"),
        "the refusal must name the missing upgrade, proving which extractor rejected it: {body}"
    );
}

#[tokio::test]
async fn ws_chat_accepts_get_only() {
    let (status, _, _) = send(
        Request::builder()
            .method("POST")
            .uri(WS_CHAT_PATH)
            .body(Body::empty())
            .expect("the request builds"),
    )
    .await;

    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
}

#[tokio::test]
async fn an_unrouted_path_is_not_found() {
    for path in ["/", "/graphql/", "/ws", "/ws/chat/extra", "/healthz"] {
        let (status, _, _) = send(
            Request::builder()
                .method("GET")
                .uri(path)
                .body(Body::empty())
                .expect("the request builds"),
        )
        .await;

        assert_eq!(status, StatusCode::NOT_FOUND, "for {path}");
    }
}

/// The single-router claim, asserted as one statement: the same served instance
/// answers all three paths.
#[tokio::test]
async fn one_router_serves_all_three_paths_in_one_process() {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("an ephemeral port is available");
    let address = listener.local_addr().expect("the listener has an address");
    let server = tokio::spawn(async move {
        axum::serve(listener, router()).await.expect("serve runs");
    });

    // /health over the wire.
    let health = text_of(
        &raw_exchange(
            address,
            &format!("GET {HEALTH_PATH} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"),
        )
        .await,
    );
    assert!(health.starts_with("HTTP/1.1 200"), "{health}");
    assert!(health.ends_with(HEALTH_BODY), "{health}");

    // /graphql over the wire.
    let graphql_body = r#"{"query":"{ __typename }"}"#;
    let graphql = text_of(
        &raw_exchange(
            address,
            &format!(
                "POST {GRAPHQL_PATH} HTTP/1.1\r\nHost: localhost\r\n\
                 Content-Type: application/json\r\nContent-Length: {}\r\n\
                 Connection: close\r\n\r\n{graphql_body}",
                graphql_body.len()
            ),
        )
        .await,
    );
    assert!(graphql.starts_with("HTTP/1.1 200"), "{graphql}");
    assert!(graphql.contains(r#""__typename":"RootQuery""#), "{graphql}");

    // /ws/chat: the upgrade itself, which is the obligation of Requirement 1.1.
    let raw_upgrade = raw_exchange(
        address,
        &format!(
            "GET {WS_CHAT_PATH} HTTP/1.1\r\nHost: localhost\r\n\
             Connection: Upgrade\r\nUpgrade: websocket\r\n\
             Sec-WebSocket-Version: 13\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
        ),
    )
    .await;
    let upgrade = text_of(&raw_upgrade);
    assert!(
        upgrade.starts_with("HTTP/1.1 101 Switching Protocols"),
        "the upgrade must be accepted: {upgrade}"
    );
    // RFC 6455's worked example: this key hashes to this accept value, so a
    // wrong or absent accept header is caught rather than assumed.
    assert!(
        upgrade
            .to_ascii_lowercase()
            .contains("sec-websocket-accept: s3pplmbitxaq9kygzzhzrbk+xoo="),
        "{upgrade}"
    );

    // What follows the handshake is the documented scaffold: a close frame
    // carrying 1011 and a reason naming the absent subsystem. Asserted here so
    // the scaffold's observable behaviour is pinned rather than assumed, and so
    // task 5.8 must retire this assertion deliberately when dispatch lands.
    let frame = frame_after_headers(&raw_upgrade);
    assert_eq!(frame.first().copied(), Some(0x88), "expected a close frame");
    let close_code = u16::from_be_bytes([frame[2], frame[3]]);
    assert_eq!(close_code, SCAFFOLD_CLOSE_CODE);
    assert_eq!(
        String::from_utf8_lossy(&frame[4..]),
        SCAFFOLD_CLOSE_REASON,
        "the close must say why, instead of dropping silently"
    );

    server.abort();
}

/// Renders a response's bytes as text, tolerating a binary WebSocket frame after
/// the headers.
fn text_of(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).to_string()
}

/// Returns the bytes following the response headers, i.e. the first WebSocket
/// frame on an upgraded connection.
fn frame_after_headers(bytes: &[u8]) -> Vec<u8> {
    let separator = b"\r\n\r\n";
    let start = bytes
        .windows(separator.len())
        .position(|window| window == separator)
        .expect("the response has a header terminator")
        + separator.len();

    bytes[start..].to_vec()
}

/// Writes `request` to `address` and reads until the peer stops sending.
///
/// Hand-rolled rather than pulled from a client crate because the thing under
/// test is the status line of an upgrade response, and every WebSocket client
/// consumes exactly that line before handing anything back.
async fn raw_exchange(address: std::net::SocketAddr, request: &str) -> Vec<u8> {
    let mut stream = TcpStream::connect(address)
        .await
        .expect("the server accepts connections");
    stream
        .write_all(request.as_bytes())
        .await
        .expect("the request is written");
    stream.flush().await.expect("the request is flushed");

    let mut reader = BufReader::new(stream);
    let mut response = Vec::new();
    // An upgraded socket stays open, so read only what is buffered rather than
    // to end-of-stream: the status line and headers arrive together.
    loop {
        let available = match tokio::time::timeout(
            std::time::Duration::from_secs(5),
            reader.fill_buf(),
        )
        .await
        {
            Ok(Ok(bytes)) => bytes.to_vec(),
            Ok(Err(error)) => panic!("reading the response failed: {error}"),
            Err(_) => panic!("the server did not answer within 5 seconds"),
        };
        if available.is_empty() {
            break;
        }
        let consumed = available.len();
        response.extend_from_slice(&available);
        reader.consume(consumed);

        let text = String::from_utf8_lossy(&response);
        let headers_complete = text.contains("\r\n\r\n");
        if headers_complete && (text.starts_with("HTTP/1.1 101") || body_is_complete(&text)) {
            break;
        }
    }

    response
}

/// Reports whether a non-upgrade response has been read in full.
fn body_is_complete(text: &str) -> bool {
    let Some((headers, body)) = text.split_once("\r\n\r\n") else {
        return false;
    };
    let declared = headers
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<usize>().ok())?
        })
        .unwrap_or(0);

    body.len() >= declared
}
