//! What a customer opens from a link: one document or statement, read only and
//! without signing in (spec suite-docs-email-reports, section 14).
//!
//! A malformed, forged, unknown, revoked or expired link, one whose document was
//! voided, and one of a workspace that is suspended or closed, all get [`closed`]: the same status, headers and body.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::extract::{Path, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use sea_orm::DatabaseTransaction;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::auth::TenantContext;
use crate::db::routing;
use crate::finance::commands::error::CommandError;
use crate::finance::documents_out::links::{self, Signer};
use crate::finance::documents_out::preferences::Scope;
use crate::finance::documents_out::{self, load, pay, preferences, profile, view};
use crate::finance::identity::{self, EntityStatus};
use crate::AppState;

const WINDOW: Duration = Duration::from_secs(60);
const PER_LINK: u32 = 60;
/// Tokens that fail their signature share one allowance.
const FORGED: u32 = 600;

/// Requests in the current minute, by link. `None` counts forged tokens.
#[derive(Default)]
struct Limiter(HashMap<Option<Uuid>, (Instant, u32)>);

impl Limiter {
    fn allow(&mut self, link: Option<Uuid>, now: Instant) -> bool {
        // Only a signed token gets its own entry, so this cannot be flooded.
        if self.0.len() > 10_000 {
            self.0
                .retain(|_, (since, _)| now.duration_since(*since) < WINDOW);
        }
        let (since, count) = self.0.entry(link).or_insert((now, 0));
        if now.duration_since(*since) >= WINDOW {
            (*since, *count) = (now, 0);
        }
        *count = count.saturating_add(1);
        *count <= if link.is_some() { PER_LINK } else { FORGED }
    }
}

fn allow(link: Option<Uuid>) -> bool {
    static LIMITER: OnceLock<Mutex<Limiter>> = OnceLock::new();
    LIMITER
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .allow(link, Instant::now())
}

/// Never cached, indexed or framed, and the address never leaves as a referrer.
fn guarded(mut response: Response) -> Response {
    let headers = response.headers_mut();
    for (name, value) in [
        (header::CACHE_CONTROL, "no-store"),
        (header::REFERRER_POLICY, "no-referrer"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::X_FRAME_OPTIONS, "DENY"),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    headers.insert(
        "x-robots-tag",
        HeaderValue::from_static("noindex, nofollow"),
    );
    response
}

fn failure(status: StatusCode, code: &str) -> Response {
    guarded((status, Json(json!({ "ok": false, "error": code }))).into_response())
}

/// The one answer for every link that does not open.
fn closed() -> Response {
    failure(StatusCode::NOT_FOUND, "link_not_available")
}

type Answer<'c> = Pin<Box<dyn Future<Output = Result<Response, CommandError>> + Send + 'c>>;

/// Open `token` and run `f` on its live link, in the link's own tenant.
async fn with_link<F>(state: AppState, token: String, f: F) -> Response
where
    F: for<'c> FnOnce(&'c DatabaseTransaction, Value) -> Answer<'c> + Send + 'static,
{
    let opened = Signer::from_env().ok().and_then(|s| s.open(&token));
    if !allow(opened.map(|(_, link)| link)) {
        let mut busy = failure(StatusCode::TOO_MANY_REQUESTS, "too_many_requests");
        busy.headers_mut()
            .insert(header::RETRY_AFTER, HeaderValue::from_static("60"));
        return busy;
    }
    let (Some((tenant_id, link_id)), Some(registry)) = (opened, state.registry) else {
        return closed();
    };
    match identity::entity_by_tenant(&registry, tenant_id).await {
        Ok(Some(entity)) if entity.status == EntityStatus::Active => {}
        Ok(_) => return closed(),
        Err(_) => return failure(StatusCode::SERVICE_UNAVAILABLE, "try_again_later"),
    }
    // Only the tenant is read from this: there is no user and no scope.
    let tenant = TenantContext {
        user_id: String::new(),
        tenant_id: tenant_id.to_string(),
        schema_name: String::new(),
        scopes: Vec::new(),
    };
    let Ok(target) = routing::resolve_target(&registry, &tenant).await else {
        return closed();
    };
    let answer = routing::with_tenant_connection(&registry, target, move |tx| {
        Box::pin(async move {
            match links::live(tx, &link_id, &token).await? {
                Some(link) => f(tx, link).await,
                None => Ok(closed()),
            }
        })
    })
    .await;
    match answer {
        Ok(response) => guarded(response),
        // Named so the page can offer itself instead of the file.
        Err(e) if e.reason().starts_with("unsupported_glyphs") => {
            failure(StatusCode::UNPROCESSABLE_ENTITY, "pdf_not_available")
        }
        Err(e) => {
            tracing::warn!(code = e.code(), "a customer link failed");
            failure(StatusCode::SERVICE_UNAVAILABLE, "try_again_later")
        }
    }
}

