//! Hand-written v2 additions for the "usable core" program (roadmap Phase 1).
//!
//! `ops.rs` and `domains/*` are generator output, so new endpoints live here
//! (like `tax.rs`) with their own OPS/READS lists that `meta.rs` chains into the
//! capabilities report. Nothing in this module bypasses the canonical command
//! boundary: commands go through `wire::command` -> `uow::execute`, reads through
//! `wire::read_tx`.

pub mod bank_rules;
pub mod documents_out;
pub mod members;
pub mod onboarding;
pub mod payment_runs;
pub mod purchase_credit;
pub mod reads;
pub mod reporting;
pub mod sorting;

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
    crate::finance::commercial::master_data::OP_CATALOG_CLASSIFY,
    crate::finance::commercial::master_data::OP_CATALOG_LINK_STOCK,
    crate::finance::quick_entry::OP_CATEGORIZE,
    crate::finance::quick_entry::OP_EXPENSE,
    crate::finance::banking::rules::OP_UPSERT,
    crate::finance::banking::rules::OP_ARCHIVE,
    crate::finance::banking::rules::OP_REORDER,
    crate::finance::banking::rules::OP_SET_PAUSED,
    crate::finance::banking::rules::OP_APPLY,
    crate::finance::setup::starter_chart::OP_APPLY,
    crate::finance::accounts::import::OP_IMPORT_CSV,
    crate::finance::setup::opening::OP_POST,
    crate::finance::setup::opening::OP_REVERSE,
    crate::finance::setup::choices::OP_CHOOSE,
    crate::finance::setup::template::OP_APPLY,
    crate::finance::documents_out::profile::OP_SAVE,
    crate::finance::documents_out::presentation::OP_CAPTURE,
    crate::finance::documents_out::statement::OP_PREPARE,
    crate::finance::documents_out::links::OP_CREATE,
    crate::finance::documents_out::links::OP_REVOKE,
    crate::finance::documents_out::preferences::OP_SET,
    crate::finance::documents_out::reminders::OP_SEND,
    crate::finance::documents_out::dunning::OP_SAVE,
    crate::finance::documents_out::dunning::OP_ACTIVATE,
    crate::finance::documents_out::dunning::OP_DEACTIVATE,
    crate::finance::payment_runs::OP_CREATE,
    crate::finance::payment_runs::OP_REMOVE_LINE,
    crate::finance::payment_runs::OP_CANCEL,
    crate::finance::payment_runs::OP_EXPORT,
    crate::finance::payment_runs::OP_DOWNLOAD,
    crate::finance::payment_runs::OP_MARK_RETURNED,
    crate::finance::payment_runs::OP_STORE_DETAILS,
    crate::finance::reporting::cash_flow::OP_CLASSIFY,
    crate::finance::reporting::budgets::service::OP_CREATE,
    crate::finance::reporting::budgets::service::OP_REVISE,
    crate::finance::reporting::budgets::service::OP_SET_STATUS,
];
/// Worker operations: on no route, listed so a person can see they exist.
pub static INTERNAL: &[&str] = &[
    crate::finance::documents_out::dunning::OP_RUN,
    crate::finance::client_import::post::OP_POST,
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

/// `commercial.catalog.classify` — set an item's HSN/SAC code and tax category.
async fn classify_catalog_item(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    use crate::finance::commercial::master_data as md;
    wire::command(state, headers, body, md::OP_CATALOG_CLASSIFY, |c| {
        Box::pin(async move {
            let spec = md::CatalogClassifySpec {
                catalog_item_id: c.uuid("catalog_item_id")?,
                expected_version: c.i64("expected_version")?,
                hsn_sac: c.string("hsn_sac")?,
                tax_category: c.string("tax_category")?,
                confidence: c.opt_string("confidence")?,
                rationale: c.opt_string("rationale")?,
            };
            Ok(md::classify_catalog_item(c.registry, c.ctx, c.key(), spec).await?)
        })
    })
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

/// `banking.line.categorize` — see `finance::quick_entry`.
async fn categorize_bank_line(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    use crate::finance::quick_entry::{categorize_line, CategorizeSpec, OP_CATEGORIZE};
    wire::command(state, headers, body, OP_CATEGORIZE, |c| {
        Box::pin(async move {
            // Matching a recorded entry, or confirming an exported payment,
            // needs neither an account nor a memo.
            let match_journal_id = c.opt_uuid("match_journal_id")?;
            let payment_run_line_id = c.opt_uuid("payment_run_line_id")?;
            let (account_id, memo) = match match_journal_id.or(payment_run_line_id) {
                Some(_) => (
                    c.opt_uuid("account_id")?,
                    c.opt_string("memo")?.unwrap_or_default(),
                ),
                None => (Some(c.uuid("account_id")?), c.string("memo")?),
            };
            let spec = CategorizeSpec {
                bank_line_id: c.uuid("bank_line_id")?,
                book_id: c.uuid("book_id")?,
                account_id,
                party_id: c.opt_uuid("party_id")?,
                tax_code: c.opt_string("tax_code")?,
                purchase: purchase_credit::facts(c.payload)?,
                memo,
                accounting_date: c.opt_date("accounting_date")?,
                match_journal_id,
                confirm_separate_entry: wire::opt_bool_field(c.payload, "confirm_separate_entry")?
                    .unwrap_or(false),
                payment_run_line_id,
            };
            Ok(categorize_line(c.registry, c.ctx, c.key(), spec).await?)
        })
    })
    .await
}

/// `purchases.expense.record` — see `finance::quick_entry`.
async fn record_expense(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    use crate::finance::quick_entry::{ExpenseSpec, OP_EXPENSE};
    wire::command(state, headers, body, OP_EXPENSE, |c| {
        Box::pin(async move {
            let spec = ExpenseSpec {
                book_id: c.uuid("book_id")?,
                bank_account_id: c.uuid("bank_account_id")?,
                expense_date: c.date("expense_date")?,
                currency: c.string("currency")?,
                amount: c.money("amount")?,
                account_id: c.uuid("account_id")?,
                vendor_party_id: c.opt_uuid("vendor_party_id")?,
                tax_code: c.opt_string("tax_code")?,
                purchase: purchase_credit::facts(c.payload)?,
                reference: c.opt_string("reference")?,
                memo: c.string("memo")?,
                evidence_id: c.opt_uuid("evidence_id")?,
            };
            Ok(
                crate::finance::quick_entry::record_expense(c.registry, c.ctx, c.key(), spec)
                    .await?,
            )
        })
    })
    .await
}

pub fn router() -> Router<AppState> {
    Router::new()
        .merge(reads::router())
        .merge(members::router())
        .merge(bank_rules::router())
        .merge(onboarding::router())
        .merge(documents_out::router())
        .merge(payment_runs::router())
        .merge(purchase_credit::router())
        .merge(reporting::router())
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
        .route(
            "/api/v2/finance/commands/commercial.catalog.classify",
            post(classify_catalog_item),
        )
        .route(
            "/api/v2/finance/commands/banking.line.categorize",
            post(categorize_bank_line),
        )
        .route(
            "/api/v2/finance/commands/purchases.expense.record",
            post(record_expense),
        )
}
