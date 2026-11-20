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
use crate::tax::commands::{self as reg_cmd, RegistrationRef};
use crate::tax::profile::{self, service, EntityKind, SaveTaxProfile};
use crate::tax::registrations::{self, EnableRequest, ResolveRequest};
use crate::tax::{tax_report_tx, TaxReportFilters};
use crate::AppState;

pub static OPS: &[&str] = &[
    service::SAVE_OPERATION,
    crate::tax::gst::SAVE_OPERATION,
    reg_cmd::ENABLE_OPERATION,
    reg_cmd::DISABLE_OPERATION,
    reg_cmd::UPGRADE_OPERATION,
];
pub static READS: &[(&str, &str, &str)] = &[
    ("tax", "gst-draft", "/api/v2/finance/reads/tax/gst-draft"),
    ("tax", "catalog", "/api/v2/finance/reads/tax/catalog"),
    ("tax", "profile", "/api/v2/finance/reads/tax/profile"),
    ("tax", "preview", "/api/v2/finance/reads/tax/preview"),
    ("tax", "packs", "/api/v2/finance/reads/tax/packs"),
    (
        "tax",
        "registrations",
        "/api/v2/finance/reads/tax/registrations",
    ),
    ("tax", "resolve", "/api/v2/finance/reads/tax/resolve"),
    ("tax", "report", "/api/v2/finance/reads/tax/report"),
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

fn cmd_err(e: crate::tax::TaxError) -> ApiErr {
    ApiErr::from(crate::finance::commands::CommandError::from(e))
}

/// Install any missing bundled pack before a read-only transaction opens.
fn seed<'c>(
    registry: &'c crate::db::DbRegistry,
    ctx: &'c ResolvedExecutionContext,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), ApiErr>> + Send + 'c>> {
    Box::pin(async move {
        let target = crate::finance::authorization::open_routing_target(registry, ctx.route())
            .await
            .map_err(ApiErr::from)?;
        crate::tax::store::ensure_bundled(registry, target)
            .await
            .map_err(cmd_err)?;
        Ok(())
    })
}

async fn catalog(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx_prepared(state, headers, query, seed, |r, tx| {
        Box::pin(async move {
            service::require_read(r.ctx)?;
            let country = r.q_string_req("country")?;
            let kind = r.q_string_req("entity_kind")?;
            let kind: EntityKind = serde_json::from_value(Value::String(kind))
                .map_err(|_| ApiErr::invalid_field("entity_kind", "unknown taxpayer kind"))?;
            let as_of = r.q_string_req("as_of")?;
            let result = profile::catalog_tx(tx, r.ctx.entity_id(), &country, kind, &as_of).await?;
            let mut result = serde_json::to_value(result)
                .map_err(|_| ApiErr::dependency("tax_catalog_serialization"))?;
            result["can_configure"] = json!(can_configure(r.ctx));
            Ok(result)
        })
    })
    .await
}

async fn packs(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx_prepared(state, headers, query, seed, |r, tx| {
        Box::pin(async move {
            reg_cmd::require_read(r.ctx)?;
            let packs = registrations::list_packs_tx(tx, Some(r.ctx.entity_id()))
                .await
                .map_err(cmd_err)?;
            Ok(json!({"packs": packs, "can_configure": can_configure(r.ctx)}))
        })
    })
    .await
}

async fn list_registrations(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx_prepared(state, headers, query, seed, |r, tx| {
        Box::pin(async move {
            reg_cmd::require_read(r.ctx)?;
            let include_inactive = r.q_bool("include_inactive")?.unwrap_or(false);
            let list =
                registrations::list_registrations_tx(tx, Some(r.ctx.entity_id()), include_inactive)
                    .await
                    .map_err(cmd_err)?;
            Ok(json!({"registrations": list, "can_configure": can_configure(r.ctx)}))
        })
    })
    .await
}

async fn resolve(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx_prepared(state, headers, query, seed, |r, tx| {
        Box::pin(async move {
            reg_cmd::require_read(r.ctx)?;
            let req = ResolveRequest {
                registration_id: r.q_string("registration_id")?,
                jurisdiction: r.q_string("jurisdiction")?,
                counterparty_country: r.q_string("counterparty_country")?,
                counterparty_region: r.q_string("counterparty_region")?,
                home_region: r.q_string("home_region")?,
                document_date: r.q_string("document_date")?,
                direction: r.q_string("direction")?,
                item_category: r.q_string("item_category")?,
                party_treatment: r.q_string("party_treatment")?,
                reverse_charge: r.q_bool("reverse_charge")?,
                home_scheme: None,
            };
            let rows = registrations::resolve_tx(tx, Some(r.ctx.entity_id()), &req)
                .await
                .map_err(cmd_err)?;
            Ok(json!({"suggestions": rows}))
        })
    })
    .await
}

/// The tax report: per tax code, the taxable base, tax collected, tax paid
/// and net payable over an inclusive date range, with reversing documents
/// (credit notes, debit notes, voids) counted negatively. Both dates are
/// required; the registration and jurisdiction filters are optional.
async fn report(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            reg_cmd::require_read(r.ctx)?;
            let range = crate::accounting::ReportRange {
                start: Some(r.q_string_req("start")?),
                end: Some(r.q_string_req("end")?),
            };
            let registration_id = r.q_string("registration_id")?;
            let jurisdiction = r.q_string("jurisdiction")?;
            let report = tax_report_tx(
                tx,
                &range,
                &TaxReportFilters {
                    registration_id: registration_id.as_deref(),
                    jurisdiction: jurisdiction.as_deref(),
                },
            )
            .await
            .map_err(cmd_err)?;
            serde_json::to_value(report).map_err(|_| ApiErr::dependency("tax_report_serialization"))
        })
    })
    .await
}

