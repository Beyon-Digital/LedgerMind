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

async fn r_reporting_ar_aging(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let spec_v = r
                .q_spec("spec", specs::decode_agingspec_v)?
                .ok_or_else(|| ApiErr::invalid_field("spec", "missing_required"))?;
            let v = crate::finance::reporting::sme::service::ar_aging(r.registry, r.ctx, spec_v)
                .await?;
            Ok(RowJson::into_json(v))
        })
    })
    .await
}

async fn r_reporting_ap_aging(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let spec_v = r
                .q_spec("spec", specs::decode_agingspec_v)?
                .ok_or_else(|| ApiErr::invalid_field("spec", "missing_required"))?;
            let v = crate::finance::reporting::sme::service::ap_aging(r.registry, r.ctx, spec_v)
                .await?;
            Ok(RowJson::into_json(v))
        })
    })
    .await
}

async fn r_reporting_customer_statement(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let spec_v = r
                .q_spec("spec", specs::decode_statementspec_v)?
                .ok_or_else(|| ApiErr::invalid_field("spec", "missing_required"))?;
            let v = crate::finance::reporting::sme::service::customer_statement(
                r.registry, r.ctx, spec_v,
            )
            .await?;
            Ok(RowJson::into_json(v))
        })
    })
    .await
}

async fn r_reporting_vendor_statement(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let spec_v = r
                .q_spec("spec", specs::decode_statementspec_v)?
                .ok_or_else(|| ApiErr::invalid_field("spec", "missing_required"))?;
            let v = crate::finance::reporting::sme::service::vendor_statement(
                r.registry, r.ctx, spec_v,
            )
            .await?;
            Ok(RowJson::into_json(v))
        })
    })
    .await
}

async fn r_reporting_control_tie_out(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let spec_v = r
                .q_spec("spec", specs::decode_tieoutspec_v)?
                .ok_or_else(|| ApiErr::invalid_field("spec", "missing_required"))?;
            let v =
                crate::finance::reporting::sme::service::control_tie_out(r.registry, r.ctx, spec_v)
                    .await?;
            Ok(RowJson::into_json(v))
        })
    })
    .await
}

async fn r_reporting_money_snapshot(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let spec_v = r
                .q_spec("spec", specs::decode_moneysnapshotspec_v)?
                .ok_or_else(|| ApiErr::invalid_field("spec", "missing_required"))?;
            let v =
                crate::finance::reporting::sme::service::money_snapshot(r.registry, r.ctx, spec_v)
                    .await?;
            Ok(RowJson::into_json(v))
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// HC11-C — hand-written SPA-compatibility reads (not generator output).
// Mounts `accounting::service`'s surviving Overview / TrialBalance /
// IncomeStatement / BalanceSheet computations under the canonical read
// envelope: their serde shape is the contract the SPA already consumes.

/// Rebuild the routing shim the surviving legacy computations run on — only
/// `tenant_id` is consumed (`resolve_target` looks the tenant schema up in
/// the catalog); user/scopes are echoed for completeness.
pub(crate) fn legacy_tenant(
    ctx: &crate::finance::authorization::ResolvedExecutionContext,
) -> crate::auth::TenantContext {
    crate::auth::TenantContext {
        user_id: ctx.principal().id().to_string(),
        tenant_id: ctx.tenant_id().to_string(),
        schema_name: String::new(),
        scopes: ctx.scopes().to_vec(),
    }
}

pub(crate) fn accounting_err(e: crate::accounting::AccountingError) -> ApiErr {
    use crate::accounting::AccountingError::*;
    match e {
        NotFound(reason) => ApiErr::new(
            "RESOURCE_NOT_FOUND",
            reason,
            "verify the id or list resources",
        ),
        Validation(v) => ApiErr::invalid_field(&v.field.clone(), v.message.clone()),
        Persistence(inner) => ApiErr::from(inner),
    }
}

fn require_cap(
    ctx: &crate::finance::authorization::ResolvedExecutionContext,
    cap: &str,
) -> Result<(), ApiErr> {
    if !ctx.has_capability(cap) {
        return Err(ApiErr::new(
            "FORBIDDEN",
            format!("capability:{cap}"),
            "request the missing capability",
        ));
    }
    Ok(())
}

async fn r_reporting_overview(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            require_cap(
                r.ctx,
                crate::finance::authorization::capability::REPORT_EXPORT,
            )?;
            let tenant = legacy_tenant(r.ctx);
            let v = crate::accounting::service::overview(r.registry, &tenant)
                .await
                .map_err(accounting_err)?;
            serde_json::to_value(v)
                .map_err(|e| ApiErr::dependency(format!("overview_serialize:{e}")))
        })
    })
    .await
}

