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

async fn c_procurement_budget_close(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "procurement.budget.close", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_budgetclosespec(c)?;
            Ok(crate::finance::procurement::service::close_budget(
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

async fn c_procurement_budget_create(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "procurement.budget.create", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_procurement_types_budgetcreatespec(c)?;
            Ok(crate::finance::procurement::service::create_budget(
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

async fn c_procurement_match_apply(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "procurement.match.apply", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_matchapplyspec(c)?;
            Ok(crate::finance::procurement::matching::service::apply_match(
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

async fn c_procurement_match_decide(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "procurement.match.decide", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_matchdecidespec(c)?;
            Ok(
                crate::finance::procurement::matching::service::decide_match(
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

async fn c_procurement_match_policy_set(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "procurement.match.policy.set", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_matchpolicyspec(c)?;
            Ok(
                crate::finance::procurement::matching::service::set_match_policy(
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

async fn c_procurement_match_receive(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "procurement.match.receive", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_stockreceivespec(c)?;
            Ok(
                crate::finance::procurement::matching::service::receive_stock(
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

async fn c_procurement_po_cancel(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "procurement.po.cancel", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_pocancelspec(c)?;
            Ok(
                crate::finance::procurement::service::cancel_po(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_procurement_po_create(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "procurement.po.create", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_pocreatespec(c)?;
            Ok(
                crate::finance::procurement::service::create_po(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_procurement_po_decide(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "procurement.po.decide", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_podecidespec(c)?;
            Ok(
                crate::finance::procurement::service::decide_po(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_procurement_po_mark_billed(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "procurement.po.mark_billed", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_markbilledspec(c)?;
            Ok(crate::finance::procurement::service::mark_po_billed(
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

async fn c_procurement_po_mark_paid(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "procurement.po.mark_paid", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_markpaidspec(c)?;
            Ok(crate::finance::procurement::service::mark_po_paid(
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

async fn c_procurement_po_retry_commit(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "procurement.po.retry_commit", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_poretrycommitspec(c)?;
            Ok(crate::finance::procurement::service::retry_commit_po(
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

async fn c_procurement_po_submit(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "procurement.po.submit", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_posubmitspec(c)?;
            Ok(
                crate::finance::procurement::service::submit_po(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_procurement_receipt_decide_tolerance(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        "procurement.receipt.decide_tolerance",
        |c| {
            Box::pin(async move {
                let spec_v = specs::decode_receipttolerancedecidespec(c)?;
                Ok(
                    crate::finance::procurement::service::decide_receipt_tolerance(
                        c.registry,
                        c.ctx,
                        c.key(),
                        spec_v,
                    )
                    .await?,
                )
            })
        },
    )
    .await
}

async fn c_procurement_receipt_receive(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "procurement.receipt.receive", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_receiptreceivespec(c)?;
            Ok(crate::finance::procurement::service::receive_receipt(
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

async fn c_procurement_receipt_record(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "procurement.receipt.record", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_receiptrecordspec(c)?;
            Ok(crate::finance::procurement::service::record_receipt(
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

async fn c_procurement_requisition_cancel(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        "procurement.requisition.cancel",
        |c| {
            Box::pin(async move {
                let spec_v = specs::decode_requisitioncancelspec(c)?;
                Ok(crate::finance::procurement::service::cancel_requisition(
                    c.registry,
                    c.ctx,
                    c.key(),
                    spec_v,
                )
                .await?)
            })
        },
    )
    .await
}

async fn c_procurement_requisition_convert(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        "procurement.requisition.convert",
        |c| {
            Box::pin(async move {
                let spec_v = specs::decode_requisitionconvertspec(c)?;
                Ok(crate::finance::procurement::service::convert_requisition(
                    c.registry,
                    c.ctx,
                    c.key(),
                    spec_v,
                )
                .await?)
            })
        },
    )
    .await
}

async fn c_procurement_requisition_create(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        "procurement.requisition.create",
        |c| {
            Box::pin(async move {
                let spec_v = specs::decode_requisitioncreatespec(c)?;
                Ok(crate::finance::procurement::service::create_requisition(
                    c.registry,
                    c.ctx,
                    c.key(),
                    spec_v,
                )
                .await?)
            })
        },
    )
    .await
}

async fn c_procurement_requisition_decide(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        "procurement.requisition.decide",
        |c| {
            Box::pin(async move {
                let spec_v = specs::decode_requisitiondecidespec(c)?;
                Ok(crate::finance::procurement::service::decide_requisition(
                    c.registry,
                    c.ctx,
                    c.key(),
                    spec_v,
                )
                .await?)
            })
        },
    )
    .await
}

async fn c_procurement_requisition_retry_reserve(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        "procurement.requisition.retry_reserve",
        |c| {
            Box::pin(async move {
                let spec_v = specs::decode_requisitionretryspec(c)?;
                Ok(
                    crate::finance::procurement::service::retry_reserve_requisition(
                        c.registry,
                        c.ctx,
                        c.key(),
                        spec_v,
                    )
                    .await?,
                )
            })
        },
    )
    .await
}

async fn c_procurement_requisition_submit(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        "procurement.requisition.submit",
        |c| {
            Box::pin(async move {
                let spec_v = specs::decode_requisitionsubmitspec(c)?;
                Ok(crate::finance::procurement::service::submit_requisition(
                    c.registry,
                    c.ctx,
                    c.key(),
                    spec_v,
                )
                .await?)
            })
        },
    )
    .await
}

async fn r_procurement_get_match(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let match_id_v = r.q_uuid_req("match_id")?;
            let v = crate::finance::procurement::matching::service::get_match(
                r.registry, r.ctx, match_id_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_procurement_match_tie_out(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let book_id_v = r
                .q_uuid("book_id")?
                .or_else(|| r.ctx.book_id())
                .ok_or_else(|| ApiErr::invalid_field("book_id", "missing_required"))?;
            let grni_account_number_v = r.q_string_req("grni_account_number")?;
            let v = crate::finance::procurement::matching::service::match_tie_out(
                r.registry,
                r.ctx,
                book_id_v,
                &grni_account_number_v,
            )
            .await?;
            Ok(RowJson::into_json(v))
        })
    })
    .await
}

async fn r_procurement_get_requisition(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let requisition_id_v = r.q_uuid_req("requisition_id")?;
            let v = crate::finance::procurement::service::get_requisition(
                r.registry,
                r.ctx,
                requisition_id_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_procurement_list_requisitions(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let filter_v = crate::finance::procurement::rows::RequisitionFilter {
                lifecycle: r.q_string("lifecycle")?,
                limit: r.limit(wire::DEFAULT_PAGE_LIMIT)?,
                cursor: r.cursor()?,
            };
            let (items, next) = crate::finance::procurement::service::list_requisitions(
                r.registry, r.ctx, filter_v,
            )
            .await?;
            Ok(wire::paged(
                items.into_iter().map(RowJson::into_json).collect(),
                next,
            ))
        })
    })
    .await
}

async fn r_procurement_get_po(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let po_id_v = r.q_uuid_req("po_id")?;
            let v =
                crate::finance::procurement::service::get_po(r.registry, r.ctx, po_id_v).await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_procurement_get_receipt(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let receipt_id_v = r.q_uuid_req("receipt_id")?;
            let v =
                crate::finance::procurement::service::get_receipt(r.registry, r.ctx, receipt_id_v)
                    .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_procurement_list_po_receipts(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let po_id_v = r.q_uuid_req("po_id")?;
            let v =
                crate::finance::procurement::service::list_po_receipts(r.registry, r.ctx, po_id_v)
                    .await?;
            Ok(wire::paged(
                v.into_iter().map(RowJson::into_json).collect(),
                r.cursor()?,
            ))
        })
    })
    .await
}

async fn r_procurement_get_budget(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let budget_id_v = r.q_uuid_req("budget_id")?;
            let v =
                crate::finance::procurement::service::get_budget(r.registry, r.ctx, budget_id_v)
                    .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_procurement_tie_out(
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
            let grni_account_number_v = r.q_string_req("grni_account_number")?;
            let v = crate::finance::procurement::matching::tieout::tie_out(
                tx,
                &r.ctx.entity_id(),
                &book_id_v,
                &grni_account_number_v,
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
            "/api/v2/finance/commands/procurement.budget.close",
            post(c_procurement_budget_close),
        )
        .route(
            "/api/v2/finance/commands/procurement.budget.create",
            post(c_procurement_budget_create),
        )
        .route(
            "/api/v2/finance/commands/procurement.match.apply",
            post(c_procurement_match_apply),
        )
        .route(
            "/api/v2/finance/commands/procurement.match.decide",
            post(c_procurement_match_decide),
        )
        .route(
            "/api/v2/finance/commands/procurement.match.policy.set",
            post(c_procurement_match_policy_set),
        )
        .route(
            "/api/v2/finance/commands/procurement.match.receive",
            post(c_procurement_match_receive),
        )
        .route(
            "/api/v2/finance/commands/procurement.po.cancel",
            post(c_procurement_po_cancel),
        )
        .route(
            "/api/v2/finance/commands/procurement.po.create",
            post(c_procurement_po_create),
        )
        .route(
            "/api/v2/finance/commands/procurement.po.decide",
            post(c_procurement_po_decide),
        )
        .route(
            "/api/v2/finance/commands/procurement.po.mark_billed",
            post(c_procurement_po_mark_billed),
        )
        .route(
            "/api/v2/finance/commands/procurement.po.mark_paid",
            post(c_procurement_po_mark_paid),
        )
        .route(
            "/api/v2/finance/commands/procurement.po.retry_commit",
            post(c_procurement_po_retry_commit),
        )
        .route(
            "/api/v2/finance/commands/procurement.po.submit",
            post(c_procurement_po_submit),
        )
        .route(
            "/api/v2/finance/commands/procurement.receipt.decide_tolerance",
            post(c_procurement_receipt_decide_tolerance),
        )
        .route(
            "/api/v2/finance/commands/procurement.receipt.receive",
            post(c_procurement_receipt_receive),
        )
        .route(
            "/api/v2/finance/commands/procurement.receipt.record",
            post(c_procurement_receipt_record),
        )
        .route(
            "/api/v2/finance/commands/procurement.requisition.cancel",
            post(c_procurement_requisition_cancel),
        )
        .route(
            "/api/v2/finance/commands/procurement.requisition.convert",
            post(c_procurement_requisition_convert),
        )
        .route(
            "/api/v2/finance/commands/procurement.requisition.create",
            post(c_procurement_requisition_create),
        )
        .route(
            "/api/v2/finance/commands/procurement.requisition.decide",
            post(c_procurement_requisition_decide),
        )
        .route(
            "/api/v2/finance/commands/procurement.requisition.retry_reserve",
            post(c_procurement_requisition_retry_reserve),
        )
        .route(
            "/api/v2/finance/commands/procurement.requisition.submit",
            post(c_procurement_requisition_submit),
        )
        .route(
            "/api/v2/finance/reads/procurement/get_match",
            get(r_procurement_get_match),
        )
        .route(
            "/api/v2/finance/reads/procurement/match_tie_out",
            get(r_procurement_match_tie_out),
        )
        .route(
            "/api/v2/finance/reads/procurement/get_requisition",
            get(r_procurement_get_requisition),
        )
        .route(
            "/api/v2/finance/reads/procurement/list_requisitions",
            get(r_procurement_list_requisitions),
        )
        .route(
            "/api/v2/finance/reads/procurement/get_po",
            get(r_procurement_get_po),
        )
        .route(
            "/api/v2/finance/reads/procurement/get_receipt",
            get(r_procurement_get_receipt),
        )
        .route(
            "/api/v2/finance/reads/procurement/list_po_receipts",
            get(r_procurement_list_po_receipts),
        )
        .route(
            "/api/v2/finance/reads/procurement/get_budget",
            get(r_procurement_get_budget),
        )
        .route(
            "/api/v2/finance/reads/procurement/tie_out",
            get(r_procurement_tie_out),
        )
}
