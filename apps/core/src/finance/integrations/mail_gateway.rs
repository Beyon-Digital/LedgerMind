//! The HTTP mail gateway: how mail reaches the worker and leaves it. The app
//! holds no mailbox login; a gateway service receives and sends on its behalf.
//!
//! All requests carry `Authorization: Bearer <token>`.
//! * `GET  {url}/inbound?limit=N` → `{"messages":[{"id":"…"}]}`, oldest first
//! * `GET  {url}/inbound/{id}/raw` → the RFC 5322 message; 404/410 = gone
//! * `POST {url}/inbound/settle` `{"ids":[…]}`
//! * `POST {url}/send` `{"key","to","subject","text"|"html"}` →
//!   `{"ref","duplicate"}`; `key` dedupes resends. 4xx (but 408/429) is final.
//!
//! The address and token come from the `mail_gateway` platform setting, else
//! `MAIL_GATEWAY_URL` and `MAIL_GATEWAY_TOKEN`, read on every call.

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use super::document_delivery::adapter::DeliveryAdapter;
use super::document_delivery::types::{OutboundMessage, SendReceipt};
use super::document_delivery::worker;
use crate::admin::providers::validate_endpoint;
use crate::admin::settings;
use crate::db::DbRegistry;
use crate::finance::authorization::{resolve_worker, RequestSelection};
use crate::finance::documents_out::links::Signer;
use crate::finance::evidence::inbound_email::connector::{
    FetchRequest, FetchedMail, MailFuture, MailHandle, MailSource, MailSourceError,
};
use crate::finance::jobs::error::JobsError;
use crate::finance::jobs::host::{LaneReport, PassSource, TenantScope};
use crate::finance::jobs::types::{ClaimSpec, Failure, FailureClass};

pub const URL_ENV: &str = "MAIL_GATEWAY_URL";
pub const TOKEN_ENV: &str = "MAIL_GATEWAY_TOKEN";

/// Where the gateway is now.
#[derive(Clone)]
pub struct Endpoint {
    pub url: String,
    pub token: String,
}

/// The stored setting, else the environment. A stored address never gets the
/// environment's token.
pub fn configured() -> Option<Endpoint> {
    let present = |v: String| Some(v.trim().to_string()).filter(|v| !v.is_empty());
    let (url, token) = match settings::cached(settings::MAIL_GATEWAY) {
        Some(row) => (
            present(row.value.get("url")?.as_str()?.to_string())?,
            present(row.secret.as_ref()?.expose().to_string())?,
        ),
        None => (
            present(std::env::var(URL_ENV).ok()?)?,
            present(std::env::var(TOKEN_ENV).ok()?)?,
        ),
    };
    endpoint(url, token)
}

/// The token goes with every request, so plain HTTP is only accepted on this
/// machine.
fn endpoint(url: String, token: String) -> Option<Endpoint> {
    let url = validate_endpoint(url.trim_end_matches('/')).ok()?;
    Some(Endpoint { url, token })
}

type Lookup = Box<dyn Fn() -> Option<Endpoint> + Send + Sync>;

/// The gateway as a mail source and a delivery adapter.
pub struct Gateway {
    http: reqwest::Client,
    endpoint: Lookup,
}

#[derive(Deserialize)]
struct Listing {
    messages: Vec<Listed>,
}

#[derive(Deserialize)]
struct Listed {
    id: String,
}

#[derive(Deserialize)]
struct Sent {
    #[serde(rename = "ref")]
    provider_ref: Option<String>,
    #[serde(default)]
    duplicate: bool,
}

fn source_err(what: &str) -> MailSourceError {
    MailSourceError(format!("gateway_{what}"))
}

/// An id that stays one path segment.
fn plain(id: &str) -> bool {
    !id.is_empty() && id.len() <= 100 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// The header block of `raw`, for a message over the size cap.
fn headers_of(mut raw: Vec<u8>) -> Vec<u8> {
    if let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
        raw.truncate(end + 4);
    }
    raw
}

impl Gateway {
    pub fn new() -> Self {
        Self::with(Box::new(configured))
    }

