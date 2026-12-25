//! Payment runs on the wire (spec `.kiro/specs/payment-runs/`). The reads are in
//! `reads.rs`, where the Copilot read registry is generated from.
//!
//! `payments.run.download` is the one command whose success is not JSON: it
//! answers with the file. Its receipt and audit row are committed first.

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{header, HeaderMap, HeaderName, HeaderValue};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::Router;

use crate::api::v2::wire::{self, ApiErr};
use crate::finance::payment_runs::files::Format;
use crate::finance::payment_runs::{
    self as runs, CreateSpec, OP_CANCEL, OP_CREATE, OP_EXPORT, OP_MARK_RETURNED, OP_REMOVE_LINE,
    OP_STORE_DETAILS,
};
use crate::finance::vault::BankDetailsInput;
use crate::AppState;

/// `payments.run.create` — at most `wire::MAX_BATCH_ITEMS` payments.
async fn create(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(state, headers, body, OP_CREATE, |c| {
        Box::pin(async move {
            let format = Format::parse(&c.string("format")?)
                .ok_or_else(|| ApiErr::invalid_field("format", "unknown_value"))?;
            let spec = CreateSpec {
                book_id: c.uuid("book_id")?,
                bank_account_id: c.uuid("bank_account_id")?,
                pay_date: c.naive_date("pay_date")?,
                format,
                intent_ids: c.list("intent_ids", wire::uuid_v)?,
            };
            Ok(runs::create(c.registry, c.ctx, c.key(), spec).await?)
        })
    })
    .await
}

async fn remove_line(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(state, headers, body, OP_REMOVE_LINE, |c| {
        Box::pin(async move {
            let (run, line) = (c.uuid("run_id")?, c.uuid("line_id")?);
            let version = c.i64("expected_version")?;
            Ok(runs::remove_line(c.registry, c.ctx, c.key(), run, line, version).await?)
        })
    })
    .await
}

async fn cancel(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(state, headers, body, OP_CANCEL, |c| {
        Box::pin(async move {
            let (run, version) = (c.uuid("run_id")?, c.i64("expected_version")?);
            Ok(runs::cancel(c.registry, c.ctx, c.key(), run, version).await?)
        })
    })
    .await
}

async fn export(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(state, headers, body, OP_EXPORT, |c| {
        Box::pin(async move {
            let (run, version) = (c.uuid("run_id")?, c.i64("expected_version")?);
            Ok(runs::export(c.registry, c.ctx, c.key(), run, version).await?)
        })
    })
    .await
}

async fn mark_returned(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(state, headers, body, OP_MARK_RETURNED, |c| {
        Box::pin(async move {
            let (line, reason) = (c.uuid("line_id")?, c.string("reason")?);
            Ok(runs::mark_returned(c.registry, c.ctx, c.key(), line, reason).await?)
        })
    })
    .await
}

/// `banking.account.store_details` — like `commercial.bank_detail.store`, the
/// number goes from the request into the vault and is never echoed.
async fn store_details(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(state, headers, body, OP_STORE_DETAILS, |c| {
        Box::pin(async move {
            let account = c.uuid("bank_account_id")?;
            let input = BankDetailsInput {
                account_number: c.string("account_number")?,
                routing_code: c.opt_string("routing_code")?,
                account_holder: c.opt_string("account_holder")?,
            };
            Ok(runs::store_account_details(c.registry, c.ctx, c.key(), account, input).await?)
        })
    })
    .await
}

async fn download(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    match download_inner(state, headers, body).await {
        Ok(response) => response,
        Err(e) => e.into_response(),
    }
}

async fn download_inner(
    state: AppState,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ApiErr> {
    let (key, payload) = wire::envelope_body(&body)?;
    let run_id = wire::uuid_field(&payload, "run_id")?;
    let (registry, ctx) = wire::resolve(&state, &headers).await?;
    let file = runs::download(&registry, &ctx, &key, run_id).await?;
    let text = |value: String| {
        HeaderValue::from_str(&value).map_err(|_| ApiErr::dependency("file_header_invalid"))
    };
    let mut response = file.bytes.into_response();
    let headers = response.headers_mut();
    for (name, value) in [
        (
            header::CONTENT_TYPE,
            HeaderValue::from_static(file.content_type),
        ),
        (
            header::CONTENT_DISPOSITION,
            text(format!("attachment; filename=\"{}\"", file.file_name))?,
        ),
        (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
        (
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ),
        (HeaderName::from_static("x-file-sha256"), text(file.sha256)?),
    ] {
        headers.insert(name, value);
    }
    Ok(response)
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v2/finance/commands/payments.run.create", post(create))
        .route(
            "/api/v2/finance/commands/payments.run.remove_line",
            post(remove_line),
        )
        .route("/api/v2/finance/commands/payments.run.cancel", post(cancel))
        .route("/api/v2/finance/commands/payments.run.export", post(export))
        .route(
            "/api/v2/finance/commands/payments.run.download",
            post(download),
        )
        .route(
            "/api/v2/finance/commands/payments.run.mark_returned",
            post(mark_returned),
        )
        .route(
            "/api/v2/finance/commands/banking.account.store_details",
            post(store_details),
        )
}
