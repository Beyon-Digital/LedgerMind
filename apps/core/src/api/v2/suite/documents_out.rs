//! What a customer receives, on the wire (spec suite-docs-email-reports).
//!
//! These reads are not in `reads.rs`, where the Copilot read registry is
//! generated from: they return bank details, working links and files, which are
//! for a person's screen and not for a model.

use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::{get, post};
use axum::Router;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{json, Map, Value};

use crate::api::v2::wire::{self, ApiErr, ReadCtx};
use crate::finance::authorization::capability as cap;
use crate::finance::commands::error::CommandError;
use crate::finance::documents_out::{self, load, presentation, profile, statement};
use crate::AppState;

pub static READS: &[(&str, &str, &str)] = &[
    (
        "commercial",
        "get_sender_profile",
        "/api/v2/finance/reads/commercial/get_sender_profile",
    ),
    (
        "commercial",
        "preview_presentation_gaps",
        "/api/v2/finance/reads/commercial/preview_presentation_gaps",
    ),
    (
        "commercial",
        "document_pdf",
        "/api/v2/finance/reads/commercial/document_pdf",
    ),
    (
        "receivables",
        "list_statements",
        "/api/v2/finance/reads/receivables/list_statements",
    ),
    (
        "receivables",
        "statement_pdf",
        "/api/v2/finance/reads/receivables/statement_pdf",
    ),
];

/// Who may see what a customer document says.
const SENDERS: &[&str] = &[cap::INVOICE_ISSUE, cap::ENTITY_MANAGE];

/// Who may open a document or statement we sent.
const READERS: &[&str] = &[cap::INVOICE_ISSUE, cap::PARTY_READ, cap::AUDIT_READ];

fn storage(e: sea_orm::DbErr) -> ApiErr {
    ApiErr::from(CommandError::storage(e))
}

fn need_any(r: &ReadCtx<'_>, caps: &[&str]) -> Result<(), ApiErr> {
    if caps.iter().any(|c| r.ctx.has_capability(c)) {
        return Ok(());
    }
    Err(CommandError::forbidden(format!("capability:{}", caps.join("|"))).into())
}

/// `commercial.sender_profile.save`.
async fn save_profile(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(state, headers, body, profile::OP_SAVE, |c| {
        Box::pin(async move {
            let expected = c.opt_i64("expected_revision")?.unwrap_or(0);
            let draft = profile::ProfileDraft::parse(c.payload)?;
            Ok(profile::save(c.registry, c.ctx, c.key(), expected, draft).await?)
        })
    })
    .await
}

/// `commercial.document.capture_presentation`.
async fn capture(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(state, headers, body, presentation::OP_CAPTURE, |c| {
        Box::pin(async move {
            let header_id = c.uuid("header_id")?;
            Ok(presentation::capture_command(c.registry, c.ctx, c.key(), header_id).await?)
        })
    })
    .await
}

/// `commercial/get_sender_profile` — the profile in force, with its logo; an
/// empty one at revision 0 before the first save.
async fn get_profile(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, SENDERS)?;
            let entity = r.entity();
            let Some(mut found) = profile::current(tx, &entity).await.map_err(storage)? else {
                return Ok(json!({ "revision": 0, "profile": null, "logo": null }));
            };
            let logo = match found["logo_sha256"].as_str() {
                Some(sha) => profile::logo(tx, &entity, sha).await.map_err(storage)?,
                None => None,
            };
            found["logo"] = json!(logo.map(|(mime, bytes)| json!({
                "mime": mime, "base64": STANDARD.encode(bytes),
            })));
            Ok(found)
        })
    })
    .await
}

/// `commercial/preview_presentation_gaps?header_id=` — what issuing this draft
/// would record as not on file, so the screen can say so first.
async fn preview_gaps(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, SENDERS)?;
            let header = r.q_uuid_req("header_id")?;
            let facts = presentation::build(tx, &r.entity(), &header)
                .await
                .map_err(storage)?
                .ok_or_else(|| CommandError::not_found("document", header))?;
            Ok(json!({ "missing": facts["missing"] }))
        })
    })
    .await
}

/// `receivables.statement.prepare`.
async fn prepare_statement(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, statement::OP_PREPARE, |c| {
        Box::pin(async move {
            let spec = statement::PrepareSpec {
                party_id: c.uuid("party_id")?,
                from: c.date("from")?,
                to: c.date("to")?,
            };
            Ok(statement::prepare(c.registry, c.ctx, c.key(), spec).await?)
        })
    })
    .await
}

/// `commercial/document_pdf?header_id=` — the PDF of an issued document. A
/// document issued before its facts were frozen is refused with
/// `presentation_not_captured`: a read never writes.
async fn document_pdf(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_file(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, READERS)?;
            let header = r.q_uuid_req("header_id")?;
            Ok(load::document_pdf(tx, &r.entity(), &header).await?)
        })
    })
    .await
}

/// `receivables/list_statements?party_id=` — the statements prepared for a
/// customer, newest first.
async fn list_statements(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, READERS)?;
            let party = r.q_uuid_req("party_id")?;
            let limit = r.limit(50)?;
            let items = documents_out::rows(
                tx,
                "SELECT statement_id, period_start, period_end, created_at, created_by_id \
                 FROM customer_statements WHERE entity_id = $1::uuid AND party_id = $2::uuid \
                 ORDER BY created_at DESC, statement_id LIMIT $3",
                vec![
                    r.entity().to_string().into(),
                    party.to_string().into(),
                    limit.into(),
                ],
            )
            .await
            .map_err(storage)?;
            Ok(wire::paged(items, None))
        })
    })
    .await
}

/// `receivables/statement_pdf?statement_id=`.
async fn statement_pdf(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_file(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, READERS)?;
            let statement = r.q_uuid_req("statement_id")?;
            Ok(load::statement_pdf(tx, &r.entity(), &statement).await?)
        })
    })
    .await
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v2/finance/commands/commercial.sender_profile.save",
            post(save_profile),
        )
        .route(
            "/api/v2/finance/commands/commercial.document.capture_presentation",
            post(capture),
        )
        .route(
            "/api/v2/finance/commands/receivables.statement.prepare",
            post(prepare_statement),
        )
        .route(
            "/api/v2/finance/reads/commercial/get_sender_profile",
            get(get_profile),
        )
        .route(
            "/api/v2/finance/reads/commercial/preview_presentation_gaps",
            get(preview_gaps),
        )
        .route(
            "/api/v2/finance/reads/commercial/document_pdf",
            get(document_pdf),
        )
        .route(
            "/api/v2/finance/reads/receivables/list_statements",
            get(list_statements),
        )
        .route(
            "/api/v2/finance/reads/receivables/statement_pdf",
            get(statement_pdf),
        )
}
