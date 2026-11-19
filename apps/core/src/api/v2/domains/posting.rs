//! AUTO-GENERATED — HC04 typed v2 surface (generator output; do not edit by hand).
#![allow(clippy::all)]
#![allow(unused_imports)]
#![allow(dead_code)]

use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::{get, post};
use axum::Router;
use serde_json::{Map, Value};

use crate::api::v2::rows::RowJson;
use crate::api::v2::wire::ApiErr;
use crate::api::v2::{specs, wire};
use crate::AppState;

async fn r_posting_get_journal(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let id_v = r.q_uuid_req("id")?;
            let v = crate::finance::posting::rows::get_journal(tx, id_v).await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_posting_journal_lines(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let journal_id_v = r.q_uuid_req("journal_id")?;
            let v = crate::finance::posting::rows::journal_lines(tx, journal_id_v).await?;
            Ok(wire::paged(
                v.into_iter().map(RowJson::into_json).collect(),
                r.cursor()?,
            ))
        })
    })
    .await
}

/// journal.post — the only claim-minting op (LM-PAR-02): decode the posting,
/// resolve the book, mint the claim for the payload digest, then execute.
async fn c_journal_post(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "journal.post", |c| {
        Box::pin(async move {
            let mut payload = c.payload.clone();
            if payload.get("idempotency_key").is_none() {
                payload["idempotency_key"] = Value::String(c.key().to_string());
            }
            let mut posting = specs::decode_journalposting_v(&payload)?;
            let book_id = posting
                .book_id
                .or_else(|| c.ctx.book_id())
                .ok_or_else(|| ApiErr::invalid_field("book_id", "book_unresolved"))?;
            let binding = posting.claim_binding(c.ctx, book_id);
            let claim =
                crate::finance::authorization::mint_claim(c.registry, c.ctx, &binding).await?;
            posting.claim_id = Some(claim.id);
            Ok(crate::finance::posting::service::post_journal(c.registry, c.ctx, posting).await?)
        })
    })
    .await
}

/// journal.reverse — the second claim-minting op: `reverse_journal` mints the
/// claim for the request, then posts the exact mirror of one journal.
async fn c_journal_reverse(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "journal.reverse", |c| {
        Box::pin(async move {
            let input = specs::decode_journal_reverse(c)?;
            Ok(crate::finance::posting::reverse::reverse_journal(c.registry, c.ctx, input).await?)
        })
    })
    .await
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v2/finance/commands/journal.post",
            post(c_journal_post),
        )
        .route(
            "/api/v2/finance/commands/journal.reverse",
            post(c_journal_reverse),
        )
        .route(
            "/api/v2/finance/reads/posting/get_journal",
            get(r_posting_get_journal),
        )
        .route(
            "/api/v2/finance/reads/posting/journal_lines",
            get(r_posting_journal_lines),
        )
}
