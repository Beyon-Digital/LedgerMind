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

async fn c_evidence_append_version(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "evidence.append_version", |c| {
        Box::pin(async move {
            let input_v = specs::decode_appendversioninput(c)?;
            Ok(crate::finance::evidence::service::append_version(
                c.registry,
                c.ctx,
                c.key(),
                input_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_evidence_link(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "evidence.link", |c| {
        Box::pin(async move {
            let input_v = specs::decode_linkinput(c)?;
            Ok(
                crate::finance::evidence::service::assert_link(c.registry, c.ctx, c.key(), input_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_evidence_redact(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "evidence.redact", |c| {
        Box::pin(async move {
            let input_v = specs::decode_redactinput(c)?;
            Ok(
                crate::finance::evidence::service::redact(c.registry, c.ctx, c.key(), input_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_evidence_register(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "evidence.register", |c| {
        Box::pin(async move {
            let input_v = specs::decode_recorddocumentinput(c)?;
            Ok(crate::finance::evidence::service::record_document(
                c.registry,
                c.ctx,
                c.key(),
                input_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_evidence_set_hold(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "evidence.set_hold", |c| {
        Box::pin(async move {
            let input_v = specs::decode_setholdinput(c)?;
            Ok(crate::finance::evidence::service::set_legal_hold(
                c.registry,
                c.ctx,
                c.key(),
                input_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_evidence_verify_link(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "evidence.verify_link", |c| {
        Box::pin(async move {
            let input_v = specs::decode_verifylinkinput(c)?;
            Ok(
                crate::finance::evidence::service::verify_link(c.registry, c.ctx, c.key(), input_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_evidence_inbound_sender_add(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "evidence.inbound.sender.add", |c| {
        Box::pin(async move {
            let address = wire::string_field(c.payload, "address")?;
            Ok(crate::finance::evidence::inbound_email::add_sender(
                c.registry,
                c.ctx,
                c.key(),
                &address,
            )
            .await?)
        })
    })
    .await
}

async fn c_evidence_inbound_sender_remove(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        "evidence.inbound.sender.remove",
        |c| {
            Box::pin(async move {
                let address = wire::string_field(c.payload, "address")?;
                Ok(crate::finance::evidence::inbound_email::remove_sender(
                    c.registry,
                    c.ctx,
                    c.key(),
                    &address,
                )
                .await?)
            })
        },
    )
    .await
}

async fn c_evidence_inbound_route_rotate(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "evidence.inbound.route.rotate", |c| {
        Box::pin(async move {
            Ok(
                crate::finance::evidence::inbound_email::rotate_route(c.registry, c.ctx, c.key())
                    .await?,
            )
        })
    })
    .await
}

async fn r_evidence_inbound_email(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let mailbox = crate::config::inbound_email_address_from_env().map_err(|_| {
                crate::finance::evidence::EvidenceError::dependency("inbound_email_address_invalid")
            })?;
            let v = crate::finance::evidence::inbound_email::settings(
                r.registry,
                r.ctx,
                mailbox.as_ref(),
            )
            .await?;
            Ok(v)
        })
    })
    .await
}

async fn c_extraction_record(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "extraction.record", |c| {
        Box::pin(async move {
            let input_v = specs::decode_recordextractioninput(c)?;
            Ok(crate::finance::evidence::service::record_extraction(
                c.registry,
                c.ctx,
                c.key(),
                input_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_extraction_review(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "extraction.review", |c| {
        Box::pin(async move {
            let input_v = specs::decode_reviewextractioninput(c)?;
            Ok(crate::finance::evidence::service::review_extraction(
                c.registry,
                c.ctx,
                c.key(),
                input_v,
            )
            .await?)
        })
    })
    .await
}

async fn r_evidence_get_object(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let evidence_id_v = r.q_uuid_req("evidence_id")?;
            let v = crate::finance::evidence::service::get_object(r.registry, r.ctx, evidence_id_v)
                .await?;
            Ok(RowJson::into_json(v))
        })
    })
    .await
}

async fn r_evidence_list_objects(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let document_type_v = r.q_string("document_type")?;
            let cursor_v = r.q_string("cursor")?;
            let limit_v = usize::try_from(r.limit(wire::DEFAULT_PAGE_LIMIT)?).unwrap_or(50);
            let v = crate::finance::evidence::service::list_objects(
                r.registry,
                r.ctx,
                document_type_v,
                cursor_v,
                limit_v,
            )
            .await?;
            Ok(RowJson::into_json(v))
        })
    })
    .await
}

async fn r_evidence_list_versions(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let evidence_id_v = r.q_uuid_req("evidence_id")?;
            let cursor_v = r.q_string("cursor")?;
            let limit_v = usize::try_from(r.limit(wire::DEFAULT_PAGE_LIMIT)?).unwrap_or(50);
            let v = crate::finance::evidence::service::list_versions(
                r.registry,
                r.ctx,
                evidence_id_v,
                cursor_v,
                limit_v,
            )
            .await?;
            Ok(RowJson::into_json(v))
        })
    })
    .await
}

async fn r_evidence_list_extraction_runs(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let evidence_id_v = r.q_uuid_req("evidence_id")?;
            let cursor_v = r.q_string("cursor")?;
            let limit_v = usize::try_from(r.limit(wire::DEFAULT_PAGE_LIMIT)?).unwrap_or(50);
            let v = crate::finance::evidence::service::list_extraction_runs(
                r.registry,
                r.ctx,
                evidence_id_v,
                cursor_v,
                limit_v,
            )
            .await?;
            Ok(RowJson::into_json(v))
        })
    })
    .await
}

async fn r_evidence_get_extraction_run(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let run_id_v = r.q_uuid_req("run_id")?;
            let v =
                crate::finance::evidence::service::get_extraction_run(r.registry, r.ctx, run_id_v)
                    .await?;
            Ok(RowJson::into_json(v))
        })
    })
    .await
}

async fn r_evidence_fetch_in_scope(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let run_id_v = r.q_uuid_req("run_id")?;
            let v =
                crate::finance::evidence::extraction::fetch_in_scope(tx, r.ctx, run_id_v).await?;
            Ok(RowJson::into_json(v))
        })
    })
    .await
}

async fn r_evidence_list_for_object(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let evidence_id_v = r.q_uuid_req("evidence_id")?;
            let cursor_v = r.q_string("cursor")?;
            let limit_v = usize::try_from(r.limit(wire::DEFAULT_PAGE_LIMIT)?).unwrap_or(50);
            let v = crate::finance::evidence::extraction::list_for_object(
                tx,
                r.ctx,
                evidence_id_v,
                cursor_v.as_deref(),
                limit_v,
            )
            .await?;
            Ok(RowJson::into_json(v))
        })
    })
    .await
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v2/finance/commands/evidence.append_version",
            post(c_evidence_append_version),
        )
        .route(
            "/api/v2/finance/commands/evidence.link",
            post(c_evidence_link),
        )
        .route(
            "/api/v2/finance/commands/evidence.redact",
            post(c_evidence_redact),
        )
        .route(
            "/api/v2/finance/commands/evidence.register",
            post(c_evidence_register),
        )
        .route(
            "/api/v2/finance/commands/evidence.set_hold",
            post(c_evidence_set_hold),
        )
        .route(
            "/api/v2/finance/commands/evidence.verify_link",
            post(c_evidence_verify_link),
        )
        .route(
            "/api/v2/finance/commands/evidence.inbound.sender.add",
            post(c_evidence_inbound_sender_add),
        )
        .route(
            "/api/v2/finance/commands/evidence.inbound.sender.remove",
            post(c_evidence_inbound_sender_remove),
        )
        .route(
            "/api/v2/finance/commands/evidence.inbound.route.rotate",
            post(c_evidence_inbound_route_rotate),
        )
        .route(
            "/api/v2/finance/reads/evidence/inbound_email",
            get(r_evidence_inbound_email),
        )
        .route(
            "/api/v2/finance/commands/extraction.record",
            post(c_extraction_record),
        )
        .route(
            "/api/v2/finance/commands/extraction.review",
            post(c_extraction_review),
        )
        .route(
            "/api/v2/finance/reads/evidence/get_object",
            get(r_evidence_get_object),
        )
        .route(
            "/api/v2/finance/reads/evidence/list_objects",
            get(r_evidence_list_objects),
        )
        .route(
            "/api/v2/finance/reads/evidence/list_versions",
            get(r_evidence_list_versions),
        )
        .route(
            "/api/v2/finance/reads/evidence/list_extraction_runs",
            get(r_evidence_list_extraction_runs),
        )
        .route(
            "/api/v2/finance/reads/evidence/get_extraction_run",
            get(r_evidence_get_extraction_run),
        )
        .route(
            "/api/v2/finance/reads/evidence/fetch_in_scope",
            get(r_evidence_fetch_in_scope),
        )
        .route(
            "/api/v2/finance/reads/evidence/list_for_object",
            get(r_evidence_list_for_object),
        )
}