fn target(link: &Value, key: &str) -> Option<Uuid> {
    documents_out::text(link, key).and_then(|v| Uuid::parse_str(v).ok())
}

/// `GET /api/v2/public/documents/{token}`.
async fn page(State(state): State<AppState>, Path(token): Path<String>) -> Response {
    with_link(state, token, |tx, link| {
        Box::pin(async move {
            let entity = target(&link, "entity_id").unwrap_or_default();
            links::record_view(tx, &link, "PAGE").await?;
            let (document, logo, payment) = match target(&link, "header_id") {
                Some(header) => {
                    let mut view = load::document(tx, &entity, &header).await?;
                    let payment = pay::request(tx, &entity, &header, &view).await?;
                    // Where to pay is only shown while something is owed.
                    view.bank = None;
                    view.upi_id = None;
                    let logo = view.logo_sha256.clone();
                    (json!(view), logo, payment)
                }
                None => {
                    let statement = target(&link, "statement_id").unwrap_or_default();
                    let stored = load::statement_payload(tx, &entity, &statement).await?;
                    let view = view::StatementView::build(&stored["payload"])?;
                    let logo = view.logo_sha256.clone();
                    (json!(view), logo, Value::Null)
                }
            };
            // Only an invoice is ever chased.
            let reminders = match (target(&link, "party_id"), payment.is_null()) {
                (Some(party), false) => {
                    let stopped = preferences::blocked(tx, &party, Scope::Reminders).await?;
                    json!(if stopped { "STOPPED" } else { "ON" })
                }
                _ => Value::Null,
            };
            let logo = match logo {
                Some(sha) => profile::logo(tx, &entity, &sha).await?,
                None => None,
            };
            Ok(Json(json!({ "ok": true, "data": {
                "document": document,
                "payment": payment,
                "logo": logo.map(|(mime, bytes)| json!({
                    "mime": mime, "base64": STANDARD.encode(bytes),
                })),
                "expires_at": link["expires_at"],
                "reminders": reminders,
            }}))
            .into_response())
        })
    })
    .await
}

/// `GET /api/v2/public/documents/{token}/pdf`.
async fn pdf(State(state): State<AppState>, Path(token): Path<String>) -> Response {
    with_link(state, token, |tx, link| {
        Box::pin(async move {
            let entity = target(&link, "entity_id").unwrap_or_default();
            let file = match target(&link, "header_id") {
                Some(header) => load::document_pdf(tx, &entity, &header).await?,
                None => {
                    let statement = target(&link, "statement_id").unwrap_or_default();
                    load::statement_pdf(tx, &entity, &statement).await?
                }
            };
            links::record_view(tx, &link, "PDF").await?;
            Ok(file.into_response())
        })
    })
    .await
}

/// `POST /api/v2/public/documents/{token}/stop-reminders` — the customer behind
/// this link gets no more payment reminders. A `POST`, because mail scanners
/// open every link in an email.
async fn stop_reminders(State(state): State<AppState>, Path(token): Path<String>) -> Response {
    with_link(state, token, |tx, link| {
        Box::pin(async move {
            preferences::stop_from_link(tx, &link).await?;
            Ok(Json(json!({ "ok": true, "data": { "reminders": "STOPPED" } })).into_response())
        })
    })
    .await
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v2/public/documents/{token}", get(page))
        .route("/api/v2/public/documents/{token}/pdf", get(pdf))
        .route(
            "/api/v2/public/documents/{token}/stop-reminders",
            post(stop_reminders),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_has_its_own_allowance_each_minute() {
        let mut limiter = Limiter::default();
        let now = Instant::now();
        let link = Some(Uuid::from_u128(1));
        for _ in 0..PER_LINK {
            assert!(limiter.allow(link, now));
        }
        assert!(!limiter.allow(link, now));
        assert!(limiter.allow(Some(Uuid::from_u128(2)), now));
        assert!(limiter.allow(None, now));
        assert!(limiter.allow(link, now + WINDOW));
    }

    #[test]
    fn forged_tokens_run_out_without_closing_real_links() {
        let mut limiter = Limiter::default();
        let now = Instant::now();
        assert!((0..FORGED).all(|_| limiter.allow(None, now)));
        assert!(!limiter.allow(None, now));
        assert!(limiter.allow(Some(Uuid::from_u128(1)), now));
    }
}
