//! Hand-written v2 additions for the "usable core" program (roadmap Phase 1).
//!
//! `ops.rs` and `domains/*` are generator output, so new endpoints live here
//! (like `tax.rs`) with their own OPS/READS lists that `meta.rs` chains into the
//! capabilities report. Nothing in this module bypasses the canonical command
//! boundary: commands go through `wire::command` -> `uow::execute`, reads through
//! `wire::read_tx`.

pub mod members;
pub mod reads;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::post;
use axum::Router;

use crate::api::v2::wire::{self, ApiErr};
use crate::AppState;

pub static OPS: &[&str] = &[
    crate::finance::vault::STORE_OPERATION,
    "close.period.request_reopen",
    "close.fiscal_year.open",
    crate::finance::commercial::master_data::OP_PARTY_MERGE,
    crate::finance::commercial::master_data::OP_PARTY_IMPORT_ROWS,
    crate::finance::commercial::master_data::OP_PARTY_BULK_UPDATE,
    crate::finance::commercial::master_data::OP_CATALOG_LINK_STOCK,
];
/// Reads live in [`reads::READS`]; this alias keeps the capability report's
/// `suite::READS` chain simple.
pub static READS: &[(&str, &str, &str)] = reads::READS;

/// `commercial.bank_detail.store` — seal bank details into the tenant vault.
///
/// The raw account number is read from the request payload here and goes only
/// into `vault::store`, which keeps it out of the command envelope, receipt,
/// effects and audit trail (see `finance/vault.rs`). It is never echoed back:
/// the response carries `{secret_ref, account_display}`.
async fn store_bank_detail(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        crate::finance::vault::STORE_OPERATION,
        |c| {
            Box::pin(async move {
                let account_number = c.string("account_number")?;
                let routing_code = c.opt_string("routing_code")?;
                let account_holder = c.opt_string("account_holder")?;
                let input = crate::finance::vault::BankDetailsInput {
                    account_number,
                    routing_code,
                    account_holder,
                };
                Ok(
                    crate::finance::vault::store(c.registry, c.ctx, c.key(), input)
                        .await
                        .map_err(ApiErr::from)?,
                )
            })
        },
    )
    .await
}

/// `commercial.party.merge` — fold one party into another (spec
/// party-item-data 3.4). Keeps both histories and rewrites no posted document.
async fn merge_party(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(
        state,
        headers,
        body,
        crate::finance::commercial::master_data::OP_PARTY_MERGE,
        |c| {
            Box::pin(async move {
                let spec = crate::finance::commercial::master_data::PartyMergeSpec {
                    source_party_id: c.uuid("source_party_id")?,
                    target_party_id: c.uuid("target_party_id")?,
                    expected_source_version: c.i64("expected_source_version")?,
                    expected_target_version: c.i64("expected_target_version")?,
                };
                Ok(crate::finance::commercial::master_data::merge_parties(
                    c.registry,
                    c.ctx,
                    c.key(),
                    spec,
                )
                .await?)
            })
        },
    )
    .await
}

/// `commercial.party.import_rows` — the confirmed rows of a CSV import.
async fn import_party_rows(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    use crate::finance::commercial::master_data::import::{CommitRow, MAX_ROWS};
    wire::command(
        state,
        headers,
        body,
        crate::finance::commercial::master_data::OP_PARTY_IMPORT_ROWS,
        |c| {
            Box::pin(async move {
                let items = c
                    .payload
                    .get("rows")
                    .and_then(serde_json::Value::as_array)
                    .ok_or_else(|| ApiErr::invalid_field("rows", "expected_array"))?;
                if items.is_empty() || items.len() > MAX_ROWS {
                    return Err(ApiErr::invalid_field("rows", "batch_size"));
                }
                let rows = items
                    .iter()
                    .map(CommitRow::from_json)
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|e| ApiErr::invalid_field("rows", e))?;
                Ok(crate::finance::commercial::master_data::import_party_rows(
                    c.registry,
                    c.ctx,
                    c.key(),
                    c.payload.clone(),
                    rows,
                )
                .await?)
            })
        },
    )
    .await
}