    fn with(endpoint: Lookup) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(90))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_default();
        Self { http, endpoint }
    }

    async fn pull(&self, request: FetchRequest<'_>) -> Result<Vec<FetchedMail>, MailSourceError> {
        let Some(to) = (self.endpoint)() else {
            return Ok(Vec::new());
        };
        let limit = request.limit + request.skip.len();
        let listing: Listing = self
            .http
            .get(format!("{}/inbound?limit={limit}", to.url))
            .bearer_auth(&to.token)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|_| source_err("list"))?
            .json()
            .await
            .map_err(|_| source_err("list_shape"))?;
        let mut mail = Vec::new();
        let mut held = 0usize;
        for Listed { id } in listing.messages {
            if mail.len() == request.limit {
                break;
            }
            if !plain(&id) || request.skip.iter().any(|h| h.0 == id) {
                continue;
            }
            let response = self
                .http
                .get(format!("{}/inbound/{id}/raw", to.url))
                .bearer_auth(&to.token)
                .send()
                .await
                .map_err(|_| source_err("raw"))?;
            // Gone, or not readable yet: the rest of the batch still arrives.
            if !response.status().is_success() {
                continue;
            }
            let raw = response.bytes().await.map_err(|_| source_err("raw"))?;
            let truncated = raw.len() > request.max_bytes;
            let raw = if truncated {
                headers_of(raw.to_vec())
            } else {
                raw.to_vec()
            };
            if !mail.is_empty() && held + raw.len() > request.budget {
                break;
            }
            held += raw.len();
            mail.push(FetchedMail {
                handle: MailHandle(id),
                raw,
                truncated,
            });
        }
        Ok(mail)
    }

    async fn mark(&self, handles: &[MailHandle]) -> Result<(), MailSourceError> {
        let to = (self.endpoint)().ok_or_else(|| source_err("unconfigured"))?;
        let ids: Vec<&str> = handles.iter().map(|h| h.0.as_str()).collect();
        self.http
            .post(format!("{}/inbound/settle", to.url))
            .bearer_auth(&to.token)
            .json(&json!({ "ids": ids }))
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|_| source_err("settle"))?;
        Ok(())
    }

    async fn post_mail(&self, msg: &OutboundMessage) -> Result<SendReceipt, Failure> {
        let failed = |class, reason: &str| Failure {
            class,
            code: "DEPENDENCY_UNAVAILABLE".to_string(),
            reason: reason.to_string(),
        };
        let to = (self.endpoint)()
            .ok_or_else(|| failed(FailureClass::Retryable, "mail_gateway_unconfigured"))?;
        let field = if msg.body_mime.contains("html") {
            "html"
        } else {
            "text"
        };
        let mut body = json!({
            "key": msg.provider_message_key,
            "to": msg.recipient_address,
            "subject": msg.subject,
        });
        body[field] = json!(msg.body);
        let response = self
            .http
            .post(format!("{}/send", to.url))
            .bearer_auth(&to.token)
            .json(&body)
            .send()
            .await
            .map_err(|_| failed(FailureClass::Retryable, "mail_gateway_unreachable"))?;
        let status = response.status().as_u16();
        if !response.status().is_success() {
            let class = match status {
                408 | 429 => FailureClass::Retryable,
                // A wrong or replaced token is the operator's to fix, not the message's fault.
                401 | 403 => FailureClass::Retryable,
                400..=499 => FailureClass::Permanent,
                _ => FailureClass::Retryable,
            };
            return Err(failed(class, "mail_gateway_refused"));
        }
        let sent: Sent = response
            .json()
            .await
            .map_err(|_| failed(FailureClass::Retryable, "mail_gateway_shape"))?;
        Ok(SendReceipt {
            provider_ref: sent.provider_ref,
            deduplicated: sent.duplicate,
            detail: None,
        })
    }
}

impl Default for Gateway {
    fn default() -> Self {
        Self::new()
    }
}

impl MailSource for Gateway {
    fn fetch<'a>(&'a self, request: FetchRequest<'a>) -> MailFuture<'a, Vec<FetchedMail>> {
        Box::pin(self.pull(request))
    }

