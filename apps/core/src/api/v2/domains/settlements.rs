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

async fn c_corrections_credit_apply(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "corrections.credit.apply", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_creditapplyspec(c)?;
            Ok(
                crate::finance::settlements::corrections::service::apply_credit(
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

async fn c_corrections_credit_unwind(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "corrections.credit.unwind", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_creditunwindspec(c)?;
            Ok(
                crate::finance::settlements::corrections::service::unwind_credit(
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

async fn c_corrections_payment_correct(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "corrections.payment.correct", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_paymentcorrectspec(c)?;
            let tax = specs::decode_corrected_withholding(c.payload)?;
            Ok(
                crate::finance::settlements::corrections::service::correct_payment_with_tax(
                    c.registry,
                    c.ctx,
                    c.key(),
                    spec_v,
                    tax,
                )
                .await?,
            )
        })
    })
    .await
}

async fn c_corrections_payment_reverse(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "corrections.payment.reverse", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_paymentreversespec(c)?;
            Ok(
                crate::finance::settlements::corrections::service::reverse_payment(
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

async fn c_corrections_refund_apply(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "corrections.refund.apply", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_refundapplyspec(c)?;
            Ok(
                crate::finance::settlements::corrections::service::apply_refund(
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

async fn c_payments_allocation_reverse(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "payments.allocation.reverse", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_settlements_types_reversespec(c)?;
            Ok(crate::finance::settlements::service::reverse_allocation(
                c.registry,
                c.ctx,
                c.key(),
                spec_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_payments_approve(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "payments.approve", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_approvespec(c)?;
            Ok(
                crate::finance::settlements::service::approve(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_payments_chargeback_record(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "payments.chargeback.record", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_chargebackspec(c)?;
            Ok(crate::finance::settlements::service::record_chargeback(
                c.registry,
                c.ctx,
                c.key(),
                spec_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_payments_payment_record(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "payments.payment.record", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_recordspec(c)?;
            let tax = specs::decode_withholding_input(c.payload, "withholding")?;
            Ok(
                crate::finance::settlements::service::record_payment_with_tax(
                    c.registry,
                    c.ctx,
                    c.key(),
                    spec_v,
                    tax,
                )
                .await?,
            )
        })
    })
    .await
}

async fn c_payments_prepare(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "payments.prepare", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_settlements_types_preparespec(c)?;
            Ok(
                crate::finance::settlements::service::prepare(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_payments_receipt_record(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "payments.receipt.record", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_recordspec(c)?;
            let tax = specs::decode_withholding_input(c.payload, "withholding")?;
            Ok(
                crate::finance::settlements::service::record_receipt_with_tax(
                    c.registry,
                    c.ctx,
                    c.key(),
                    spec_v,
                    tax,
                )
                .await?,
            )
        })
    })
    .await
}

async fn c_payments_refund_record(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "payments.refund.record", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_refundspec(c)?;
            Ok(crate::finance::settlements::service::record_refund(
                c.registry,
                c.ctx,
                c.key(),
                spec_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_payments_release(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "payments.release", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_releasespec(c)?;
            Ok(
                crate::finance::settlements::service::release(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_payments_unapplied_apply(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "payments.unapplied.apply", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_unappliedapplyspec(c)?;
            Ok(crate::finance::settlements::service::apply_unapplied(
                c.registry,
                c.ctx,
                c.key(),
                spec_v,
            )
            .await?)
        })
    })
    .await
}

async fn r_settlements_get_payment(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let payment_id_v = r.q_uuid_req("payment_id")?;
            let v =
                crate::finance::settlements::service::get_payment(r.registry, r.ctx, payment_id_v)
                    .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_settlements_get_intent(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let intent_id_v = r.q_uuid_req("intent_id")?;
            let v =
                crate::finance::settlements::service::get_intent(r.registry, r.ctx, intent_id_v)
                    .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_settlements_get_payment_by_settlement(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let settlement_id_v = r.q_uuid_req("settlement_id")?;
            let v =
                crate::finance::settlements::rows::get_payment_by_settlement(tx, &settlement_id_v)
                    .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_settlements_get_source_event(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let provider_v = r.q_string_req("provider")?;
            let source_event_id_v = r.q_string_req("source_event_id")?;
            let v = crate::finance::settlements::rows::get_source_event(
                tx,
                &r.ctx.entity_id(),
                &provider_v,
                &source_event_id_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v2/finance/commands/corrections.credit.apply",
            post(c_corrections_credit_apply),
        )
        .route(
            "/api/v2/finance/commands/corrections.credit.unwind",
            post(c_corrections_credit_unwind),
        )
        .route(
            "/api/v2/finance/commands/corrections.payment.correct",
            post(c_corrections_payment_correct),
        )
        .route(
            "/api/v2/finance/commands/corrections.payment.reverse",
            post(c_corrections_payment_reverse),
        )
        .route(
            "/api/v2/finance/commands/corrections.refund.apply",
            post(c_corrections_refund_apply),
        )
        .route(
            "/api/v2/finance/commands/payments.allocation.reverse",
            post(c_payments_allocation_reverse),
        )
        .route(
            "/api/v2/finance/commands/payments.approve",
            post(c_payments_approve),
        )
        .route(
            "/api/v2/finance/commands/payments.chargeback.record",
            post(c_payments_chargeback_record),
        )
        .route(
            "/api/v2/finance/commands/payments.payment.record",
            post(c_payments_payment_record),
        )
        .route(
            "/api/v2/finance/commands/payments.prepare",
            post(c_payments_prepare),
        )
        .route(
            "/api/v2/finance/commands/payments.receipt.record",
            post(c_payments_receipt_record),
        )
        .route(
            "/api/v2/finance/commands/payments.refund.record",
            post(c_payments_refund_record),
        )
        .route(
            "/api/v2/finance/commands/payments.release",
            post(c_payments_release),
        )
        .route(
            "/api/v2/finance/commands/payments.unapplied.apply",
            post(c_payments_unapplied_apply),
        )
        .route(
            "/api/v2/finance/reads/settlements/get_payment",
            get(r_settlements_get_payment),
        )
        .route(
            "/api/v2/finance/reads/settlements/get_intent",
            get(r_settlements_get_intent),
        )
        .route(
            "/api/v2/finance/reads/settlements/get_payment_by_settlement",
            get(r_settlements_get_payment_by_settlement),
        )
        .route(
            "/api/v2/finance/reads/settlements/get_source_event",
            get(r_settlements_get_source_event),
        )
}
