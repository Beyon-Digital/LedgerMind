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

async fn c_fx_allocation_reverse(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "fx.allocation.reverse", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_fxreversespec(c)?;
            Ok(
                crate::finance::fx::service::reverse_allocation(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_fx_payment_record(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "fx.payment.record", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_fxrecordspec(c)?;
            Ok(
                crate::finance::fx::service::record_payment(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_fx_rates_manual(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "fx.rates.manual", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_manualratespec(c)?;
            Ok(
                crate::finance::fx::service::publish_manual_rate(
                    c.registry,
                    c.ctx,
                    c.key(),
                    spec_v,
                )
                .await?,
            )
        })
    })
    .await
}

async fn c_fx_rates_publish(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "fx.rates.publish", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_ratepublishspec(c)?;
            Ok(
                crate::finance::fx::service::publish_rates(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_fx_receipt_record(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "fx.receipt.record", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_fxrecordspec(c)?;
            Ok(
                crate::finance::fx::service::record_receipt(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_fx_revaluation_reverse(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "fx.revaluation.reverse", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_reversalspec(c)?;
            Ok(
                crate::finance::fx::service::reverse_revaluation(
                    c.registry,
                    c.ctx,
                    c.key(),
                    spec_v,
                )
                .await?,
            )
        })
    })
    .await
}

async fn c_fx_revaluation_run(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "fx.revaluation.run", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_revaluationspec(c)?;
            Ok(
                crate::finance::fx::service::run_revaluation(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_fx_unapplied_apply(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "fx.unapplied.apply", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_fxunappliedspec(c)?;
            Ok(
                crate::finance::fx::service::apply_unapplied(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn r_fx_get_rate_version(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let rate_version_id_v = r.q_uuid_req("rate_version_id")?;
            let v =
                crate::finance::fx::service::get_rate_version(r.registry, r.ctx, rate_version_id_v)
                    .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_fx_get_revaluation(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let revaluation_id_v = r.q_uuid_req("revaluation_id")?;
            let v =
                crate::finance::fx::service::get_revaluation(r.registry, r.ctx, revaluation_id_v)
                    .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_fx_get_version_by_natural(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let source_v = r.q_string_req("source")?;
            let source_name_v = r.q_string_req("source_name")?;
            let version_label_v = r.q_string_req("version_label")?;
            let v = crate::finance::fx::rows::get_version_by_natural(
                tx,
                &r.ctx.entity_id(),
                &source_v,
                &source_name_v,
                &version_label_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_fx_get_version(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let rate_version_id_v = r.q_uuid_req("rate_version_id")?;
            let v = crate::finance::fx::rows::get_version(tx, &rate_version_id_v).await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_fx_get_rate_in_version(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let rate_version_id_v = r.q_uuid_req("rate_version_id")?;
            let base_v = r.q_string_req("base")?;
            let quote_v = r.q_string_req("quote")?;
            let v = crate::finance::fx::rows::get_rate_in_version(
                tx,
                &rate_version_id_v,
                &base_v,
                &quote_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_fx_list_rates_in_version(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let rate_version_id_v = r.q_uuid_req("rate_version_id")?;
            let v = crate::finance::fx::rows::list_rates_in_version(tx, &rate_version_id_v).await?;
            Ok(wire::paged(
                v.into_iter().map(RowJson::into_json).collect(),
                r.cursor()?,
            ))
        })
    })
    .await
}

async fn r_fx_list_conversions_for_subject(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let subject_kind_v = r.q_string_req("subject_kind")?;
            let subject_id_v = r.q_uuid_req("subject_id")?;
            let v = crate::finance::fx::rows::list_conversions_for_subject(
                tx,
                &subject_kind_v,
                &subject_id_v,
            )
            .await?;
            Ok(wire::paged(
                v.into_iter().map(RowJson::into_json).collect(),
                r.cursor()?,
            ))
        })
    })
    .await
}

async fn r_fx_get_settle_conversion(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let allocation_id_v = r.q_uuid_req("allocation_id")?;
            let v = crate::finance::fx::rows::get_settle_conversion(tx, &allocation_id_v).await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_fx_get_park_conversion(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let settlement_id_v = r.q_uuid_req("settlement_id")?;
            let v = crate::finance::fx::rows::get_park_conversion(tx, &settlement_id_v).await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_fx_get_run(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let revaluation_id_v = r.q_uuid_req("revaluation_id")?;
            let v = crate::finance::fx::rows::get_run(tx, &revaluation_id_v).await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_fx_list_run_lines(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let revaluation_id_v = r.q_uuid_req("revaluation_id")?;
            let v = crate::finance::fx::rows::list_run_lines(tx, &revaluation_id_v).await?;
            Ok(wire::paged(
                v.into_iter().map(RowJson::into_json).collect(),
                r.cursor()?,
            ))
        })
    })
    .await
}

async fn r_fx_list_ar_items_for_reval(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let book_id_v = r
                .q_uuid("book_id")?
                .or_else(|| r.ctx.book_id())
                .ok_or_else(|| ApiErr::invalid_field("book_id", "missing_required"))?;
            let functional_v = r.q_string_req("functional")?;
            let v = crate::finance::fx::rows::list_ar_items_for_reval(
                tx,
                &r.ctx.entity_id(),
                &book_id_v,
                &functional_v,
            )
            .await?;
            Ok(wire::paged(
                v.into_iter().map(RowJson::into_json).collect(),
                r.cursor()?,
            ))
        })
    })
    .await
}

async fn r_fx_list_ap_items_for_reval(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let book_id_v = r
                .q_uuid("book_id")?
                .or_else(|| r.ctx.book_id())
                .ok_or_else(|| ApiErr::invalid_field("book_id", "missing_required"))?;
            let functional_v = r.q_string_req("functional")?;
            let v = crate::finance::fx::rows::list_ap_items_for_reval(
                tx,
                &r.ctx.entity_id(),
                &book_id_v,
                &functional_v,
            )
            .await?;
            Ok(wire::paged(
                v.into_iter().map(RowJson::into_json).collect(),
                r.cursor()?,
            ))
        })
    })
    .await
}

