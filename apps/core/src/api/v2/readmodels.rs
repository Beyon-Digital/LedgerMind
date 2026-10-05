//! HC04 hand-written canonical read-model routes — entities/books/periods,
//! chart of accounts, and journals. Backed by `finance::v2reads` (pure
//! committed-state projections); every handler runs inside the entity's
//! REPEATABLE READ snapshot via `wire::read_tx` and declares the book's
//! `head_seq` watermark.
#![allow(clippy::all)]

use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use serde_json::{json, Map, Value};
use uuid::Uuid;

use crate::api::v2::wire::{self, ApiErr};
use crate::finance::v2reads;
use crate::AppState;

/// Resolved book for the read: explicit `?book_id=` wins, else the
/// authenticated context's book — missing is a structured 400, never guessed.
fn book_for(r: &wire::ReadCtx<'_>) -> Result<Uuid, ApiErr> {
    match r.q_uuid("book_id")? {
        Some(id) => Ok(id),
        None => r
            .book()
            .ok_or_else(|| ApiErr::invalid_field("book_id", "book_unresolved")),
    }
}

async fn r_books(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let items = v2reads::list_books(tx, r.ctx.entity_id()).await?;
            Ok(wire::paged(items, None))
        })
    })
    .await
}

async fn r_book(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let book_id = book_for(&r)?;
            wire::found(v2reads::get_book(tx, r.ctx.entity_id(), book_id).await?)
        })
    })
    .await
}

async fn r_fiscal_years(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let items = v2reads::list_fiscal_years(tx, book_for(&r)?).await?;
            Ok(wire::paged(items, None))
        })
    })
    .await
}

async fn r_fiscal_periods(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let items = v2reads::list_fiscal_periods(tx, book_for(&r)?).await?;
            Ok(wire::paged(items, None))
        })
    })
    .await
}

/// Composite keyset cursor: `"{account_number}|{id}"`.
fn acct_cursor(r: &wire::ReadCtx<'_>) -> Result<Option<(String, Uuid)>, ApiErr> {
    match r.cursor()? {
        Some(c) => {
            let (num, id) = c
                .split_once('|')
                .ok_or_else(|| ApiErr::invalid_field("cursor", "malformed_cursor"))?;
            let id = Uuid::parse_str(id)
                .map_err(|_| ApiErr::invalid_field("cursor", "malformed_cursor"))?;
            Ok(Some((num.to_string(), id)))
        }
        None => Ok(None),
    }
}

async fn r_accounts(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let book_id = book_for(&r)?;
            let limit = r.limit(wire::DEFAULT_PAGE_LIMIT)?;
            let items = v2reads::list_accounts(tx, book_id, limit, acct_cursor(&r)?).await?;
            let next_cursor = items
                .last()
                .and_then(|v| {
                    Some(format!(
                        "{}|{}",
                        v.get("account_number")?.as_str()?,
                        v.get("id")?.as_str()?
                    ))
                })
                .filter(|_| items.len() as i64 >= limit);
            let watermark = v2reads::book_head_watermark(tx, book_id).await?;
            Ok(json!({"items": items, "next_cursor": next_cursor, "watermark": watermark}))
        })
    })
    .await
}

async fn r_account(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let book_id = book_for(&r)?;
            let id = r.q_uuid_req("id")?;
            wire::found(v2reads::get_account(tx, book_id, id).await?)
        })
    })
    .await
}

async fn r_journals(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let book_id = book_for(&r)?;
            let after = match r.cursor()? {
                Some(c) => Some(
                    c.parse::<i64>()
                        .map_err(|_| ApiErr::invalid_field("cursor", "malformed_cursor"))?,
                ),
                None => None,
            };
            let limit = r.limit(wire::DEFAULT_PAGE_LIMIT)?;
            let items = v2reads::list_journals(tx, book_id, limit, after).await?;
            let next_cursor = if items.len() as i64 >= limit {
                items
                    .last()
                    .and_then(|v| v.get("head_seq").cloned())
                    .map(|v| v.to_string())
            } else {
                None
            };
            let watermark = v2reads::book_head_watermark(tx, book_id).await?;
            Ok(json!({"items": items, "next_cursor": next_cursor, "watermark": watermark}))
        })
    })
    .await
}

async fn r_book_head(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move { Ok(v2reads::book_head_watermark(tx, book_for(&r)?).await?) })
    })
    .await
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v2/finance/reads/core/books", get(r_books))
        .route("/api/v2/finance/reads/core/book", get(r_book))
        .route(
            "/api/v2/finance/reads/core/fiscal_years",
            get(r_fiscal_years),
        )
        .route(
            "/api/v2/finance/reads/core/fiscal_periods",
            get(r_fiscal_periods),
        )
        .route("/api/v2/finance/reads/core/accounts", get(r_accounts))
        .route("/api/v2/finance/reads/core/account", get(r_account))
        .route("/api/v2/finance/reads/core/journals", get(r_journals))
        .route("/api/v2/finance/reads/core/book_head", get(r_book_head))
}
