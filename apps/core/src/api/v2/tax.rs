//! Typed tax setup routes over the canonical command boundary and read snapshot.

use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::{get, post};
use axum::Router;
use serde_json::{json, Map, Value};

use crate::api::v2::wire::{self, ApiErr};
use crate::finance::authorization::ResolvedExecutionContext;
use crate::tax::profile::{self, service, EntityKind, SaveTaxProfile};
use crate::AppState;

pub static OPS: &[&str] = &[service::SAVE_OPERATION, crate::tax::gst::SAVE_OPERATION];
pub static READS: &[(&str, &str, &str)] = &[
    ("tax", "gst-draft", "/api/v2/finance/reads/tax/gst-draft"),
    ("tax", "catalog", "/api/v2/finance/reads/tax/catalog"),
    ("tax", "profile", "/api/v2/finance/reads/tax/profile"),
    ("tax", "preview", "/api/v2/finance/reads/tax/preview"),
];

pub fn can_configure(ctx: &ResolvedExecutionContext) -> bool {
    ctx.has_capability("entity:manage") && ctx.has_scope("tax:write")
}

fn version(r: &wire::ReadCtx<'_>, field: &str) -> Result<Option<i32>, ApiErr> {
    r.q_i64(field)?
        .map(|v| {
            i32::try_from(v)
                .ok()
                .filter(|v| *v > 0)
                .ok_or_else(|| ApiErr::invalid_field(field, "expected a positive revision"))
        })
        .transpose()
}

async fn catalog(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, _tx| {
        Box::pin(async move {
            service::require_read(r.ctx)?;
            let country = r.q_string_req("country")?;
            let kind = r.q_string_req("entity_kind")?;
            let kind: EntityKind = serde_json::from_value(Value::String(kind))
                .map_err(|_| ApiErr::invalid_field("entity_kind", "unknown taxpayer kind"))?;
            let as_of = r.q_string_req("as_of")?;
            let result = profile::catalog(&country, kind, &as_of)?;
            let mut result = serde_json::to_value(result)
                .map_err(|_| ApiErr::dependency("tax_catalog_serialization"))?;
            result["can_configure"] = json!(can_configure(r.ctx));
            Ok(result)
        })
    })
    .await
}

async fn get_profile(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            Ok(json!({"profile": profile::get_profile(tx, r.ctx, version(r, "version")?).await?}))
        })
    })
    .await
}

async fn preview(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let version = version(r, "profile_version")?
                .ok_or_else(|| ApiErr::invalid_field("profile_version", "required"))?;
            let code = r.q_string_req("code")?;
            let amount = r.q_string_req("amount")?;
            let document_date = r.q_string_req("document_date")?;
            let mode = r.q_string("mode")?;
            let result = profile::preview(
                tx,
                r.ctx,
                version,
                &code,
                &amount,
                &document_date,
                mode.as_deref(),
            )
            .await?;
            serde_json::to_value(result)
                .map_err(|_| ApiErr::dependency("tax_preview_serialization"))
        })
    })
    .await
}

async fn save_profile(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(state, headers, body, service::SAVE_OPERATION, |c| {
        Box::pin(async move {
            let input: SaveTaxProfile = serde_json::from_value(c.payload.clone())
                .map_err(|e| ApiErr::invalid(format!("invalid tax profile: {e}")))?;
            Ok(profile::save_profile(c.registry, c.ctx, c.key(), input).await?)
        })
    })
    .await
}

async fn gst_draft(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state,headers,query,|r,tx|Box::pin(async move {
        Ok(json!({"draft": crate::tax::gst::get(tx,r.ctx,&r.q_string_req("period")?,version(r,"version")?).await?}))
    })).await
}
async fn save_gst_draft(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, crate::tax::gst::SAVE_OPERATION, |c| {
        Box::pin(async move {
            let input = serde_json::from_value(c.payload.clone())
                .map_err(|e| ApiErr::invalid(format!("invalid GST draft: {e}")))?;
            Ok(crate::tax::gst::save(c.registry, c.ctx, c.key(), input).await?)
        })
    })
    .await
}
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v2/finance/reads/tax/gst-draft", get(gst_draft))
        .route(
            "/api/v2/finance/commands/tax.gst.draft.save",
            post(save_gst_draft),
        )
        .route("/api/v2/finance/reads/tax/catalog", get(catalog))
        .route("/api/v2/finance/reads/tax/profile", get(get_profile))
        .route("/api/v2/finance/reads/tax/preview", get(preview))
        .route(
            "/api/v2/finance/commands/tax.profile.save",
            post(save_profile),
        )
}