    fn settle<'a>(&'a self, handles: &'a [MailHandle]) -> MailFuture<'a, ()> {
        Box::pin(self.mark(handles))
    }
}

impl DeliveryAdapter for Gateway {
    fn send<'a>(
        &'a self,
        msg: &'a OutboundMessage,
    ) -> Pin<Box<dyn Future<Output = Result<SendReceipt, Failure>> + Send + 'a>> {
        Box::pin(self.post_mail(msg))
    }

    fn customer_facing(&self) -> bool {
        true
    }
}

/// Sends queued documents once per worker pass. Nothing is claimed while no
/// gateway is configured, or while links cannot be made, so queued mail waits.
pub struct DeliveryPass {
    gateway: Gateway,
    spec: ClaimSpec,
}

impl DeliveryPass {
    pub fn new(spec: ClaimSpec) -> Self {
        Self {
            gateway: Gateway::new(),
            spec,
        }
    }
}

impl PassSource for DeliveryPass {
    fn name(&self) -> &'static str {
        "email.outbound"
    }

    fn pull<'a>(
        &'a self,
        registry: &'a DbRegistry,
        principal: Uuid,
        tenants: &'a [TenantScope],
        stop: &'a AtomicBool,
    ) -> Pin<Box<dyn Future<Output = Result<LaneReport, JobsError>> + Send + 'a>> {
        Box::pin(async move {
            let mut lane = LaneReport::default();
            if (self.gateway.endpoint)().is_none() {
                return Ok(lane);
            }
            // Every email holds a link, so without a signer nothing can go out.
            if let Err(reason) = Signer::from_env() {
                lane.detail = Some(reason.to_string());
                return Ok(lane);
            }
            for tenant in tenants {
                let Some(entity) = tenant.entities.first() else {
                    continue;
                };
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                let selection = RequestSelection {
                    entity_id: Some(*entity),
                    book_id: None,
                    correlation_id: Some("worker:email.outbound".to_string()),
                    causation_id: None,
                };
                // One tenant that cannot be served does not stop the others.
                let sent =
                    match resolve_worker(registry, principal, tenant.tenant_id, &selection).await {
                        Ok(ctx) => {
                            worker::deliver_once(registry, &ctx, &self.gateway, &self.spec).await
                        }
                        Err(_) => {
                            lane.failed += 1;
                            continue;
                        }
                    };
                match sent {
                    Ok(report) => {
                        lane.processed += report.claimed;
                        lane.completed += report.completed;
                        lane.dead_lettered += report.dead_lettered;
                    }
                    Err(e) => {
                        tracing::warn!(tenant = %tenant.tenant_id, code = e.code(), "email delivery pass failed");
                        lane.failed += 1;
                    }
                }
            }
            Ok(lane)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::finance::integrations::document_delivery::types::DeliveryChannel;
    use axum::{
        extract::{Path, State},
        http::{HeaderMap, StatusCode},
        routing::{get, post},
        Json, Router,
    };
    use serde_json::Value;
    use std::sync::{Arc, Mutex};

    type Seen = Arc<Mutex<Vec<Value>>>;

    async fn stub() -> (Gateway, Seen) {
        let seen: Seen = Seen::default();
        let app = Router::new()
            .route(
                "/inbound",
                get(|headers: HeaderMap| async move {
                    if headers["authorization"] != "Bearer t0ken" {
                        return Err(StatusCode::UNAUTHORIZED);
                    }
                    Ok(Json(json!({"messages": [
                        {"id": "a"}, {"id": "gone"}, {"id": "../x"}, {"id": "b"}
                    ]})))
                }),
            )
            .route(
                "/inbound/{id}/raw",
                get(|Path(id): Path<String>| async move {
                    match id.as_str() {
                        "a" => Ok("Subject: a\r\n\r\nhello"),
                        "b" => Ok("Subject: b\r\n\r\na body well past the cap"),
                        _ => Err(StatusCode::NOT_FOUND),
                    }
                }),
            )
            .route(
                "/inbound/settle",
                post(
                    |State(seen): State<Seen>, Json(body): Json<Value>| async move {
                        seen.lock().unwrap().push(body);
                        Json(json!({}))
                    },
                ),
            )
            .route(
                "/send",
                post(
                    |State(seen): State<Seen>, Json(body): Json<Value>| async move {
                        match body["to"].as_str() {
                            Some("bad@example.com") => Err(StatusCode::UNPROCESSABLE_ENTITY),
                            Some("busy@example.com") => Err(StatusCode::SERVICE_UNAVAILABLE),
                            _ => {
                                seen.lock().unwrap().push(body);
                                Ok(Json(json!({"ref": "m-1", "duplicate": false})))
                            }
                        }
                    },
                ),
            )
            .with_state(seen.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let gateway = Gateway::with(Box::new(move || {
            Some(Endpoint {
                url: url.clone(),
                token: "t0ken".into(),
            })
        }));
        (gateway, seen)
    }

    fn message(to: &str) -> OutboundMessage {
        OutboundMessage {
            intent_id: Uuid::nil(),
            header_id: Uuid::nil(),
            entity_id: Uuid::nil(),
            document_kind: "INVOICE".into(),
            document_number: "INV-1".into(),
            provider_message_key: "key-1".into(),
            channel: DeliveryChannel::Email,
            recipient_address: to.into(),
            subject: "Invoice INV-1".into(),
            body_mime: "text/html".into(),
            body: "<p>due</p>".into(),
            artifact_id: Uuid::nil(),
            content_hash: "h".into(),
            attempt_no: 1,
        }
    }

    #[test]
    fn a_plain_http_address_is_not_used_unless_it_is_local() {
        let at = |url: &str| endpoint(url.to_string(), "token".to_string());
        assert!(at("https://mail.example.test/gateway/").is_some());
        assert!(at("http://127.0.0.1:9000").is_some());
        assert!(at("http://mail.example.test").is_none());
    }

    #[tokio::test]
    async fn fetches_what_is_waiting_and_settles_by_id() {
        let (gateway, seen) = stub().await;
        let skip = [];
        let mail = gateway
            .fetch(FetchRequest {
                limit: 10,
                max_bytes: 30,
                budget: 1_000,
                skip: &skip,
            })
            .await
            .unwrap();
        assert_eq!(mail.len(), 2);
        assert_eq!((mail[0].handle.0.as_str(), mail[0].truncated), ("a", false));
        assert_eq!(mail[1].raw, b"Subject: b\r\n\r\n");
        assert!(mail[1].truncated);

        gateway.settle(&[mail[0].handle.clone()]).await.unwrap();
        assert_eq!(seen.lock().unwrap()[0], json!({"ids": ["a"]}));
    }

    #[tokio::test]
    async fn sends_once_and_sorts_refusals_from_outages() {
        let (gateway, seen) = stub().await;
        let receipt = gateway.send(&message("a@example.com")).await.unwrap();
        assert_eq!(receipt.provider_ref.as_deref(), Some("m-1"));
        assert_eq!(seen.lock().unwrap()[0]["key"], "key-1");
        assert_eq!(seen.lock().unwrap()[0]["html"], "<p>due</p>");

        let refused = gateway.send(&message("bad@example.com")).await.unwrap_err();
        assert!(matches!(refused.class, FailureClass::Permanent));
        let busy = gateway
            .send(&message("busy@example.com"))
            .await
            .unwrap_err();
        assert!(matches!(busy.class, FailureClass::Retryable));
    }

    #[tokio::test]
    async fn without_a_gateway_nothing_is_read_and_mail_waits() {
        let gateway = Gateway::with(Box::new(|| None));
        let skip = [];
        let request = FetchRequest {
            limit: 1,
            max_bytes: 1,
            budget: 1,
            skip: &skip,
        };
        assert!(gateway.fetch(request).await.unwrap().is_empty());
        let waiting = gateway.send(&message("a@example.com")).await.unwrap_err();
        assert!(matches!(waiting.class, FailureClass::Retryable));
    }
}