async fn r_fx_get_stored_rate(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let rate_id_v = r.q_uuid_req("rate_id")?;
            let v = crate::finance::fx::settlement::get_stored_rate(tx, &rate_id_v).await?;
            Ok(RowJson::into_json(v))
        })
    })
    .await
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v2/finance/commands/fx.allocation.reverse",
            post(c_fx_allocation_reverse),
        )
        .route(
            "/api/v2/finance/commands/fx.payment.record",
            post(c_fx_payment_record),
        )
        .route(
            "/api/v2/finance/commands/fx.rates.manual",
            post(c_fx_rates_manual),
        )
        .route(
            "/api/v2/finance/commands/fx.rates.publish",
            post(c_fx_rates_publish),
        )
        .route(
            "/api/v2/finance/commands/fx.receipt.record",
            post(c_fx_receipt_record),
        )
        .route(
            "/api/v2/finance/commands/fx.revaluation.reverse",
            post(c_fx_revaluation_reverse),
        )
        .route(
            "/api/v2/finance/commands/fx.revaluation.run",
            post(c_fx_revaluation_run),
        )
        .route(
            "/api/v2/finance/commands/fx.unapplied.apply",
            post(c_fx_unapplied_apply),
        )
        .route(
            "/api/v2/finance/reads/fx/get_rate_version",
            get(r_fx_get_rate_version),
        )
        .route(
            "/api/v2/finance/reads/fx/get_revaluation",
            get(r_fx_get_revaluation),
        )
        .route(
            "/api/v2/finance/reads/fx/get_version_by_natural",
            get(r_fx_get_version_by_natural),
        )
        .route(
            "/api/v2/finance/reads/fx/get_version",
            get(r_fx_get_version),
        )
        .route(
            "/api/v2/finance/reads/fx/get_rate_in_version",
            get(r_fx_get_rate_in_version),
        )
        .route(
            "/api/v2/finance/reads/fx/list_rates_in_version",
            get(r_fx_list_rates_in_version),
        )
        .route(
            "/api/v2/finance/reads/fx/list_conversions_for_subject",
            get(r_fx_list_conversions_for_subject),
        )
        .route(
            "/api/v2/finance/reads/fx/get_settle_conversion",
            get(r_fx_get_settle_conversion),
        )
        .route(
            "/api/v2/finance/reads/fx/get_park_conversion",
            get(r_fx_get_park_conversion),
        )
        .route("/api/v2/finance/reads/fx/get_run", get(r_fx_get_run))
        .route(
            "/api/v2/finance/reads/fx/list_run_lines",
            get(r_fx_list_run_lines),
        )
        .route(
            "/api/v2/finance/reads/fx/list_ar_items_for_reval",
            get(r_fx_list_ar_items_for_reval),
        )
        .route(
            "/api/v2/finance/reads/fx/list_ap_items_for_reval",
            get(r_fx_list_ap_items_for_reval),
        )
        .route(
            "/api/v2/finance/reads/fx/get_stored_rate",
            get(r_fx_get_stored_rate),
        )
}