fn report_range(r: &wire::ReadCtx<'_>) -> Result<crate::accounting::ReportRange, ApiErr> {
    Ok(crate::accounting::ReportRange {
        start: r.q_string("start")?,
        end: r.q_string("end")?,
    })
}

async fn r_reporting_trial_balance(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            require_cap(
                r.ctx,
                crate::finance::authorization::capability::REPORT_EXPORT,
            )?;
            let range = report_range(r)?;
            let tenant = legacy_tenant(r.ctx);
            let v = crate::accounting::service::trial_balance(r.registry, &tenant, &range)
                .await
                .map_err(accounting_err)?;
            serde_json::to_value(v)
                .map_err(|e| ApiErr::dependency(format!("trial_balance_serialize:{e}")))
        })
    })
    .await
}

async fn r_reporting_income_statement(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            require_cap(
                r.ctx,
                crate::finance::authorization::capability::REPORT_EXPORT,
            )?;
            let range = report_range(r)?;
            let tenant = legacy_tenant(r.ctx);
            let v = crate::accounting::service::income_statement(r.registry, &tenant, &range)
                .await
                .map_err(accounting_err)?;
            serde_json::to_value(v)
                .map_err(|e| ApiErr::dependency(format!("income_statement_serialize:{e}")))
        })
    })
    .await
}

async fn r_reporting_balance_sheet(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            require_cap(
                r.ctx,
                crate::finance::authorization::capability::REPORT_EXPORT,
            )?;
            let as_of = r.q_string("as_of")?;
            let tenant = legacy_tenant(r.ctx);
            let v = crate::accounting::service::balance_sheet(r.registry, &tenant, as_of)
                .await
                .map_err(accounting_err)?;
            serde_json::to_value(v)
                .map_err(|e| ApiErr::dependency(format!("balance_sheet_serialize:{e}")))
        })
    })
    .await
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v2/finance/reads/reporting/overview",
            get(r_reporting_overview),
        )
        .route(
            "/api/v2/finance/reads/reporting/trial_balance",
            get(r_reporting_trial_balance),
        )
        .route(
            "/api/v2/finance/reads/reporting/income_statement",
            get(r_reporting_income_statement),
        )
        .route(
            "/api/v2/finance/reads/reporting/balance_sheet",
            get(r_reporting_balance_sheet),
        )
        .route(
            "/api/v2/finance/reads/reporting/ar_aging",
            get(r_reporting_ar_aging),
        )
        .route(
            "/api/v2/finance/reads/reporting/ap_aging",
            get(r_reporting_ap_aging),
        )
        .route(
            "/api/v2/finance/reads/reporting/customer_statement",
            get(r_reporting_customer_statement),
        )
        .route(
            "/api/v2/finance/reads/reporting/vendor_statement",
            get(r_reporting_vendor_statement),
        )
        .route(
            "/api/v2/finance/reads/reporting/control_tie_out",
            get(r_reporting_control_tie_out),
        )
        .route(
            "/api/v2/finance/reads/reporting/money_snapshot",
            get(r_reporting_money_snapshot),
        )
}