/// `commercial.party.bulk_update` — one patch for many parties.
async fn bulk_update_parties(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    use crate::finance::commercial::master_data::import::{BulkPatch, MAX_ROWS};
    use crate::finance::commercial::master_data::types::{
        PartyRoleKind, PartyStatus, TaxTreatment,
    };
    wire::command(
        state,
        headers,
        body,
        crate::finance::commercial::master_data::OP_PARTY_BULK_UPDATE,
        |c| {
            Box::pin(async move {
                let list = c
                    .payload
                    .get("parties")
                    .and_then(serde_json::Value::as_array)
                    .ok_or_else(|| ApiErr::invalid_field("parties", "expected_array"))?;
                if list.is_empty() || list.len() > MAX_ROWS {
                    return Err(ApiErr::invalid_field("parties", "batch_size"));
                }
                let targets = list
                    .iter()
                    .map(|p| {
                        Ok((
                            wire::uuid_field(p, "party_id")?,
                            wire::i64_field(p, "expected_version")?,
                        ))
                    })
                    .collect::<Result<Vec<_>, ApiErr>>()?;
                let roles = |field: &str| -> Result<Vec<PartyRoleKind>, ApiErr> {
                    wire::opt_list_field(c.payload, field, wire::enum_v::<PartyRoleKind>)
                        .map(Option::unwrap_or_default)
                };
                let patch = BulkPatch {
                    status: wire::opt_enum_field::<PartyStatus>(c.payload, "status")?,
                    add_roles: roles("add_roles")?,
                    remove_roles: roles("remove_roles")?,
                    default_payment_terms_id: wire::opt_uuid_field(
                        c.payload,
                        "default_payment_terms_id",
                    )?,
                    default_currency: wire::opt_string_field(c.payload, "default_currency")?,
                    tax_treatment: wire::opt_enum_field::<TaxTreatment>(
                        c.payload,
                        "tax_treatment",
                    )?,
                };
                Ok(
                    crate::finance::commercial::master_data::bulk_update_parties(
                        c.registry,
                        c.ctx,
                        c.key(),
                        c.payload.clone(),
                        targets,
                        patch,
                    )
                    .await?,
                )
            })
        },
    )
    .await
}

/// `commercial.catalog.link_stock` — link a catalog item to its stock item.
async fn link_catalog_stock(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        crate::finance::commercial::master_data::OP_CATALOG_LINK_STOCK,
        |c| {
            Box::pin(async move {
                let spec = crate::finance::commercial::master_data::CatalogLinkSpec {
                    catalog_item_id: c.uuid("catalog_item_id")?,
                    inv_item_id: wire::opt_uuid_field(c.payload, "inv_item_id")?,
                    expected_version: c.i64("expected_version")?,
                };
                Ok(crate::finance::commercial::master_data::link_catalog_stock(
                    c.registry,
                    c.ctx,
                    c.key(),
                    spec,
                )
                .await?)
            })
        },
    )
    .await
}

/// `close.period.request_reopen` — see `close::service::period_request_reopen`.
async fn request_reopen(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "close.period.request_reopen", |c| {
        Box::pin(async move {
            let fiscal_period_id = c.uuid("fiscal_period_id")?;
            let reason = c.string("reason")?;
            let request_nonce = c.opt_i64("request_nonce")?.unwrap_or(1);
            Ok(crate::finance::close::service::period_request_reopen(
                c.registry,
                c.ctx,
                c.key(),
                fiscal_period_id,
                reason,
                request_nonce,
            )
            .await?)
        })
    })
    .await
}

/// `close.fiscal_year.open` — see `close::service::fiscal_year_open`.
async fn open_fiscal_year(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "close.fiscal_year.open", |c| {
        Box::pin(async move {
            let expected_start_date = c.string("expected_start_date")?;
            Ok(crate::finance::close::service::fiscal_year_open(
                c.registry,
                c.ctx,
                c.key(),
                expected_start_date,
            )
            .await?)
        })
    })
    .await
}

pub fn router() -> Router<AppState> {
    Router::new()
        .merge(reads::router())
        .merge(members::router())
        .route(
            "/api/v2/finance/commands/commercial.bank_detail.store",
            post(store_bank_detail),
        )
        .route(
            "/api/v2/finance/commands/close.period.request_reopen",
            post(request_reopen),
        )
        .route(
            "/api/v2/finance/commands/close.fiscal_year.open",
            post(open_fiscal_year),
        )
        .route(
            "/api/v2/finance/commands/commercial.party.merge",
            post(merge_party),
        )
        .route(
            "/api/v2/finance/commands/commercial.party.import_rows",
            post(import_party_rows),
        )
        .route(
            "/api/v2/finance/commands/commercial.party.bulk_update",
            post(bulk_update_parties),
        )
        .route(
            "/api/v2/finance/commands/commercial.catalog.link_stock",
            post(link_catalog_stock),
        )
}