async fn enable_registration(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, reg_cmd::ENABLE_OPERATION, |c| {
        Box::pin(async move {
            let input: EnableRequest = serde_json::from_value(c.payload.clone())
                .map_err(|e| ApiErr::invalid(format!("invalid registration: {e}")))?;
            Ok(reg_cmd::enable(c.registry, c.ctx, c.key(), input).await?)
        })
    })
    .await
}

async fn disable_registration(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, reg_cmd::DISABLE_OPERATION, |c| {
        Box::pin(async move {
            let input: RegistrationRef = serde_json::from_value(c.payload.clone())
                .map_err(|e| ApiErr::invalid(format!("invalid registration: {e}")))?;
            Ok(reg_cmd::disable(c.registry, c.ctx, c.key(), input).await?)
        })
    })
    .await
}

async fn upgrade_registration(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, reg_cmd::UPGRADE_OPERATION, |c| {
        Box::pin(async move {
            let input: RegistrationRef = serde_json::from_value(c.payload.clone())
                .map_err(|e| ApiErr::invalid(format!("invalid registration: {e}")))?;
            Ok(reg_cmd::upgrade(c.registry, c.ctx, c.key(), input).await?)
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
        .route("/api/v2/finance/reads/tax/packs", get(packs))
        .route(
            "/api/v2/finance/reads/tax/registrations",
            get(list_registrations),
        )
        .route("/api/v2/finance/reads/tax/resolve", get(resolve))
        .route("/api/v2/finance/reads/tax/report", get(report))
        .route(
            "/api/v2/finance/commands/tax.registration.enable",
            post(enable_registration),
        )
        .route(
            "/api/v2/finance/commands/tax.registration.disable",
            post(disable_registration),
        )
        .route(
            "/api/v2/finance/commands/tax.registration.upgrade",
            post(upgrade_registration),
        )
        .route(
            "/api/v2/finance/commands/tax.profile.save",
            post(save_profile),
        )
}
