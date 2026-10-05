//! Public `/api/v2/finance/*` client for container tests — the same wire
//! contract the shipped supported clients (`apps/web/src/lib/finance.ts`,
//! `apps/mobile/src/lib/finance.ts`, HC07) drive:
//!
//! - commands: `POST /api/v2/finance/commands/{op}` with
//!   `{idempotency_key, payload}`; response `{receipt, effects, replayed}`.
//! - reads:    `GET /api/v2/finance/reads/{domain}/{name}`; reporting-style
//!   reads take a url-encoded `?spec=` JSON object.
//! - outcomes: `GET /api/v2/finance/outcomes/{op}/{key}` and
//!   `/outcomes/by-id/{command_id}` — the recovery surface a client hits
//!   after a disconnect.
//!
//! Journey tests drive ONLY this surface — never domain internals — so a
//! missing public path shows up as a BLOCKED step, not a fabricated call.

#![allow(dead_code)]

use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;
use uuid::Uuid;

/// One authenticated principal on one entity + book.
#[derive(Clone)]
pub struct V2Client {
    pub router: axum::Router,
    pub token: String,
    pub entity_id: Uuid,
    pub book_id: Uuid,
}

impl V2Client {
    /// Raw request — the shape every v2 client sends.
    pub async fn request(
        &self,
        method: &str,
        uri: &str,
        body: Option<Value>,
    ) -> (axum::http::StatusCode, Value) {
        let mut b = axum::http::Request::builder()
            .method(method)
            .uri(uri)
            .header("authorization", format!("Bearer {}", self.token))
            .header("x-entity-id", self.entity_id.to_string())
            .header("x-book-id", self.book_id.to_string());
        if body.is_some() {
            b = b.header("content-type", "application/json");
        }
        let req = b
            .body(axum::body::Body::from(
                body.map(|v| v.to_string()).unwrap_or_default(),
            ))
            .unwrap();
        let response = self.router.clone().oneshot(req).await.expect("responds");
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(json!({"raw": "non-json"})),
        )
    }

    /// Same request as an owned future — needed to race two commands
    /// concurrently (`tokio::join!` / `tokio::spawn` need 'static).
    pub fn request_owned(
        &self,
        method: &'static str,
        uri: String,
        body: Option<Value>,
    ) -> impl std::future::Future<Output = (axum::http::StatusCode, Value)> + Send + 'static {
        let client = self.clone();
        async move { client.request(method, &uri, body).await }
    }

    /// POST a command envelope.
    pub async fn cmd(
        &self,
        op: &str,
        idempotency_key: &str,
        payload: Value,
    ) -> (axum::http::StatusCode, Value) {
        self.request(
            "POST",
            &format!("/api/v2/finance/commands/{op}"),
            Some(json!({ "idempotency_key": idempotency_key, "payload": payload })),
        )
        .await
    }

    /// Owned command future for concurrent dispatch.
    pub fn cmd_owned(
        &self,
        op: &str,
        idempotency_key: &str,
        payload: Value,
    ) -> impl std::future::Future<Output = (axum::http::StatusCode, Value)> + Send + 'static {
        self.request_owned(
            "POST",
            format!("/api/v2/finance/commands/{op}"),
            Some(json!({ "idempotency_key": idempotency_key, "payload": payload })),
        )
    }

    /// GET any URI (already path+query encoded).
    pub async fn get(&self, uri: &str) -> (axum::http::StatusCode, Value) {
        self.request("GET", uri, None).await
    }

    /// `POST /api/v1/media` — raw-bytes upload (NOT JSON): body is the
    /// file content, `x-filename` + `content-type` carry the descriptors,
    /// matching the media upload contract (`api::upload_media`).
    pub async fn post_media(
        &self,
        filename: &str,
        content_type: &str,
        bytes: &[u8],
    ) -> (axum::http::StatusCode, Value) {
        let req = axum::http::Request::builder()
            .method("POST")
            .uri("/api/v1/media")
            .header("authorization", format!("Bearer {}", self.token))
            .header("x-entity-id", self.entity_id.to_string())
            .header("x-book-id", self.book_id.to_string())
            .header("x-filename", filename)
            .header("content-type", content_type)
            .body(axum::body::Body::from(bytes.to_vec()))
            .unwrap();
        let response = self.router.clone().oneshot(req).await.expect("responds");
        let status = response.status();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&body).unwrap_or(json!({"raw": "non-json"})),
        )
    }

    /// GET a typed read — `/api/v2/finance/reads/{domain}/{name}?{query}`.
    /// `spec` objects are url-encoded JSON, matching the TS clients.
    pub async fn read(
        &self,
        domain: &str,
        name: &str,
        query: &[(&str, &str)],
        spec: Option<Value>,
    ) -> (axum::http::StatusCode, Value) {
        let mut uri = format!("/api/v2/finance/reads/{domain}/{name}");
        let mut parts: Vec<String> = query
            .iter()
            .map(|(k, v)| format!("{k}={}", urlencode(v)))
            .collect();
        if let Some(spec) = spec {
            parts.push(format!("spec={}", urlencode(&spec.to_string())));
        }
        if !parts.is_empty() {
            uri.push('?');
            uri.push_str(&parts.join("&"));
        }
        self.get(&uri).await
    }

    /// Command outcome recovery by (operation, idempotency_key).
    pub async fn outcome(&self, op: &str, key: &str) -> (axum::http::StatusCode, Value) {
        self.get(&format!("/api/v2/finance/outcomes/{op}/{key}"))
            .await
    }

    /// Command outcome recovery by command_id.
    pub async fn outcome_by_id(&self, command_id: &str) -> (axum::http::StatusCode, Value) {
        self.get(&format!("/api/v2/finance/outcomes/by-id/{command_id}"))
            .await
    }

    /// Assert a command SUCCEEDED and return the body.
    pub async fn must(&self, op: &str, key: &str, payload: Value) -> Value {
        let (status, body) = self.cmd(op, key, payload).await;
        assert_eq!(
            status,
            axum::http::StatusCode::OK,
            "{op} {key} failed: {body}"
        );
        assert_eq!(body["receipt"]["state"], "SUCCEEDED", "{op}: {body}");
        body
    }
}

/// `receipt.business_ids[]` lookup — find a business id by kind.
pub fn bid(body: &Value, kind: &str) -> Option<String> {
    let receipt = if body["receipt"].is_object() {
        &body["receipt"]
    } else {
        &body["data"]["receipt"]
    };
    receipt["business_ids"]
        .as_array()?
        .iter()
        .find(|b| b["kind"] == kind)
        .and_then(|b| b["id"].as_str())
        .map(str::to_string)
}

/// Result-field or business-id fallback for ids that appear both ways.
pub fn result_id(body: &Value, field: &str, kind: &str) -> String {
    body["receipt"]["result"][field]
        .as_str()
        .map(str::to_string)
        .or_else(|| bid(body, kind))
        .unwrap_or_else(|| panic!("{field}/{kind} missing in {body}"))
}

/// Percent-encoding sufficient for query params + JSON specs.
fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            'A'..='Z' | 'a'..='z' | '0'..='9' | '-' | '_' | '.' | '~' => out.push(c),
            _ => {
                let mut buf = [0u8; 4];
                for b in c.encode_utf8(&mut buf).as_bytes() {
                    out.push_str(&format!("%{b:02X}"));
                }
            }
        }
    }
    out
}
